//! Static part: finds the external-operation sinks in the source and the pawtrail annotations, and reports sinks without an
//! annotation, annotations without a sink, and malformed annotations.

use crate::ast::{self, build_tree, line_starts};
use crate::patterns::{is_kind, KINDS};
use crate::util;
use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast::AstKind;
use oxc_ast_visit::Visit;
use oxc_span::GetSpan;
use regex::Regex;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

#[derive(Serialize, Clone, Debug)]
pub struct Annotation {
    pub file: String,
    /// Line of the comment (1-based)
    pub line: usize,
    pub kind: String,
    pub patterns: Vec<String>,
    pub reason: String,
    /// Lines of the statement the annotation covers
    pub start: usize,
    pub end: usize,
}

#[derive(Serialize, Clone, Debug)]
pub struct Sink {
    pub file: String,
    pub line: usize,
    pub kind: &'static str,
    pub api: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct Issue {
    pub file: String,
    pub line: usize,
    pub message: String,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct LintResult {
    pub files: Vec<String>,
    pub sinks: Vec<Sink>,
    pub annotations: Vec<Annotation>,
    pub issues: Vec<Issue>,
    /// Test code inside source files (Rust `#[cfg(test)]` and `#[test]` items): file, first and last line
    #[serde(skip)]
    pub test_code: Vec<(String, usize, usize)>,
}

const FS_WRITE: [&str; 23] = [
    "writeFile",
    "appendFile",
    "mkdir",
    "mkdtemp",
    "rm",
    "rmdir",
    "unlink",
    "truncate",
    "chmod",
    "chown",
    "utimes",
    "lchown",
    "lutimes",
    "rename",
    "copyFile",
    "cp",
    "link",
    "symlink",
    "createWriteStream",
    "ftruncate",
    "fchmod",
    "fchown",
    "futimes",
];

/// The kind of `name` of module `module` (`fs`, `child_process`, ... without `node:`), if it is a sink
fn sink_kind(module: &str, name: &str) -> Option<&'static str> {
    let any = |names: &[&str], kind: &'static str| names.contains(&name).then_some(kind);
    match module {
        "fs" | "fs/promises" => {
            let base = name.strip_suffix("Sync").unwrap_or(name);
            (FS_WRITE.contains(&base) || base == "open").then_some("fs.write")
        }
        "child_process" => any(&["spawn", "spawnSync", "exec", "execSync", "execFile", "execFileSync", "fork"], "exec"),
        "net" => any(&["connect", "createConnection", "Socket"], "net"),
        "tls" => any(&["connect", "TLSSocket"], "net"),
        "http" | "https" => any(&["request", "get", "Agent"], "net"),
        "http2" => any(&["connect"], "net"),
        "dgram" => any(&["createSocket"], "net"),
        "undici" => any(&["fetch", "request", "stream", "pipeline", "connect", "upgrade"], "net"),
        "worker_threads" => any(&["Worker"], "worker"),
        "vm" => any(&["Script", "runInContext", "runInNewContext", "runInThisContext", "compileFunction", "SourceTextModule"], "dynamic"),
        "module" => any(&["createRequire"], "dynamic"),
        _ => None,
    }
}

const MODULES: [&str; 13] = ["fs", "fs/promises", "child_process", "net", "tls", "http", "https", "http2", "dgram", "undici", "worker_threads", "vm", "module"];

fn module_name(spec: &str) -> Option<String> {
    let m = spec.strip_prefix("node:").unwrap_or(spec);
    MODULES.contains(&m).then(|| m.to_string())
}

pub struct Parsed {
    pub kind: String,
    pub patterns: Vec<String>,
    pub reason: String,
}

pub fn parse_annotation_text(text: &str) -> Result<Parsed, String> {
    let mut parts = text.split(" -- ");
    let spec = parts.next().unwrap_or("");
    let reason = util::js_trim(&parts.collect::<Vec<_>>().join(" -- ")).to_string();
    static RE: OnceLock<Regex> = OnceLock::new();
    let m = RE.get_or_init(|| Regex::new(r"^\s*(\S+)\s*(.*)$").unwrap()).captures(spec).ok_or("pawtrail: the kind is missing")?;
    let kind = m[1].to_string();
    if !is_kind(&kind) {
        return Err(format!("pawtrail: unknown kind \"{kind}\" (one of {})", KINDS.join(", ")));
    }
    let patterns: Vec<String> = m[2].split(',').map(|p| util::js_trim(p).to_string()).filter(|p| !p.is_empty()).collect();
    if reason.is_empty() {
        return Err("pawtrail: the reason is missing (write it after \" -- \")".into());
    }
    if kind != "dynamic" && patterns.is_empty() {
        return Err(format!("pawtrail: {kind} needs target patterns"));
    }
    Ok(Parsed { kind, patterns, reason })
}

macro_rules! re {
    ($s:expr) => {{
        static RE: OnceLock<Regex> = OnceLock::new();
        RE.get_or_init(|| Regex::new($s).unwrap())
    }};
}

fn is_comment_only(l: &str) -> bool {
    re!(r"^\s*(//|/\*|\*)").is_match(l) || l.trim().is_empty()
}

/// Bindings of the sink modules: `import fs from 'node:fs'`, `const { spawn } = require('child_process')`, ...
#[derive(Default)]
struct Bindings {
    /// local name -> module
    ns: HashMap<String, String>,
    /// local name -> (module, exported name)
    named: HashMap<String, (String, String)>,
    /// names declared in the file (not the globals)
    declared: HashSet<String>,
}

/// A JavaScript string (lone surrogates replaced)
fn js(s: oxc_str::JSStr) -> String {
    s.as_str().map(String::from).unwrap_or_else(|| String::from_utf8_lossy(s.as_bytes()).into_owned())
}

fn string_of(e: &Expression) -> Option<String> {
    match e {
        Expression::StringLiteral(s) => Some(js(s.value)),
        Expression::TemplateLiteral(t) if t.expressions.is_empty() => t.quasis.first().and_then(|q| q.value.cooked.map(js)),
        _ => None,
    }
}

fn arg_string(a: &Argument) -> Option<String> {
    a.as_expression().and_then(string_of)
}

fn require_of(e: Option<&Expression>) -> Option<String> {
    if let Some(Expression::CallExpression(c)) = e {
        if let Expression::Identifier(id) = &c.callee {
            if id.name == "require" && c.arguments.len() == 1 {
                return arg_string(&c.arguments[0]).and_then(|s| module_name(&s));
            }
        }
    }
    None
}

fn binding_name<'b>(p: &'b BindingPattern) -> Option<&'b str> {
    match p {
        BindingPattern::BindingIdentifier(id) => Some(id.name.as_str()),
        BindingPattern::AssignmentPattern(a) => binding_name(&a.left),
        _ => None,
    }
}

