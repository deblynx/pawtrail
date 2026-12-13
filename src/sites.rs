//! Sites: the function of the tool a source line is in, by its qualified name (`Report::render`, `Store.flush`,
//! `main/load`), the key of the snapshot's entries (docs/snapshots.md). The key is the name, not the line, so that edits
//! inside a function do not change it.
//!
//! - Rust (syn): functions, methods (`Type::method`, `<Type as Trait>::method`), the default methods of a trait
//!   (`Trait::method`), inside inline modules (`a::f`)
//! - JavaScript and TypeScript (oxc): function declarations, class methods (`Class.method`), object methods (`obj.method`
//!   when the object is assigned to a name, else `method`), functions and arrow functions assigned to a name (`const f =`,
//!   `exports.f =`), class fields holding one (`Class.field`), `export default` (`default`)
//!
//! A named function inside another is `outer/inner`. Closures and other anonymous functions belong to the named function
//! around them; code outside every function is `<module>`.

use crate::ast;
use oxc_allocator::Allocator;
use oxc_ast::AstKind;
use oxc_ast_visit::Visit;
use oxc_span::GetSpan;
use std::collections::HashMap;

/// The site of code outside every function
pub const MODULE: &str = "<module>";

/// A named function of a file
#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    /// The qualified name (the site, without the file)
    pub name: String,
    /// Its first and last line (1-based)
    pub lines: (usize, usize),
    /// Its signature as written, on one line (for the reports; not part of the key)
    pub signature: String,
    /// Its start, in bytes: of two functions around a line, the later start is the inner one
    start: usize,
}

/// The named functions of one file
#[derive(Clone, Debug, Default)]
pub struct Sites {
    pub functions: Vec<Function>,
}

impl Sites {
    /// The functions of a source file (Rust by its extension, else JavaScript or TypeScript)
    pub fn of(file: &str, text: &str) -> Sites {
        let mut functions = if file.ends_with(".rs") { rust(text) } else { js(file, text) };
        functions.sort_by_key(|f| f.start);
        Sites { functions }
    }

    /// The innermost named function around a line, if any
    pub fn function_at(&self, line: usize) -> Option<&Function> {
        self.functions.iter().rev().find(|f| f.lines.0 <= line && line <= f.lines.1)
    }

    /// The qualified name of the function around a line, or `<module>`
    pub fn name_at(&self, line: usize) -> &str {
        self.function_at(line).map_or(MODULE, |f| &f.name)
    }
}

/// The functions of a source file by its path
pub type SitesFn = dyn Fn(&str) -> Sites;

/// The functions of a file read from disk (a file that cannot be read has none: every line is `<module>`)
pub fn read_sites(path: &str) -> Sites {
    std::fs::read_to_string(path).map(|t| Sites::of(path, &t)).unwrap_or_default()
}

/// The sites of files, each parsed once
#[derive(Default)]
pub struct SiteCache<'a> {
    files: HashMap<String, Sites>,
    /// Where the functions of a file come from (default: the file on disk)
    load: Option<&'a SitesFn>,
}

impl<'a> SiteCache<'a> {
    pub fn with(load: Option<&'a SitesFn>) -> SiteCache<'a> {
        SiteCache { files: HashMap::new(), load }
    }

    pub fn sites(&mut self, path: &str) -> &Sites {
        let load = self.load;
        self.files.entry(path.to_string()).or_insert_with(|| load.map_or_else(|| read_sites(path), |f| f(path)))
    }

    /// The site of a line of a file: `<file>#<qualified name>`, the file as given (relative to the root)
    pub fn site(&mut self, path: &str, shown: &str, line: usize) -> String {
        format!("{shown}#{}", self.sites(path).name_at(line))
    }
}

/// Text on one line: runs of whitespace made one space
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

// --- Rust ---

/// A byte offset from proc_macro2's line (1-based) and column (in characters)
fn offset(text: &str, starts: &[usize], line: usize, column: usize) -> usize {
    let start = starts.get(line.saturating_sub(1)).copied().unwrap_or(text.len());
    text[start..].char_indices().nth(column).map_or(text.len(), |(i, _)| start + i)
}

struct RustCollect<'t> {
    text: &'t str,
    starts: Vec<usize>,
    /// Inline modules around
    mods: Vec<String>,
    /// The qualified names of the functions around
    fns: Vec<String>,
    /// The impl or trait around: the prefix of its methods
    owners: Vec<String>,
    out: Vec<Function>,
}

