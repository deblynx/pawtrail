//! The lint of Rust sources: the sinks (external operations through the standard library, HTTP crates and the escape
//! hatches), the pawtrail annotations (the same comments as in JavaScript) and the test code inside the
//! source files (`#[cfg(test)]` and `#[test]` items, whose operations are the tests', not the tool's).
//!
//! Names are resolved through the `use` declarations of the file (`use std::fs;` then `fs::write`, `use std::process::Command`
//! then `Command::new`); like the JavaScript lint, it reads each file on its own, without types: a function passed around
//! or a trait method on a value is not seen, which is why the run is recorded too.

use crate::lint::{annotations_of, cross_check, Annotation, Issue, Sink};
use proc_macro2::Span;
use std::collections::HashMap;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

pub struct RustLint {
    pub sinks: Vec<Sink>,
    pub annotations: Vec<Annotation>,
    pub issues: Vec<Issue>,
    /// First and last line of each test item
    pub test_code: Vec<(usize, usize)>,
}

/// The kind and the API of a sink, by its full path (`std::fs::write`)
fn sink_kind(path: &str) -> Option<&'static str> {
    const FS_WRITE: [&str; 17] = [
        "std::fs::write",
        "std::fs::create_dir",
        "std::fs::create_dir_all",
        "std::fs::remove_file",
        "std::fs::remove_dir",
        "std::fs::remove_dir_all",
        "std::fs::rename",
        "std::fs::copy",
        "std::fs::hard_link",
        "std::fs::soft_link",
        "std::fs::set_permissions",
        "std::fs::File::create",
        "std::fs::File::create_new",
        "std::fs::OpenOptions::new",
        "std::fs::DirBuilder::new",
        "std::os::unix::fs::symlink",
        "std::os::unix::fs::chown",
    ];
    const NET: [&str; 8] = [
        "std::net::TcpStream::connect",
        "std::net::TcpStream::connect_timeout",
        "std::net::UdpSocket::bind",
        "std::net::TcpListener::bind",
        "std::os::unix::net::UnixStream::connect",
        "std::os::unix::net::UnixDatagram::bind",
        "std::os::unix::net::UnixDatagram::unbound",
        "std::os::unix::net::UnixListener::bind",
    ];
    if FS_WRITE.contains(&path) {
        return Some("fs.write");
    }
    if NET.contains(&path) {
        return Some("net");
    }
    if path == "std::process::Command::new" {
        return Some("exec");
    }
    // HTTP clients: any function of these crates that makes a request or a client
    for c in ["ureq::", "reqwest::", "hyper::", "hf_hub::", "attohttpc::", "isahc::", "curl::"] {
        if path.starts_with(c) {
            let last = path.rsplit("::").next().unwrap_or("");
            if ["get", "post", "put", "delete", "head", "patch", "request", "agent", "new", "builder", "new_agent", "connect", "from_env"].contains(&last) {
                return Some("net");
            }
        }
    }
    // Escape hatches: raw system calls and native libraries
    if let Some(f) = path.strip_prefix("libc::") {
        const RAW: [&str; 20] = [
            "syscall", "open", "open64", "openat", "creat", "unlink", "unlinkat", "rename", "renameat", "mkdir", "mkdirat", "execv", "execve", "execvp",
            "fork", "vfork", "connect", "socket", "dlopen", "ptrace",
        ];
        if RAW.contains(&f) {
            return Some("dynamic");
        }
    }
    if path.starts_with("libloading::Library::new") {
        return Some("addon");
    }
    None
}

/// The `use` declarations: a local name and its full path
#[derive(Default)]
struct Uses {
    names: HashMap<String, String>,
    globs: Vec<String>,
}

impl Uses {
    fn add(&mut self, prefix: &str, tree: &syn::UseTree) {
        let join = |a: &str, b: &str| if a.is_empty() { b.to_string() } else { format!("{a}::{b}") };
        match tree {
            syn::UseTree::Path(p) => self.add(&join(prefix, &p.ident.to_string()), &p.tree),
            syn::UseTree::Name(n) => {
                let name = n.ident.to_string();
                if name == "self" {
                    let last = prefix.rsplit("::").next().unwrap_or(prefix).to_string();
                    self.names.insert(last, prefix.to_string());
                } else {
                    self.names.insert(name.clone(), join(prefix, &name));
                }
            }
            syn::UseTree::Rename(r) => {
                let full = if r.ident == "self" { prefix.to_string() } else { join(prefix, &r.ident.to_string()) };
                self.names.insert(r.rename.to_string(), full);
            }
            syn::UseTree::Glob(_) => self.globs.push(prefix.to_string()),
            syn::UseTree::Group(g) => g.items.iter().for_each(|t| self.add(prefix, t)),
        }
    }