impl Bindings {
    fn bind_require(&mut self, name: &BindingPattern, module: &str) {
        match name {
            BindingPattern::BindingIdentifier(id) => {
                self.ns.insert(id.name.to_string(), module.to_string());
            }
            BindingPattern::ObjectPattern(o) => {
                let mut bind = |prop: Option<String>, local: Option<&str>| {
                    if let (Some(prop), Some(local)) = (prop, local) {
                        if module == "fs" && prop == "promises" {
                            self.ns.insert(local.to_string(), "fs/promises".into());
                        } else {
                            self.named.insert(local.to_string(), (module.to_string(), prop));
                        }
                    }
                };
                for e in &o.properties {
                    let local = binding_name(&e.value);
                    let prop = match &e.key {
                        PropertyKey::StaticIdentifier(k) if !e.shorthand => Some(k.name.to_string()),
                        _ => local.map(String::from),
                    };
                    bind(prop, if matches!(e.value, BindingPattern::BindingIdentifier(_) | BindingPattern::AssignmentPattern(_)) { local } else { None });
                }
                if let Some(r) = &o.rest {
                    let local = binding_name(&r.argument);
                    bind(local.map(String::from), local);
                }
            }
            _ => {}
        }
    }
}

/// Pass 1: bindings
struct Collect<'b> {
    b: &'b mut Bindings,
}