impl RustCollect<'_> {
    fn path(&self, local: &str) -> String {
        match self.fns.last() {
            Some(outer) => format!("{outer}/{local}"),
            None => self.mods.iter().map(|m| format!("{m}::")).collect::<String>() + local,
        }
    }

    fn function(&mut self, name: String, item: proc_macro2::Span, sig: &syn::Signature, visit: impl FnOnce(&mut Self)) {
        let (s, e) = (item.start(), item.end());
        let signature = self.text_of(syn::spanned::Spanned::span(sig));
        let start = offset(self.text, &self.starts, s.line, s.column);
        self.out.push(Function { name: name.clone(), lines: (s.line, e.line), signature, start });
        self.fns.push(name);
        visit(self);
        self.fns.pop();
    }
}

impl RustCollect<'_> {
    /// The text of a span, on one line
    fn text_of(&self, span: proc_macro2::Span) -> String {
        let (a, b) = (span.start(), span.end());
        one_line(&self.text[offset(self.text, &self.starts, a.line, a.column)..offset(self.text, &self.starts, b.line, b.column)])
    }

    /// The last segment of a type's path, without its generics (`Refs<'a, '_>` is `Refs`); other types as written
    /// (`[u8]`)
    fn type_name(&self, ty: &syn::Type) -> String {
        match ty {
            syn::Type::Path(p) => p.path.segments.last().map_or_else(String::new, |s| s.ident.to_string()),
            syn::Type::Reference(r) => self.type_name(&r.elem),
            other => self.text_of(syn::spanned::Spanned::span(other)),
        }
    }
}

impl<'ast> syn::visit::Visit<'ast> for RustCollect<'_> {
    fn visit_item_mod(&mut self, m: &'ast syn::ItemMod) {
        self.mods.push(m.ident.to_string());
        syn::visit::visit_item_mod(self, m);
        self.mods.pop();
    }

    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        let name = self.path(&f.sig.ident.to_string());
        self.function(name, syn::spanned::Spanned::span(f), &f.sig, |s| syn::visit::visit_item_fn(s, f));
    }

    fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
        let ty = self.type_name(&i.self_ty);
        let owner = match &i.trait_ {
            Some((_, t, _)) => {
                let tr = t.segments.last().map_or_else(String::new, |s| s.ident.to_string());
                // (the modules go inside the brackets: `<a::Type as Trait>::m`)
                let ty = match self.fns.last() {
                    Some(_) => ty,
                    None => self.mods.iter().map(|m| format!("{m}::")).collect::<String>() + &ty,
                };
                format!("<{ty} as {tr}>")
            }
            None => ty,
        };
        self.owners.push(owner);
        syn::visit::visit_item_impl(self, i);
        self.owners.pop();
    }

    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        let owner = self.owners.last().cloned().unwrap_or_default();
        let local = format!("{owner}::{}", f.sig.ident);
        let name = if owner.starts_with('<') { self.fns.last().map_or(local.clone(), |o| format!("{o}/{local}")) } else { self.path(&local) };
        self.function(name, syn::spanned::Spanned::span(f), &f.sig, |s| syn::visit::visit_impl_item_fn(s, f));
    }

    fn visit_item_trait(&mut self, t: &'ast syn::ItemTrait) {
        self.owners.push(t.ident.to_string());
        syn::visit::visit_item_trait(self, t);
        self.owners.pop();
    }

    fn visit_trait_item_fn(&mut self, f: &'ast syn::TraitItemFn) {
        if f.default.is_none() {
            return;
        }
        let owner = self.owners.last().cloned().unwrap_or_default();
        let name = self.path(&format!("{owner}::{}", f.sig.ident));
        self.function(name, syn::spanned::Spanned::span(f), &f.sig, |s| syn::visit::visit_trait_item_fn(s, f));
    }
}

fn rust(text: &str) -> Vec<Function> {
    let Ok(file) = syn::parse_file(text) else { return vec![] };
    let mut c = RustCollect { text, starts: ast::line_starts(text), mods: vec![], fns: vec![], owners: vec![], out: vec![] };
    syn::visit::Visit::visit_file(&mut c, &file);
    c.out
}

// --- JavaScript and TypeScript ---

struct JsCollect<'a, 't> {
    text: &'t str,
    starts: Vec<usize>,
    stack: Vec<AstKind<'a>>,
    /// The named functions around: (their span, their qualified name)
    fns: Vec<((u32, u32), String)>,
    out: Vec<Function>,
}

/// Expressions that only wrap the value: `(f)`, `f as T`, `f satisfies T`, `f!`
fn is_wrapper(k: &AstKind) -> bool {
    matches!(
        k,
        AstKind::ParenthesizedExpression(_)
            | AstKind::TSAsExpression(_)
            | AstKind::TSSatisfiesExpression(_)
            | AstKind::TSNonNullExpression(_)
            | AstKind::TSTypeAssertion(_)
    )
}