    /// Full paths a path may stand for (more than one with glob imports)
    fn resolve(&self, segs: &[String]) -> Vec<String> {
        let Some(first) = segs.first() else { return vec![] };
        let rest = segs[1..].join("::");
        let with = |head: &str| if rest.is_empty() { head.to_string() } else { format!("{head}::{rest}") };
        let first = first.trim_start_matches("::");
        if let Some(full) = self.names.get(first) {
            return vec![with(full)];
        }
        let mut out = vec![segs.join("::").trim_start_matches("::").to_string()];
        out.extend(self.globs.iter().map(|g| format!("{g}::{}", segs.join("::"))));
        out
    }
}

/// The value of a cfg predicate in a build without `test`: false, true, or unknown (it depends on other options)
fn cfg_without_test(m: &syn::Meta) -> Option<bool> {
    match m {
        syn::Meta::Path(p) => p.is_ident("test").then_some(false),
        syn::Meta::NameValue(_) => None,
        syn::Meta::List(l) => {
            let args: Vec<syn::Meta> =
                l.parse_args_with(syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated).ok()?.into_iter().collect();
            let vals: Vec<Option<bool>> = args.iter().map(cfg_without_test).collect();
            // all: false if one is false, true if all are true; any: true if one is true, false if all are false
            if l.path.is_ident("all") {
                if vals.contains(&Some(false)) {
                    Some(false)
                } else {
                    vals.iter().all(|v| *v == Some(true)).then_some(true)
                }
            } else if l.path.is_ident("any") {
                if vals.contains(&Some(true)) {
                    Some(true)
                } else {
                    vals.iter().all(|v| *v == Some(false)).then_some(false)
                }
            } else if l.path.is_ident("not") {
                // (one predicate in valid Rust; an empty `not()` is unknown)
                args.first().and_then(cfg_without_test).map(|v| !v)
            } else {
                None
            }
        }
    }
}

/// Test code: a test function (#[test], #[tokio::test], ...) or an item that is compiled only with `test`: its cfg is
/// false in every build without it (#[cfg(test)], #[cfg(all(test, unix))]; not #[cfg(not(test))] nor #[cfg(any(test, x))])
fn is_test_attr(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        let p = a.path();
        if p.is_ident("test") || p.segments.last().is_some_and(|s| s.ident == "test") {
            return true;
        }
        p.is_ident("cfg") && a.parse_args::<syn::Meta>().is_ok_and(|m| cfg_without_test(&m) == Some(false))
    })
}

struct Collect<'u> {
    uses: &'u Uses,
    sinks: Vec<(usize, &'static str, String)>,
    test_code: Vec<(usize, usize)>,
    /// line -> (end line, end column) of the largest node that starts there
    ends: HashMap<usize, (usize, usize)>,
    in_test: usize,
}

impl Collect<'_> {
    fn node(&mut self, span: Span) {
        let (s, e) = (span.start(), span.end());
        let cur = self.ends.entry(s.line).or_insert((e.line, e.column));
        if (e.line, e.column) > *cur {
            *cur = (e.line, e.column);
        }
    }

    fn test_item(&mut self, attrs: &[syn::Attribute], span: Span) -> bool {
        if is_test_attr(attrs) {
            // From the attribute on; the outermost only
            if self.in_test == 0 {
                let start = attrs.first().map_or(span.start().line, |a| a.span().start().line);
                self.test_code.push((start, span.end().line));
            }
            true
        } else {
            false
        }
    }
}