impl<'a> Visit<'a> for Collect<'_> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        let b = &mut *self.b;
        match kind {
            AstKind::ImportDeclaration(d) => {
                let Some(specs) = &d.specifiers else { return };
                if d.import_kind.is_type() {
                    return;
                }
                if let Some(module) = module_name(&js(d.source.value)) {
                    for s in specs {
                        match s {
                            ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
                                b.ns.insert(s.local.name.to_string(), module.clone());
                            }
                            ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                                b.ns.insert(s.local.name.to_string(), module.clone());
                            }
                            ImportDeclarationSpecifier::ImportSpecifier(s) => {
                                if s.import_kind.is_type() {
                                    continue;
                                }
                                let name = s.imported.name().to_string();
                                if module == "fs" && name == "promises" {
                                    b.ns.insert(s.local.name.to_string(), "fs/promises".into());
                                } else {
                                    b.named.insert(s.local.name.to_string(), (module.clone(), name));
                                }
                            }
                        }
                    }
                } else {
                    // Imported from elsewhere: not a global (an imported `fetch` is not the global fetch)
                    for s in specs {
                        b.declared.insert(s.local().name.to_string());
                    }
                }
            }
            AstKind::VariableDeclarator(d) => {
                if let Some(module) = require_of(d.init.as_ref()) {
                    b.bind_require(&d.id, &module);
                } else if let (Some(Expression::Identifier(init)), BindingPattern::ObjectPattern(_)) = (&d.init, &d.id) {
                    if let Some(m) = b.ns.get(init.name.as_str()).cloned() {
                        b.bind_require(&d.id, &m);
                    }
                } else if let BindingPattern::BindingIdentifier(id) = &d.id {
                    b.declared.insert(id.name.to_string());
                }
            }
            AstKind::Function(f) if matches!(f.r#type, FunctionType::FunctionDeclaration | FunctionType::TSDeclareFunction) => {
                if let Some(id) = &f.id {
                    b.declared.insert(id.name.to_string());
                }
            }
            AstKind::FormalParameter(p) => {
                if let BindingPattern::BindingIdentifier(id) = &p.pattern {
                    b.declared.insert(id.name.to_string());
                }
            }
            _ => {}
        }
    }
}

/// Pass 2: references
struct Refs<'a, 'b> {
    b: &'b Bindings,
    stack: Vec<AstKind<'a>>,
    found: Vec<(usize, &'static str, String)>,
}

impl<'a> Refs<'a, '_> {
    /// The arguments if the node at `span` is what a call or `new` calls
    fn call_args(&self, span: oxc_span::Span) -> Option<&'a oxc_allocator::Vec<'a, Argument<'a>>> {
        match self.stack.last()? {
            AstKind::CallExpression(c) if c.callee.span() == span => Some(&c.arguments),
            AstKind::NewExpression(n) if n.callee.span() == span => Some(&n.arguments),
            _ => None,
        }
    }

    fn is_read_only_open(&self, name: &str, span: oxc_span::Span) -> bool {
        if name != "open" && name != "openSync" {
            return false;
        }
        let Some(args) = self.call_args(span) else { return false };
        match args.get(1) {
            None => true,
            Some(a) => arg_string(a).is_some_and(|f| !f.contains(['w', 'a', '+'])),
        }
    }

    fn check(&mut self, span: oxc_span::Span, module: &str, name: &str) {
        let Some(kind) = sink_kind(module, name) else { return };
        if self.is_read_only_open(name, span) {
            return;
        }
        self.found.push((span.start as usize, kind, format!("{module}.{name}")));
    }
}