impl<'a> JsCollect<'a, '_> {
    /// The ancestor `up` levels above the node being entered (0: its parent), past the wrappers
    fn ancestor(&self, mut from: usize) -> Option<(usize, AstKind<'a>)> {
        loop {
            let k = *self.stack.get(self.stack.len().checked_sub(from + 1)?)?;
            if !is_wrapper(&k) {
                return Some((from, k));
            }
            from += 1;
        }
    }

    /// The name a value at this place is known by: `const x =`, `a.b =`, `export default`, a class field
    fn bound_name(&self, from: usize) -> Option<(String, usize)> {
        let (i, k) = self.ancestor(from)?;
        let name = match k {
            AstKind::VariableDeclarator(d) => d.id.get_identifier_name()?.to_string(),
            AstKind::AssignmentExpression(a) => {
                let left = self.text.get(a.left.span().start as usize..a.left.span().end as usize)?;
                if !left.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$' || c == '.' || c.is_whitespace()) {
                    return None;
                }
                left.split_whitespace().collect()
            }
            AstKind::ExportDefaultDeclaration(_) => "default".to_string(),
            _ => return None,
        };
        Some((name, i))
    }

    /// The name of the class whose body the node being entered is in (its parent: the method or the field)
    fn class_name(&self) -> String {
        let class = self.stack.iter().rposition(|k| matches!(k, AstKind::Class(_)));
        let Some(i) = class else { return "<class>".into() };
        if let AstKind::Class(c) = self.stack[i] {
            if let Some(id) = &c.id {
                return id.name.to_string();
            }
        }
        // An anonymous class: by the name it is bound to
        let from = self.stack.len() - i;
        self.bound_name(from).map_or_else(|| "<class>".into(), |(n, _)| n)
    }

    /// The local name of the function being entered, and the node that holds it (where the signature starts)
    fn name_of(&self, kind: &AstKind<'a>) -> Option<(String, u32)> {
        if let AstKind::Function(f) = kind {
            if let Some(id) = &f.id {
                // (a function expression keeps the name it is bound to: `const f = function g()` is f)
                if let Some((n, i)) = self.bound_name(0) {
                    return Some((n, self.stack[self.stack.len() - 1 - i].span().start));
                }
                return Some((id.name.to_string(), f.span.start));
            }
        }
        let (_, parent) = self.ancestor(0)?;
        match parent {
            AstKind::MethodDefinition(m) => Some((format!("{}.{}", self.class_name(), m.key.name()?.display()), m.span.start)),
            AstKind::PropertyDefinition(p) => Some((format!("{}.{}", self.class_name(), p.key.name()?.display()), p.span.start)),
            // (its value, past the wrappers: `save: (() => 1)` is save, as `save: () => 1` is; a function in a computed key
            // has no name to give)
            AstKind::ObjectProperty(p) => {
                let key = p.key.name()?.display().to_string();
                // The object's name, when it is bound to one: past the property (0) and the object (1)
                let (pi, _) = self.ancestor(0)?;
                let object_name = self.bound_name(pi + 2).map(|(n, _)| n);
                Some((object_name.map_or(key.clone(), |o| format!("{o}.{key}")), p.span.start))
            }
            _ => {
                let (n, i) = self.bound_name(0)?;
                Some((n, self.stack[self.stack.len() - 1 - i].span().start))
            }
        }
    }

    fn line(&self, off: u32) -> usize {
        self.starts.partition_point(|&s| s <= off as usize)
    }
}

impl<'a> Visit<'a> for JsCollect<'a, '_> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        let body = match &kind {
            AstKind::Function(f) => f.body.as_ref().map(|b| b.span.start),
            AstKind::ArrowFunctionExpression(f) => Some(f.body.span().start),
            _ => None,
        };
        if let Some(body) = body {
            if let Some((local, sig_start)) = self.name_of(&kind) {
                let name = match self.fns.last() {
                    Some((_, outer)) => format!("{outer}/{local}"),
                    None => local,
                };
                let span = kind.span();
                let mut signature = one_line(self.text.get(sig_start as usize..body as usize).unwrap_or(""));
                signature.truncate(signature.trim_end_matches(['{', ' ']).len());
                self.out.push(Function {
                    name: name.clone(),
                    lines: (self.line(span.start), self.line(span.end.saturating_sub(1))),
                    signature,
                    start: span.start as usize,
                });
                self.fns.push(((span.start, span.end), name));
            }
        }
        self.stack.push(kind);
    }

    fn leave_node(&mut self, kind: AstKind<'a>) {
        self.stack.pop();
        let span = kind.span();
        if matches!(kind, AstKind::Function(_) | AstKind::ArrowFunctionExpression(_)) && self.fns.last().is_some_and(|(s, _)| *s == (span.start, span.end)) {
            self.fns.pop();
        }
    }
}