impl<'ast> Visit<'ast> for Collect<'_> {
    fn visit_item(&mut self, i: &'ast syn::Item) {
        self.node(i.span());
        if let syn::Item::ForeignMod(m) = i {
            if self.in_test == 0 {
                self.sinks.push((
                    m.span().start().line,
                    "dynamic",
                    format!("extern {}", m.abi.name.as_ref().map_or("\"C\"".into(), |n| format!("\"{}\"", n.value()))),
                ));
            }
        }
        let attrs: &[syn::Attribute] = match i {
            syn::Item::Fn(f) => &f.attrs,
            syn::Item::Mod(m) => &m.attrs,
            syn::Item::Impl(m) => &m.attrs,
            _ => &[],
        };
        let test = self.test_item(attrs, i.span());
        self.in_test += test as usize;
        visit::visit_item(self, i);
        self.in_test -= test as usize;
    }

    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        self.node(f.span());
        let test = self.test_item(&f.attrs, f.span());
        self.in_test += test as usize;
        visit::visit_impl_item_fn(self, f);
        self.in_test -= test as usize;
    }

    fn visit_stmt(&mut self, s: &'ast syn::Stmt) {
        self.node(s.span());
        visit::visit_stmt(self, s);
    }

    fn visit_expr(&mut self, e: &'ast syn::Expr) {
        self.node(e.span());
        visit::visit_expr(self, e);
    }

    fn visit_local(&mut self, l: &'ast syn::Local) {
        self.node(l.span());
        visit::visit_local(self, l);
    }

    fn visit_expr_path(&mut self, p: &'ast syn::ExprPath) {
        if self.in_test == 0 {
            let segs: Vec<String> = p.path.segments.iter().map(|s| s.ident.to_string()).collect();
            for full in self.uses.resolve(&segs) {
                if let Some(kind) = sink_kind(&full) {
                    self.sinks.push((p.span().start().line, kind, full));
                    break;
                }
            }
        }
        visit::visit_expr_path(self, p);
    }

    // Macros are not expanded; their tokens are not code here
}

pub fn lint_file(file: &str, text: &str) -> RustLint {
    let mut issues = vec![];
    let parsed = match syn::parse_file(text) {
        Ok(f) => f,
        Err(e) => {
            let line = e.span().start().line;
            issues.push(Issue { file: file.into(), line, message: format!("cannot parse: {e}") });
            return RustLint { sinks: vec![], annotations: vec![], issues, test_code: vec![] };
        }
    };
    let mut uses = Uses::default();
    // Every `use` in the file, wherever it is (the names are resolved per file, like the JavaScript lint)
    struct UseVisitor<'a>(&'a mut Uses);
    impl<'ast> Visit<'ast> for UseVisitor<'_> {
        fn visit_item_use(&mut self, u: &'ast syn::ItemUse) {
            self.0.add("", &u.tree);
        }
    }
    UseVisitor(&mut uses).visit_file(&parsed);
    let mut c = Collect { uses: &uses, sinks: vec![], test_code: vec![], ends: HashMap::new(), in_test: 0 };
    c.visit_file(&parsed);
    let sinks: Vec<Sink> = c.sinks.into_iter().map(|(line, kind, api)| Sink { file: file.into(), line, kind, api }).collect();
    let ends: HashMap<usize, usize> = c.ends.into_iter().map(|(l, (e, _))| (l, e)).collect();
    // Test code needs no annotations (its operations are checked against allow.tests)
    let in_test = |line: usize| c.test_code.iter().any(|&(a, b)| line >= a && line <= b);
    let (annotations, ann_issues) = annotations_of(file, text, &ends);
    let annotations: Vec<Annotation> = annotations.into_iter().filter(|a| !in_test(a.line)).collect();
    issues.extend(ann_issues.into_iter().filter(|i| !in_test(i.line)));
    cross_check(file, &sinks, &annotations, &mut issues);
    RustLint { sinks, annotations, issues, test_code: c.test_code }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_sinks_through_use_declarations_and_skips_test_code() {
        let src = r#"use std::fs::{self, File};
use std::process::Command as Cmd;
use std::io::Write;

fn f(p: &str) {
    fs::write(p, "x").unwrap();
    let mut f = File::create(p).unwrap();
    f.write_all(b"x").unwrap();
    std::fs::read_to_string(p).unwrap();
    // pawtrail: exec git -- runs git
    Cmd::new("git")
        .arg("status")
        .status()
        .unwrap();
    let _ = std::net::TcpStream::connect("1.2.3.4:80");
    unsafe { libc::syscall(1) };
}

extern "C" {
    fn puts(s: *const u8) -> i32;
}

#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        std::fs::write("/tmp/x", "y").unwrap();
    }
}
"#;
        let r = lint_file("/r/src/a.rs", src);
        let got: Vec<String> = r.sinks.iter().map(|s| format!("{} {} {}", s.line, s.kind, s.api)).collect();
        assert_eq!(
            got,
            [
                "6 fs.write std::fs::write",
                "7 fs.write std::fs::File::create",
                "11 exec std::process::Command::new",
                "15 net std::net::TcpStream::connect",
                "16 dynamic libc::syscall",
                "19 dynamic extern \"C\"",
            ]
        );
        assert_eq!(r.annotations.iter().map(|a| (a.line, a.start, a.end)).collect::<Vec<_>>(), [(10, 11, 14)]);
        assert_eq!(r.issues.len(), 5, "all but the annotated Command::new");
        assert_eq!(r.test_code, [(23, 29)]);
    }
}