impl<'a> Visit<'a> for Refs<'a, '_> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        match kind {
            AstKind::StaticMemberExpression(m) => {
                let name = m.property.name.as_str();
                match &m.object {
                    Expression::Identifier(id) if self.b.ns.contains_key(id.name.as_str()) => {
                        let module = self.b.ns[id.name.as_str()].clone();
                        if !(module == "fs" && name == "promises") {
                            self.check(m.span, &module, name);
                        }
                    }
                    Expression::StaticMemberExpression(inner)
                        if inner.property.name == "promises"
                            && matches!(&inner.object, Expression::Identifier(id) if self.b.ns.get(id.name.as_str()).is_some_and(|m| m == "fs")) =>
                    {
                        self.check(m.span, "fs/promises", name);
                    }
                    Expression::Identifier(id) if id.name == "process" && ["binding", "_linkedBinding", "dlopen"].contains(&name) => {
                        self.found.push((m.span.start as usize, if name == "dlopen" { "addon" } else { "dynamic" }, format!("process.{name}")));
                    }
                    Expression::Identifier(id) if id.name == "globalThis" && name == "fetch" => {
                        self.found.push((m.span.start as usize, "net", "fetch".into()));
                    }
                    _ => {}
                }
            }
            AstKind::IdentifierReference(id) => {
                // A shorthand property (`{ fetch }`) is a name to TypeScript
                let shorthand = matches!(self.stack.last(), Some(AstKind::ObjectProperty(p)) if p.shorthand);
                if !shorthand {
                    let text = id.name.as_str();
                    if let Some((module, name)) = self.b.named.get(text).cloned() {
                        self.check(id.span, &module, &name);
                    } else if !self.b.declared.contains(text) && !self.b.ns.contains_key(text) {
                        if let Some(args) = self.call_args(id.span) {
                            let s = id.span.start as usize;
                            match text {
                                "fetch" => self.found.push((s, "net", "fetch".into())),
                                "WebSocket" => self.found.push((s, "net", "WebSocket".into())),
                                "eval" | "Function" => self.found.push((s, "dynamic", text.into())),
                                "require" if !(args.len() == 1 && arg_string(&args[0]).is_some()) => {
                                    self.found.push((s, "dynamic", "require(computed)".into()))
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            AstKind::ImportExpression(i) if string_of(&i.source).is_none() => {
                self.found.push((i.span.start as usize, "dynamic", "import(computed)".into()));
            }
            _ => {}
        }
        self.stack.push(kind);
    }

    fn leave_node(&mut self, _kind: AstKind<'a>) {
        self.stack.pop();
    }

    fn visit_import_declaration(&mut self, _it: &ImportDeclaration<'a>) {}
    // Types (`let w: Worker`, `typeof fetch`) are not operations
    fn visit_ts_type(&mut self, _it: &TSType<'a>) {}
    fn visit_ts_type_annotation(&mut self, _it: &TSTypeAnnotation<'a>) {}
    fn visit_ts_type_parameter_instantiation(&mut self, _it: &TSTypeParameterInstantiation<'a>) {}
    fn visit_ts_type_parameter_declaration(&mut self, _it: &TSTypeParameterDeclaration<'a>) {}
    fn visit_ts_type_alias_declaration(&mut self, _it: &TSTypeAliasDeclaration<'a>) {}
    fn visit_ts_interface_declaration(&mut self, _it: &TSInterfaceDeclaration<'a>) {}
}

/// The pawtrail annotations of a file (any language with `//` or `/* */` comments). `ends` gives, for a line, the last
/// line of the largest syntax node that starts on it: an annotation on its own line covers that node on the next code line
pub fn annotations_of(file: &str, text: &str, ends: &HashMap<usize, usize>) -> (Vec<Annotation>, Vec<Issue>) {
    let mut annotations = vec![];
    let mut issues = vec![];
    let lines: Vec<&str> = text.split('\n').collect();
    let ann = re!(r"pawtrail:(.*)$");
    for (i, l) in lines.iter().enumerate() {
        let Some(m) = ann.captures(l) else { continue };
        let whole = m.get(0).unwrap();
        let before = &l[..whole.start()];
        if !re!(r"(//|/\*|^\s*\*)\s*$").is_match(before) {
            continue; // "pawtrail:" inside a string or in prose
        }
        let spec = re!(r"\*/\s*$").replace(&m[1], "");
        let parsed = match parse_annotation_text(&spec) {
            Ok(p) => p,
            Err(message) => {
                issues.push(Issue { file: file.into(), line: i + 1, message });
                continue;
            }
        };
        let code = re!(r"(//|/\*)\s*$").replace(before, "");
        let (start, end) = if !is_comment_only(&code) {
            (i + 1, i + 1) // trailing comment: covers its own line
        } else {
            let mut j = i + 1;
            while j < lines.len() && is_comment_only(lines[j]) {
                j += 1;
            }
            (j + 1, ends.get(&(j + 1)).copied().unwrap_or(j + 1))
        };
        annotations.push(Annotation { file: file.into(), line: i + 1, kind: parsed.kind, patterns: parsed.patterns, reason: parsed.reason, start, end });
    }

    (annotations, issues)
}

/// Sinks without an annotation, and annotations without a sink
pub fn cross_check(file: &str, sinks: &[Sink], annotations: &[Annotation], issues: &mut Vec<Issue>) {
    let covers = |a: &Annotation, s: &Sink| a.kind == s.kind && s.line >= a.start && s.line <= a.end;
    for s in sinks {
        if !annotations.iter().any(|a| covers(a, s)) {
            issues.push(Issue { file: file.into(), line: s.line, message: format!("{} ({}) has no pawtrail annotation", s.api, s.kind) });
        }
    }
    for a in annotations {
        if !sinks.iter().any(|s| covers(a, s)) {
            issues.push(Issue {
                file: file.into(),
                line: a.line,
                message: format!("pawtrail: {} annotation does not cover any {} operation (lines {}-{})", a.kind, a.kind, a.start, a.end),
            });
        }
    }
}

pub fn lint_file(file: &str, text: &str) -> (Vec<Sink>, Vec<Annotation>, Vec<Issue>) {
    let mut sinks = vec![];
    let mut annotations = vec![];
    let mut issues = vec![];
    let starts = line_starts(text);
    let line_of = |off: usize| starts.partition_point(|&s| s <= off);

    // --- annotations ---
    // The largest node starting on each line: an annotation on its own line covers the statement that starts on the next
    // code line
    let tree = build_tree(file, text);
    let mut start_node: HashMap<usize, (usize, usize)> = HashMap::new();
    let mut order: Vec<usize> = vec![];
    fn walk(tree: &ast::Tree, i: usize, order: &mut Vec<usize>) {
        order.push(i);
        for &c in &tree.nodes[i].children {
            walk(tree, c, order);
        }
    }
    for &r in &tree.roots {
        walk(&tree, r, &mut order);
    }
    for i in order {
        let n = &tree.nodes[i];
        let l = line_of(n.start);
        let size = n.end - n.start;
        match start_node.get(&l) {
            Some(&(s, e)) if size <= e - s => {}
            _ => {
                start_node.insert(l, (n.start, n.end));
            }
        }
    }

    let ends: HashMap<usize, usize> = start_node.into_iter().map(|(l, (_, e))| (l, line_of(e))).collect();
    let (a, i) = annotations_of(file, text, &ends);
    annotations.extend(a);
    issues.extend(i);

    // --- sinks ---
    let alloc = Allocator::default();
    let ret = ast::parse(&alloc, file, text);
    let mut b = Bindings::default();
    Collect { b: &mut b }.visit_program(&ret.program);
    let mut refs = Refs { b: &b, stack: vec![], found: vec![] };
    refs.visit_program(&ret.program);
    for (off, kind, api) in refs.found {
        sinks.push(Sink { file: file.into(), line: line_of(off), kind, api });
    }

    // --- cross-check ---
    cross_check(file, &sinks, &annotations, &mut issues);
    (sinks, annotations, issues)
}

fn is_source(name: &str) -> bool {
    (re!(r"\.(m|c)?[jt]sx?$").is_match(name) && !name.ends_with(".d.ts") && !name.ends_with(".d.mts")) || name.ends_with(".rs")
}

fn walk_dir(dir: &str, out: &mut Vec<String>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir).map(|d| d.filter_map(|e| e.ok()).collect()).unwrap_or_default();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        if name == "node_modules" || name.starts_with('.') {
            continue;
        }
        let p = util::join(&[dir, &name]);
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            walk_dir(&p, out);
        } else if is_source(&name) {
            out.push(p);
        }
    }
}

pub fn lint_files(files: Vec<String>) -> LintResult {
    let mut result = LintResult { files, ..Default::default() };
    for f in result.files.clone() {
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        if f.ends_with(".rs") {
            let r = crate::lint_rs::lint_file(&f, &text);
            result.sinks.extend(r.sinks);
            result.annotations.extend(r.annotations);
            result.issues.extend(r.issues);
            result.test_code.extend(r.test_code.into_iter().map(|(a, b)| (f.clone(), a, b)));
            continue;
        }
        let (s, a, i) = lint_file(&f, &text);
        result.sinks.extend(s);
        result.annotations.extend(a);
        result.issues.extend(i);
    }
    result
}

pub fn lint(root: &str, sources: &[String]) -> anyhow::Result<LintResult> {
    let mut files = vec![];
    for s in sources {
        let p = util::resolve(&[root, s]);
        let meta = std::fs::metadata(&p).map_err(|e| anyhow::anyhow!("{p}: {e}"))?;
        if meta.is_dir() {
            walk_dir(&p, &mut files);
        } else {
            files.push(p);
        }
    }
    files.sort_by(|a, b| util::js_cmp(a, b));
    Ok(lint_files(files))
}