fn js(file: &str, text: &str) -> Vec<Function> {
    let alloc = Allocator::default();
    let ret = ast::parse(&alloc, file, text);
    let mut c = JsCollect { text, starts: ast::line_starts(text), stack: vec![], fns: vec![], out: vec![] };
    c.visit_program(&ret.program);
    c.out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(file: &str, text: &str) -> Vec<(String, (usize, usize))> {
        Sites::of(file, text).functions.into_iter().map(|f| (f.name, f.lines)).collect()
    }

    #[test]
    fn rust_functions_methods_and_modules() {
        let text = "\
use std::fs;
fn hook_dir() {
    let w = |p: &str| fs::write(p, \"\");
    fn inner() {}
}
struct Report;
impl Report {
    pub fn render(&self) -> String { String::new() }
}
impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { Ok(()) }
}
mod a {
    pub fn f() {}
    impl<'x> Visit<'x> for Refs<'x, '_> { fn leave_node(&mut self) {} }
}
trait T { fn d(&self) { } fn r(&self); }
";
        assert_eq!(
            names("x.rs", text),
            [
                ("hook_dir".into(), (2, 5)),
                ("hook_dir/inner".into(), (4, 4)),
                ("Report::render".into(), (8, 8)),
                ("<Report as Display>::fmt".into(), (11, 11)),
                ("a::f".into(), (14, 14)),
                ("<a::Refs as Visit>::leave_node".into(), (15, 15)),
                ("T::d".into(), (17, 17)),
            ]
        );
        let s = Sites::of("x.rs", text);
        assert_eq!(s.name_at(3), "hook_dir");
        assert_eq!(s.name_at(4), "hook_dir/inner");
        assert_eq!(s.name_at(1), MODULE);
        assert_eq!(s.name_at(6), MODULE);
        assert_eq!(s.function_at(8).unwrap().signature, "fn render(&self) -> String");
    }

    #[test]
    fn js_functions_classes_objects_and_bindings() {
        let text = "\
import fs from 'node:fs';
export function save(p) {
  [1].forEach(() => fs.writeFileSync(p, ''));
  function load() { return 1; }
}
class Store {
  flush() {}
  static open() {}
  #hidden() {}
  write = async (x) => {};
}
const api = {
  get() {},
  post: function () {},
  put: (a) => a,
};
const f = function g() {};
exports.run = () => {};
export default function () {}
const K = class { m() {} };
fs.writeFileSync('top', '');
";
        assert_eq!(
            names("app.mts", text),
            [
                ("save".into(), (2, 5)),
                ("save/load".into(), (4, 4)),
                ("Store.flush".into(), (7, 7)),
                ("Store.open".into(), (8, 8)),
                ("Store.hidden".into(), (9, 9)),
                ("Store.write".into(), (10, 10)),
                ("api.get".into(), (13, 13)),
                ("api.post".into(), (14, 14)),
                ("api.put".into(), (15, 15)),
                ("f".into(), (17, 17)),
                ("exports.run".into(), (18, 18)),
                ("default".into(), (19, 19)),
                ("K.m".into(), (20, 20)),
            ]
        );
        let s = Sites::of("app.mts", text);
        assert_eq!(s.name_at(3), "save");
        assert_eq!(s.name_at(21), MODULE);
        assert_eq!(s.function_at(2).unwrap().signature, "function save(p)");
        assert_eq!(s.function_at(10).unwrap().signature, "write = async (x) =>");
    }

    #[test]
    fn a_function_keeps_its_name_through_wrappers_and_plain_assignments() {
        let text = "const f = (function g() {});\nconst h = (() => 1) as unknown;\na_b.$c = function () {};\na[0] = function () {};\nconst api = {\n  save: (() => 1),\n  load: (function () {}) as unknown,\n  [function () {}.name]: 2,\n  [(() => 1)]: 3,\n};\n";
        assert_eq!(
            names("w.mts", text),
            [("f".into(), (1, 1)), ("h".into(), (2, 2)), ("a_b.$c".into(), (3, 3)), ("api.save".into(), (6, 6)), ("api.load".into(), (7, 7))]
        );
        let s = Sites::of("w.mts", text);
        assert_eq!(s.function_at(1).unwrap().signature, "f = (function g()");
        assert_eq!(s.function_at(2).unwrap().signature, "h = (() =>");
    }

    #[test]
    fn anonymous_functions_belong_to_the_named_one_around_them() {
        let text = "function main() {\n  setTimeout(function () {\n    run();\n  });\n  call({ cb() {} });\n}\n";
        let s = Sites::of("a.js", text);
        assert_eq!(s.name_at(3), "main");
        // (an object passed as an argument has no name: its method is named by its key)
        assert_eq!(s.name_at(5), "main/cb");
    }

    #[test]
    fn a_file_that_does_not_parse_has_no_functions() {
        assert!(Sites::of("x.rs", "fn (").functions.is_empty());
        assert_eq!(Sites::default().name_at(1), MODULE);
    }
}
