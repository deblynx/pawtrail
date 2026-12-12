//! The parts on their own: patterns, stacks, strace, annotations, lint, coverage, classification and the reports

mod common;

use common::TempDir;
use pawtrail::classify::classify;
use pawtrail::coverage::{collect_coverage, line_ranges, Counts, FileCoverage, Missed};
use pawtrail::lang::Lang;
use pawtrail::lint::{lint_file, parse_annotation_text, LintResult, Sink};
use pawtrail::patterns::{matches, Vars};
use pawtrail::report;
use pawtrail::stack::{package_of, parse_stack};
use pawtrail::strace::{cstring, parse_strace};
use pawtrail::verify::{Capture, Finding, Summary};
use serde_json::{json, Value};
use std::collections::HashMap;

fn vars() -> Vars {
    [("tmp", "/t"), ("home", "/h"), ("node", "/usr/bin/node"), ("repo", "/t/*")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

#[test]
fn patterns_paths_variables_net_and_exec() {
    let v = vars();
    let m = |kind: &str, p: &str, t: &str| matches(kind, p, t, &v).unwrap();
    assert!(m("fs.write", "{tmp}/**", "/t/a/b"));
    assert!(m("fs.write", "{tmp}/**", "/t"), "dir/** matches the directory itself");
    assert!(!m("fs.write", "{tmp}/**", "/tx/a"));
    assert!(m("fs.write", "{tmp}/*.txt", "/t/a.txt"));
    assert!(!m("fs.write", "{tmp}/*.txt", "/t/d/a.txt"));
    assert!(m("fs.write", "{repo}/**", "/t/x-1/docs/a.svg"), "variables may hold globs");
    assert!(m("net", "127.0.0.1:*", "127.0.0.1:8080"));
    assert!(!m("net", "127.0.0.1:*", "10.0.0.1:8080"));
    assert!(m("net", "unix:{tmp}/**", "unix:/t/s.sock"));
    assert!(m("exec", "{node}", "/usr/bin/node"));
    assert!(m("exec", "git", "/usr/local/bin/git"), "a bare name matches the basename");
    let e = matches("fs.write", "{nope}/**", "/x", &v).unwrap_err();
    assert!(e.contains("unknown variable {nope}"), "{e}");
}

#[test]
fn stack_frames_file_urls_async_frames_and_packages() {
    let frames = parse_stack(
        [
            "Error",
            "    at Object.connect (node:net:246:17)",
            "    at fetch (/r/node_modules/undici/index.js:155:10)",
            "    at async load (file:///r/src/a%20b.mts:12:3)",
            "    at /r/src/c.mts:1:2",
        ]
        .join("\n")
        .as_str(),
    );
    let got: Vec<(String, i64)> = frames.iter().map(|f| (f.file.clone(), f.line)).collect();
    let want = [("node:net", 246), ("/r/node_modules/undici/index.js", 155), ("/r/src/a b.mts", 12), ("/r/src/c.mts", 1)];
    assert_eq!(got, want.map(|(f, l)| (f.to_string(), l)).to_vec());
    assert_eq!(package_of("/r/node_modules/undici/lib/x.js").as_deref(), Some("undici"));
    assert_eq!(package_of("/r/node_modules/a/node_modules/@scope/b/x.js").as_deref(), Some("@scope/b"));
    assert_eq!(package_of("/r/src/x.mts"), None);
}

#[test]
fn strace_writes_resumed_calls_threads_processes_and_sockets() {
    assert_eq!(cstring(r#"a\346\227\245\x41\""#), "a日A\"");
    let log = [
        r#"100  execve("/usr/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0"#,
        r#"100  clone3({flags=CLONE_VM|CLONE_FS|CLONE_THREAD|CLONE_SIGHAND, exit_signal=0}, 88) = 101"#,
        r#"101  openat(AT_FDCWD</w>, "out/a.txt", O_WRONLY|O_CREAT|O_TRUNC|O_CLOEXEC, 0666 <unfinished ...>"#,
        r#"100  openat(AT_FDCWD</w>, "src/x.mts", O_RDONLY|O_CLOEXEC) = 5</w/src/x.mts>"#,
        r#"101  <... openat resumed>) = 21</w/out/a.txt>"#,
        r#"100  openat(AT_FDCWD</w>, "\346\227\245.txt", O_WRONLY|O_CREAT, 0666) = 6</w/\346\227\245.txt>"#,
        r#"100  mkdir("rel/dir", 0777) = -1 EROFS (Read-only file system)"#,
        r#"100  renameat2(AT_FDCWD</w>, "a.tmp", AT_FDCWD</w>, "b", 0) = 0"#,
        r#"100  connect(22<socket:[1]>, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("192.0.2.1")}, 16) = -1 ENETUNREACH (Network is unreachable)"#,
        r#"100  connect(23<socket:[2]>, {sa_family=AF_UNIX, sun_path="/run/x.sock"}, 110) = 0"#,
        r#"100  connect(24<socket:[3]>, {sa_family=AF_INET, sin_port=htons(8080), sin_addr=inet_addr("127.0.0.1")}, 16) = -1 EINPROGRESS (Operation now in progress)"#,
        r#"100  vfork() = 102"#,
        r#"102  execve("/bin/sh", ["sh", "-c", "true"], 0x0 /* 3 vars */) = 0"#,
    ]
    .join("\n");
    let r = parse_strace(&log, "/w");
    let ev: Vec<(i64, &str, &str, String)> =
        r.events.iter().map(|e| (e.pid, e.kind, e.target.as_str(), if e.ok { "ok".into() } else { e.errno.clone().unwrap() })).collect();
    let want = [
        (100, "fs.write", "/w/out/a.txt", "ok"), // thread 101 belongs to process 100
        (100, "fs.write", "/w/日.txt", "ok"),    // -y escapes non-ASCII bytes
        (100, "fs.write", "/w/rel/dir", "EROFS"),
        (100, "fs.write", "/w/b", "ok"),
        (100, "net", "192.0.2.1:443", "ENETUNREACH"),
        (100, "net", "unix:/run/x.sock", "ok"),
        (100, "net", "127.0.0.1:8080", "ok"), // non-blocking connect: in progress is a connection
        (102, "exec", "/bin/sh", "ok"),
    ];
    assert_eq!(ev, want.map(|(p, k, t, s)| (p, k, t, s.to_string())).to_vec());
    assert_eq!(r.procs[&102].parent, Some(100));
    assert_eq!(r.procs[&102].argv.as_deref(), Some(&["sh".to_string(), "-c".into(), "true".into()][..]));
}

/// strace outside the sandbox: bwrap's own operations are not the tool's, and the ids of the sandbox's PID namespace (the
/// JS hook's) map to strace's
#[test]
fn strace_of_the_sandbox_from_outside() {
    let log = [
        r#"10  execve("/usr/bin/bwrap", ["bwrap", "--ro-bind", "/", "/"], 0x0 /* 3 vars */) = 0"#,
        r#"10  clone(child_stack=NULL, flags=CLONE_NEWNS|CLONE_NEWPID|CLONE_NEWNET|SIGCHLD) = 11"#,
        r#"11  mkdir("newroot", 0755) = 0"#,
        r#"11  openat(AT_FDCWD, "/proc/self/uid_map", O_WRONLY|O_CLOEXEC) = 3</proc/11/uid_map>"#,
        r#"11  clone(child_stack=NULL, flags=CLONE_CHILD_CLEARTID|CLONE_CHILD_SETTID|SIGCHLD, child_tidptr=0x7f) = 2 /* 12 in strace's PID NS */"#,
        r#"12  execve("/usr/local/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = -1 ENOENT (No such file or directory)"#,
        r#"12  execve("/usr/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0"#,
        // the command execs again (rustup's cargo execs the toolchain's): still the command's start
        r#"12  execve("/usr/local/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0"#,
        r#"12  clone3({flags=CLONE_VM|CLONE_FS|CLONE_THREAD|CLONE_SIGHAND, exit_signal=0}, 88) = 3 /* 13 in strace's PID NS */"#,
        r#"13  openat(AT_FDCWD</w>, "a.txt", O_WRONLY|O_CREAT|O_TRUNC, 0666) = 21</w/a.txt>"#,
        r#"12  vfork() = 4 /* 14 in strace's PID NS */"#,
        r#"14  execve("/bin/sh", ["sh", "-c", "true"], 0x0 /* 3 vars */) = 0"#,
    ]
    .join("\n");
    let r = parse_strace(&log, "/w");
    let ev: Vec<(i64, &str, &str)> = r.events.iter().map(|e| (e.pid, e.kind, e.target.as_str())).collect();
    assert_eq!(ev, [(12, "fs.write", "/w/a.txt"), (14, "exec", "/bin/sh")]);
    assert!(r.started);
    assert_eq!(r.ns_pids, HashMap::from([(2, 12), (3, 13), (4, 14)]));
    assert!(r.procs[&10].sandbox && r.procs[&11].sandbox && !r.procs[&12].sandbox && !r.procs[&14].sandbox);
    assert_eq!(r.procs[&14].parent, Some(12));
    // Without the sandbox around it (records made by hand): the first process is the command
    assert!(parse_strace(r#"1  execve("/usr/bin/node", ["node"], 0x0 /* 3 vars */) = 0"#, "/w").started);
    assert!(!parse_strace(r#"10  execve("/usr/bin/bwrap", ["bwrap"], 0x0 /* 3 vars */) = 0"#, "/w").started);
}

/// What is test code in a Rust file: only what is compiled with `test` alone
#[test]
fn rust_test_code_is_what_only_test_builds_compile() {
    let src = r#"
#[cfg(not(test))]
fn a() { std::fs::write("a", "x").unwrap(); }
#[cfg(any(test, feature = "x"))]
fn b() { std::fs::write("b", "x").unwrap(); }
#[cfg(all(unix, not(not(test))))]
fn c() { std::fs::write("c", "x").unwrap(); }
#[cfg(test)]
mod tests { fn d() { std::fs::write("d", "x").unwrap(); } }
#[cfg(all(test, unix))]
fn e() { std::fs::write("e", "x").unwrap(); }
#[tokio::test]
async fn f() { std::fs::write("f", "x").unwrap(); }
"#;
    let l = pawtrail::lint_rs::lint_file("/r/src/a.rs", src);
    let lines: Vec<usize> = l.sinks.iter().map(|s| s.line).collect();
    assert_eq!(lines, [3, 5], "the sinks outside test code");
    assert!(l.issues.is_empty(), "a sink needs no annotation: {:?}", l.issues);
}

/// The same, nested: negations of all and any, an impl compiled for tests only; and what comes after test code is not
/// (an extern block after a test is a sink); annotations in test code are not read, outside they are (for `pawtrail
/// snapshot import`), and a malformed one is left out
#[test]
fn rust_test_code_nested_and_what_follows_it() {
    let src = r#"
#[cfg(not(all(not(test))))]
fn g() { std::fs::write("g", "x").unwrap(); }
#[cfg(any(test, all(test, unix)))]
fn h() { std::fs::write("h", "x").unwrap(); }
struct S;
#[cfg(test)]
impl S { fn i() { std::fs::write("i", "x").unwrap(); } }
#[test]
fn t() {
    // pawtrail: fs.write {tmp}/**
    std::fs::write("t", "x").unwrap();
}
extern "C" {}
// pawtrail: fs.write {tmp}/**
fn k() { std::fs::write("k", "x").unwrap(); }
"#;
    let l = pawtrail::lint_rs::lint_file("/r/src/a.rs", src);
    let sinks: Vec<(usize, &str)> = l.sinks.iter().map(|s| (s.line, s.api.as_str())).collect();
    assert_eq!(sinks, [(14, "extern \"C\""), (16, "std::fs::write")], "the sinks outside test code");
    assert!(l.issues.is_empty(), "{:?}", l.issues);
    assert!(l.annotations.is_empty(), "the one in test code, and one without a reason: {:?}", l.annotations);
    let src = src.replace("// pawtrail: fs.write {tmp}/**\nfn k", "// pawtrail: fs.write {tmp}/** -- k's\nfn k");
    let l = pawtrail::lint_rs::lint_file("/r/src/a.rs", &src);
    assert_eq!(l.annotations.iter().map(|a| (a.line, a.reason.as_str())).collect::<Vec<_>>(), [(15, "k's")]);
}

#[test]
fn secrets_in_call_arguments_are_masked() {
    use pawtrail::util::redact;
    for (given, want) in [
        (
            r#"curl -H "Authorization: Bearer abcdefghijkl" https://u:pw@h/x?token=abc&x=1"#,
            r#"curl -H "Authorization: Bearer <secret>" https://u:<secret>@h/x?token=<secret>&x=1"#,
        ),
        // The fake secrets are put together from pieces, so that secret scanners do not take the source for a leak
        (concat!("git push https://ghp", "_0123456789abcdefghijABCDEFGHIJ@github.com/o/r"), "git push https://<secret>@github.com/o/r"),
        ("--password=hunter2 -k", "--password=<secret> -k"),
        ("API_KEY=xyz node a.js", "API_KEY=<secret> node a.js"),
        (concat!("-----BEGIN RSA ", "PRIVATE KEY-----\nAAA\n-----END RSA ", "PRIVATE KEY-----"), "<private key>"),
        ("plain/path/key.txt --keep", "plain/path/key.txt --keep"),
        // an option and its value as two arguments: in a command string, and in an argument list as strace prints it
        ("sh -c tool --password CANARY --verbose", "sh -c tool --password <secret> --verbose"),
        ("tool --password-file /run/p --verbose", "tool --password-file /run/p --verbose"),
        // a value the shell reads as one word: quoted, escaped, or both, all of it
        ("true --password 'ALPHA SECRET_TAIL' --x", "true --password <secret> --x"),
        (r#"true --token "A \"B\" C"x'y z' next"#, "true --token <secret> next"),
        (r"true --api-key A\ B next", "true --api-key <secret> next"),
        ("true --password 'unterminated SECRET", "true --password <secret>"),
        (r#"true --password="a b" PASSWORD='c d' x"#, "true --password=<secret> PASSWORD=<secret> x"),
        ("https://h/x?token=a%20b&x=1", "https://h/x?token=<secret>&x=1"),
    ] {
        assert_eq!(redact(given), want, "{given}");
    }
    use pawtrail::util::redact_strace;
    for (given, want) in [
        (
            r#"execve("/usr/bin/tool", ["tool", "--api-key", "CANARY", "-v"], 0x0 /* 3 vars */)"#,
            r#"execve("/usr/bin/tool", ["tool", "--api-key", "<secret>", "-v"], 0x0 /* 3 vars */)"#,
        ),
        (r#"["tool", "--token", "CA\"NARY"]"#, r#"["tool", "--token", "<secret>"]"#),
        // each string is decoded first: the shell's quotes inside, strace's escapes around them
        (r#"["sh", "-c", "true --password 'ALPHA SECRET_TAIL' && echo ok"]"#, r#"["sh", "-c", "true --password <secret> && echo ok"]"#),
        (r#"["sh", "-c", "true --password \"ALPHA SECRET_TAIL\" x"]"#, r#"["sh", "-c", "true --password <secret> x"]"#),
        (r#"["sh", "-c", "echo plain \"text\""]"#, r#"["sh", "-c", "echo plain \"text\""]"#),
        // a masked string is quoted again as strace would: quotes, backslashes, new lines, tabs, other control characters
        (r#"["sh", "-c", "echo \"a\\b\"\n\t\1; tool --password X"]"#, r#"["sh", "-c", "echo \"a\\b\"\n\t\x01; tool --password <secret>"]"#),
    ] {
        assert_eq!(redact_strace(given), want, "{given}");
    }
    let params = serde_json::json!(["true", ["--password", "A B"], { "cwd": "/", "x": "--token 'C D'" }]);
    assert_eq!(pawtrail::util::redact_value(&params), serde_json::json!(["true", ["--password", "<secret>"], { "cwd": "/", "x": "--token <secret>" }]));
    let argv: Vec<String> = ["tool", "--password", "CANARY", "--db-token", "-DASH_SECRET", "--key", "k", "-v"].map(String::from).to_vec();
    // the value after a secret option is masked whatever it starts with
    assert_eq!(pawtrail::util::redact_argv(&argv), ["tool", "--password", "<secret>", "--db-token", "<secret>", "--key", "<secret>", "-v"]);
    assert_eq!(redact("tool --password -DASH_SECRET x"), "tool --password <secret> x");
    assert_eq!(
        pawtrail::util::redact_value(&serde_json::json!(["true", ["--password", "-DASH_SECRET"]])),
        serde_json::json!(["true", ["--password", "<secret>"]])
    );
    // Fields named like a secret or data, as the hook masks them (a record it did not write: older, or made by hand); what
    // the hook masked already is kept, not measured again
    assert_eq!(
        pawtrail::util::redact_value(&serde_json::json!([{
            "password": "hunter2", "apiToken": "日本", "Input": "stdin", "key": { "a": 1 }, "cert": 3, "auth": null,
            "secret": "<7 characters>", "cwd": "/x", "nested": { "db_password": "pw", "mode": 420 },
            "token": "<hunter2", "passwd": "hunter2>", "cmd": "<--password=abc>"
        }])),
        serde_json::json!([{
            "password": "<7 characters>", "apiToken": "<2 characters>", "Input": "<5 characters>", "key": "<key>", "cert": "<cert>",
            "auth": null, "secret": "<7 characters>", "cwd": "/x", "nested": { "db_password": "<2 characters>", "mode": 420 },
            "token": "<8 characters>", "passwd": "<8 characters>", "cmd": "<--password=<secret>"
        }])
    );
    // A long command: masked before strace's arguments are cut to 300 characters; a string that was cut is left out
    let long = format!(
        "1  execve(\"/usr/bin/node\", [\"node\"], 0x0 /* 3 vars */) = 0\n1  vfork() = 2\n2  execve(\"/bin/sh\", [\"sh\", \"-c\", \"true --password CANARY {}\"], 0x0 /* 3 vars */) = 0",
        "x".repeat(600)
    );
    let r = parse_strace(&long, "/w");
    assert_eq!(r.events.len(), 1);
    assert!(r.events[0].args.contains("--password <secret>") && !r.events[0].args.contains("CANARY"), "{}", r.events[0].args);
    assert!(!pawtrail::util::redact_strace(&r.events[0].args).contains("CANARY"));
    let cut = format!(r#"["sh", "-c", "true --password CANARY {}…"#, "x".repeat(250));
    assert_eq!(pawtrail::util::redact_strace(&cut), r#"["sh", "-c", "<…>"#);
    let cut = format!(r#""/bin/sh", ["sh", "-c", "echo {}…"#, "x".repeat(250));
    assert_eq!(pawtrail::util::redact_strace(&cut), r#""/bin/sh", ["sh", "-c", "<…>"#);
}

#[test]
fn annotation_text() {
    let p = parse_annotation_text(" fs.write {tmp}/**, {home}/.x -- why").unwrap();
    assert_eq!((p.kind.as_str(), p.patterns, p.reason.as_str()), ("fs.write", vec!["{tmp}/**".to_string(), "{home}/.x".into()], "why"));
    let p = parse_annotation_text(" dynamic -- loads a plugin").unwrap();
    assert_eq!((p.kind.as_str(), p.patterns.len(), p.reason.as_str()), ("dynamic", 0, "loads a plugin"));
    let err = |t: &str| parse_annotation_text(t).err().unwrap();
    assert!(err(" fs.write {tmp}/**").contains("reason is missing"));
    assert!(err(" disk {tmp} -- x").contains("unknown kind"));
    assert!(err(" net -- x").contains("needs target patterns"));
    // The first " -- " ends the patterns: a pattern written as "--" is that separator (found by the property test
    // annotations_parse_back, whose generator made one); later ones stay in the reason
    assert!(err(" fs.write -- -- a)").contains("needs target patterns"));
    let p = parse_annotation_text(" fs.write a, -- -- b").unwrap();
    assert_eq!((p.patterns, p.reason.as_str()), (vec!["a".to_string()], "-- b"));
    let p = parse_annotation_text(" net * -- why -- and how").unwrap();
    assert_eq!(p.reason, "why -- and how");
}

#[test]
fn lint_finds_sinks_through_every_kind_of_import_and_only_those() {
    let src = r#"
import fs, { writeFileSync as w, readFileSync } from 'node:fs';
import * as cp from 'child_process';
import { fetch as uf } from 'undici';
import { fetch } from './remote.mts';
import type { Worker } from 'node:worker_threads';
const { spawn } = require('node:child_process');
const fsp = require('fs').promises;
let x: Worker | undefined;
let y: typeof fs.writeFileSync;
readFileSync('a');
fs.openSync('a', 'r');
fs.openSync('a', 'w');
w('a', 'b');
fs.promises.rm('a');
cp.execFileSync('git');
spawn('x');
uf('http://a');
fetch('http://b');
globalThis.fetch('http://c');
eval('1');
new Function('return 1');
import(name);
"#;
    let (sinks, _, issues) = lint_file("/r/x.mts", src);
    let got: Vec<String> = sinks.iter().map(|s| format!("{} {} {}", s.line, s.kind, s.api)).collect();
    assert_eq!(
        got,
        [
            "13 fs.write fs.openSync",
            "14 fs.write fs.writeFileSync",
            "15 fs.write fs/promises.rm",
            "16 exec child_process.execFileSync",
            "17 exec child_process.spawn",
            "18 net undici.fetch",
            "20 net fetch",
            "21 dynamic eval",
            "22 dynamic Function",
            "23 dynamic import(computed)",
        ]
    );
    assert!(issues.is_empty(), "a sink needs no annotation: {issues:?}");
}

#[test]
fn lint_annotations_cover_the_next_statement_or_their_own_line() {
    let src = "import fs from 'node:fs';
// pawtrail: fs.write {tmp}/** -- covers the whole statement below
fs.writeFileSync(
  p,
  fs.readFileSync(q),
);
fs.rmSync(p); // pawtrail: fs.write {tmp}/** -- trailing
// pawtrail: net * -- nothing here connects
fs.mkdirSync(p);
// pawtrail: fs.write {tmp}/**
fs.unlinkSync(p);
";
    let (_, annotations, issues) = lint_file("/r/x.mts", src);
    // (read for `pawtrail snapshot import`; the one without a reason is left out, and nothing is a problem)
    assert_eq!(annotations.iter().map(|a| (a.line, a.start, a.end)).collect::<Vec<_>>(), [(2, 3, 6), (7, 7, 7), (8, 9, 9)]);
    assert!(issues.is_empty(), "{issues:?}");
}

/// An annotation on its own line covers the next code line's largest statement, over comments and blank lines between;
/// with only comments after it, it covers nothing
#[test]
fn lint_annotations_skip_comments_and_take_the_largest_statement() {
    let src = "import fs from 'node:fs';
// pawtrail: fs.write {tmp}/** -- over the comments and the blank line
// more words
/* and more */

fs.writeFileSync(p, 'x');
// pawtrail: fs.write {tmp}/** -- the largest statement on the line, not the first
f(); g(
  1,
  fs.rmSync(p));
// pawtrail: fs.write {tmp}/** -- nothing after it
// the end
";
    let (_, annotations, issues) = lint_file("/r/x.mts", src);
    assert_eq!(annotations.iter().map(|a| (a.line, a.start, a.end)).collect::<Vec<_>>(), [(2, 6, 6), (7, 8, 10), (11, 14, 14)]);
    assert!(issues.is_empty(), "{issues:?}");
}

fn file_url(p: &str) -> String {
    format!("file://{p}")
}

#[test]
fn coverage_nested_ranges_lines_merged_across_processes() {
    let dir = TempDir::new("pawtrail-cov-");
    let src = dir.path("a.mts");
    let text = "function a() {\n  return 1;\n}\n// comment\nfunction b() {\n  return 2;\n}\nfunction c() {\n  return 3;\n}\na();\n";
    std::fs::write(&src, text).unwrap();
    let func = |name: &str, count: i64| {
        let start = text.find(&format!("function {name}")).unwrap();
        let end = start + text[start..].find("}\n").unwrap() + 1;
        json!({ "ranges": [{ "startOffset": start, "endOffset": end, "count": count }] })
    };
    let whole = json!({ "ranges": [{ "startOffset": 0, "endOffset": text.len(), "count": 1 }] });
    let url = file_url(&src);
    // Process 1 ran a(); process 2 ran c(); nobody ran b()
    std::fs::create_dir(dir.path("cov")).unwrap();
    let write =
        |n: u32, f: Vec<Value>| std::fs::write(dir.path(&format!("cov/{n}.json")), json!({ "result": [{ "url": url, "functions": f }] }).to_string()).unwrap();
    write(1, vec![whole.clone(), func("a", 1), func("b", 0), func("c", 0)]);
    write(2, vec![whole, func("a", 0), func("b", 0), func("c", 1)]);
    let other = dir.path("never.mts");
    std::fs::write(&other, "export const x = 1;\n").unwrap();
    let c = collect_coverage(&dir.path("cov"), &[src, other]);
    assert_eq!((c[0].lines, c[0].covered, c[0].uncovered.clone(), c[0].not_loaded), (7, 5, vec![5, 6], false));
    assert_eq!((c[1].lines, c[1].covered, c[1].not_loaded), (1, 0, true));
    assert_eq!(line_ranges(&[1, 2, 3, 7, 9, 10], 12, Lang::En), "1-3, 7, 9-10");
    assert_eq!(line_ranges(&[1, 3, 5], 2, Lang::En), "1, 3, … (1 more)");
    assert_eq!(line_ranges(&[1, 3], 2, Lang::En), "1, 3", "exactly as many as shown: nothing more");
    assert_eq!(line_ranges(&[1, 3, 5], 2, Lang::Ja), "1, 3, …(ほか 1 箇所)");
}

/// Where the code of a block that never ran starts (past spaces, braces and comments, but not into a regex or a
/// product), how its line is quoted, which ranges are nothing to run, and the exclusions of several lines
#[test]
fn coverage_where_the_code_of_a_missed_block_starts() {
    let dir = TempDir::new("pawtrail-cov-");
    let src = dir.path("a.mts");
    let long = format!("if (a) {{ {}", "z".repeat(100));
    let text = [
        "function f() {}",            // 1: a function at the very start of the file
        "g((x));",                    // 2: a branch right after a parenthesis
        "if (a) { /re/.test(s); }",   // 3: a regex is code, not a comment
        "if (a) { a*b; }",            // 4: a product is not a comment
        "if (a) { /*/ x */ y(); }",   // 5: `/*/` opens a comment, it does not close one
        "function h() { return 1; }", // 6: after the return, nothing to run
        long.as_str(),                // 7: a line of 100 characters from its code on: quoted whole
        "// coverage: ignore next 2 -- two lines",
        "k();",
        "k();",
        "k();",
        "// coverage: ignore stop",
        "",
    ]
    .join("\n");
    std::fs::write(&src, &text).unwrap();
    let at = |line: usize, snippet: &str| {
        let start: usize = text.split('\n').take(line - 1).map(|l| l.len() + 1).sum();
        start + text.split('\n').nth(line - 1).unwrap().find(snippet).unwrap()
    };
    let block = |line: usize, from: &str, len: usize| json!({ "startOffset": at(line, from), "endOffset": at(line, from) + len, "count": 0 });
    let functions = vec![
        json!({ "functionName": "", "ranges": [{ "startOffset": 0, "endOffset": text.len(), "count": 1 }] }),
        json!({ "functionName": "f", "ranges": [{ "startOffset": 0, "endOffset": 15, "count": 0 }] }),
        json!({ "functionName": "", "ranges": [
            { "startOffset": 0, "endOffset": text.len(), "count": 1 },
            block(2, "x", 1),
            block(3, "{", 17),
            block(4, "{", 8),
            block(5, "{", 17),
            block(7, "{", 102),
        ] }),
        json!({ "functionName": "h", "ranges": [
            { "startOffset": at(6, "function"), "endOffset": at(6, "function") + 26, "count": 1 },
            block(6, " }", 2),
        ] }),
    ];
    std::fs::create_dir(dir.path("cov")).unwrap();
    std::fs::write(dir.path("cov/1.json"), json!({ "result": [{ "url": file_url(&src), "functions": functions }] }).to_string()).unwrap();
    let c = &collect_coverage(&dir.path("cov"), &[src])[0];
    let missed: Vec<(usize, usize, &str, &str)> = c.missed.iter().map(|m| (m.line, m.col, m.kind, m.code.as_str())).collect();
    assert_eq!(
        missed,
        [
            (1, 1, "function", "function f() {}"),
            (2, 4, "branch", "x));"),
            (3, 10, "branch", "/re/.test(s); }"),
            (4, 10, "branch", "a*b; }"),
            (5, 19, "branch", "y(); }"),
            (7, 10, "branch", &"z".repeat(100)[..]),
        ]
    );
    let ignored: Vec<(usize, Vec<usize>)> = c.ignored.iter().map(|g| (g.line, g.lines.clone())).collect();
    assert_eq!(ignored, [(8, vec![9, 10])]);
    let problems: Vec<(usize, &str)> = c.problems.iter().map(|p| (p.line, p.message.as_str())).collect();
    assert_eq!(problems, [(12, "coverage: ignore stop without start")]);
}

/// A range with no code is no block, even with code right after it; a line comment on the last line but one, before a
/// last line of one character and no final line break, is skipped to that character
#[test]
fn coverage_ranges_at_their_edges() {
    let dir = TempDir::new("pawtrail-cov-");
    let src = dir.path("a.mts");
    let text = "x();\nif (a) {}y();\nif (b) { // c\nk";
    std::fs::write(&src, text).unwrap();
    let at = |s: &str| text.find(s).unwrap();
    let functions = vec![json!({ "functionName": "", "ranges": [
            { "startOffset": 0, "endOffset": text.len(), "count": 1 },
            { "startOffset": at("{}"), "endOffset": at("{}") + 2, "count": 0 },
            { "startOffset": at("{ //"), "endOffset": text.len(), "count": 0 },
        ] })];
    std::fs::create_dir(dir.path("cov")).unwrap();
    std::fs::write(dir.path("cov/1.json"), json!({ "result": [{ "url": file_url(&src), "functions": functions }] }).to_string()).unwrap();
    let c = &collect_coverage(&dir.path("cov"), &[src])[0];
    let missed: Vec<(usize, usize, &str, &str)> = c.missed.iter().map(|m| (m.line, m.col, m.kind, m.code.as_str())).collect();
    assert_eq!(missed, [(4, 1, "branch", "k")]);
    assert_eq!(c.branches.total, 1, "the empty range is no branch");
}

#[test]
fn coverage_exclusions_need_a_reason_and_are_reported() {
    let dir = TempDir::new("pawtrail-cov-");
    let src = dir.path("a.mts");
    let text = [
        "export function f(win: boolean) {",               // 1
        "  // coverage: ignore next -- Windows only",      // 2
        "  if (win) return 'a';",                          // 3 excluded
        "  // coverage: ignore start -- unreachable here", // 4
        "  const x = 1;",                                  // 5 excluded
        "  const y = 2;",                                  // 6 excluded
        "  // coverage: ignore stop",                      // 7
        "  // coverage: ignore next",                      // 8 no reason: not honored
        "  return x + y;",                                 // 9
        "}",                                               // 10
        "",
    ]
    .join("\n");
    std::fs::write(&src, text).unwrap();
    let c = &collect_coverage(&dir.path("none"), &[src])[0];
    let ignored: Vec<(usize, Vec<usize>, &str)> = c.ignored.iter().map(|g| (g.line, g.lines.clone(), g.reason.as_str())).collect();
    assert_eq!(ignored, [(2, vec![3], "Windows only"), (4, vec![5, 6], "unreachable here")]);
    let problems: Vec<(usize, &str)> = c.problems.iter().map(|p| (p.line, p.message.as_str())).collect();
    assert_eq!(problems, [(8, r#"coverage: ignore needs a reason (after " -- ")"#)]);
    assert_eq!(c.uncovered, [1, 9]);
}

#[test]
fn coverage_functions_never_called_and_branches_never_taken() {
    let dir = TempDir::new("pawtrail-cov-");
    let src = dir.path("a.mts");
    let text = [
        "export function f(x: number) {",             // 1
        "  if (x > 0) {",                             // 2
        "    return 'pos';",                          // 3
        "  }",                                        // 4
        "  return x < 0 ? 'neg' : 'zero';",           // 5
        "}",                                          // 6
        "export const g = (y: number) => y * 2;",     // 7
        "// coverage: ignore next -- never in tests", // 8
        "export const h = () => 1;",                  // 9
        "",
    ]
    .join("\n");
    std::fs::write(&src, &text).unwrap();
    let at = |s: &str, from: usize| from + text[from..].find(s).unwrap();
    let range = |s: &str, count: i64, from: usize| json!({ "startOffset": at(s, from), "endOffset": at(s, from) + s.len(), "count": count });
    let f_body = &text[at("export function f", 0)..at("}\nexport const g", 0) + 1];
    let whole = json!({ "ranges": [{ "startOffset": 0, "endOffset": text.len(), "count": 1 }] });
    let f = |pos: i64, neg: i64, zero: i64| {
        json!({ "functionName": "f", "ranges": [
            range(f_body, pos + neg + zero, 0),
            range("{\n    return 'pos';\n  }", pos, 0),
            range("  return x < 0 ? 'neg' : 'zero';\n", neg + zero, 0), // after the if's return
            range("'neg'", neg, 0),
            range("'zero'", zero, 0),
            range("\n", 0, at("return 'pos';", 0)), // V8's continuation after a return: nothing to run
        ]})
    };
    let g = json!({ "functionName": "g", "ranges": [range("(y: number) => y * 2", 0, 0)] });
    let h = json!({ "functionName": "h", "ranges": [range("() => 1", 0, 0)] });
    let url = file_url(&src);
    std::fs::create_dir(dir.path("cov")).unwrap();
    // Process 1 took the positive branch, process 2 the negative one; nobody the zero one, nobody called g (h is excluded)
    for (n, fx) in [(1, f(1, 0, 0)), (2, f(0, 1, 0))] {
        let data = json!({ "result": [{ "url": url, "functions": [whole, fx, g, h] }] });
        std::fs::write(dir.path(&format!("cov/{n}.json")), data.to_string()).unwrap();
    }
    let c = &collect_coverage(&dir.path("cov"), &[src])[0];
    assert_eq!((c.functions.total, c.functions.covered), (2, 1));
    assert_eq!((c.branches.total, c.branches.covered), (4, 3));
    let missed: Vec<(usize, usize, &str, Option<&str>, &str)> = c.missed.iter().map(|m| (m.line, m.col, m.kind, m.name.as_deref(), m.code.as_str())).collect();
    assert_eq!(missed, [(5, 26, "branch", None, "'zero';"), (7, 18, "function", Some("g"), "(y: number) => y * 2;")]);
}

#[test]
fn classify_high_review_and_low() {
    let file = "/r/src/x.mts".to_string();
    let text = [
        "import fs from 'node:fs';",                           // 1
        "export function f(a: number, o: { k: number }) {",    // 2
        "  if (a === 1) return undefined;",                    // 3
        "  if (a === 2) throw new Error(`bad ${String(a)}`);", // 4
        "  if (a === 3) fs.writeFileSync(p, a);",              // 5
        "  if (a === 4) o.k = a;",                             // 6
        "  if (a === 5) console.log(a);",                      // 7
        "  for (;;) { if (a) break; }",                        // 8
        "  let b = 0; if (a === 6) b = 1;",                    // 9
        "  return a > 0 ? 'pos' : 'neg';",                     // 10
        "}",                                                   // 11
        "export const g = () => {};",                          // 12
        "",
    ]
    .join("\n");
    let m = |s: &str, kind: &'static str| {
        let start = text.find(s).unwrap();
        Missed { line: 0, col: 0, kind, name: None, code: s.into(), start, end: start + s.len(), risk: None }
    };
    let missed = vec![
        m("return undefined;", "branch"),
        m("throw new Error(`bad ${String(a)}`);", "branch"),
        m("fs.writeFileSync(p, a);", "branch"),
        m("o.k = a;", "branch"),
        m("console.log(a);", "branch"),
        m("break;", "branch"),
        m("b = 1;", "branch"),
        m("'neg'", "branch"),
        m("() => {}", "function"),
    ];
    let mut coverage = vec![FileCoverage {
        file: file.clone(),
        lines: 0,
        covered: 0,
        uncovered: vec![],
        executable: vec![],
        not_loaded: false,
        ignored: vec![],
        problems: vec![],
        functions: Counts { total: 0, covered: 0 },
        branches: Counts { total: 0, covered: 0 },
        missed,
    }];
    let lint = LintResult {
        files: vec![file.clone()],
        sinks: vec![Sink { file: file.clone(), line: 5, kind: "fs.write", api: "fs.writeFileSync".into() }],
        ..Default::default()
    };
    classify(&mut coverage, &lint, &HashMap::from([(file, text)]));
    let got: Vec<String> = coverage[0].missed.iter().map(|x| format!("{} {}", x.risk.as_ref().unwrap().level, x.risk.as_ref().unwrap().rule)).collect();
    assert_eq!(got, ["low value", "low throw", "high external-op", "review state", "review call", "low control", "low local", "low value", "low empty"]);
}

fn summary() -> Summary {
    Summary {
        hook_events: 1,
        strace_events: 1,
        processes: 1,
        hooked_processes: 1,
        sinks: 2,
        entries: 2,
        entries_seen: 1,
        lines: Some(pawtrail::verify::Counts { total: 10, covered: 9 }),
        functions: None,
        branches: None,
        cut_stacks: 0,
    }
}

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn html_a_self_contained_page_with_the_data_embedded_safely() {
    let dir = TempDir::new("pawtrail-html-");
    std::fs::create_dir(dir.path("src")).unwrap();
    let src = dir.path("src/a.mts");
    std::fs::write(&src, "export const x = '</script><script>alert(1)</script>';\n").unwrap();
    let captures = vec![Capture {
        source: "js",
        ok: true,
        basis: "allow.tests".into(),
        kind: "fs.write".into(),
        ops: strings(&["writeFile"]),
        targets: strings(&["</script>"]),
        count: 1,
        confirmed: 1,
        ..Default::default()
    }];
    let coverage = vec![FileCoverage {
        file: src.clone(),
        lines: 1,
        covered: 1,
        uncovered: vec![],
        executable: vec![1],
        not_loaded: false,
        ignored: vec![],
        problems: vec![],
        functions: Counts { total: 0, covered: 0 },
        branches: Counts { total: 0, covered: 0 },
        missed: vec![],
    }];
    let lint = LintResult { files: vec![src], ..Default::default() };
    let data = report::html_data(&dir.0, &summary(), &[], &captures, &[], None, Some(&coverage), &lint, "1970-01-01T00:00:00.000Z", Lang::En);
    let page = report::render_html(&data);
    assert!(page.starts_with("<!doctype html>"));
    assert!(!page.contains("<script src=") && !page.contains("<link "), "nothing loaded from elsewhere");
    // Only the page's own two script elements end; the data's "</script>" is escaped
    assert_eq!(page.matches("</script>").count(), 2);
    let start = page.find(r#"<script type="application/json" id="data">"#).unwrap() + r#"<script type="application/json" id="data">"#.len();
    let json_text = &page[start..start + page[start..].find("</script>").unwrap()];
    let back: Value = serde_json::from_str(json_text).unwrap();
    assert_eq!(back["files"][0]["file"], "src/a.mts");
    assert_eq!(back["lang"], "en");
    assert!(page.contains(r#"<html lang="en">"#));
    // In Japanese: the page's language, and the texts the page shows
    let ja = report::html_data(&dir.0, &summary(), &[], &captures, &[], None, Some(&coverage), &lint, "1970-01-01T00:00:00.000Z", Lang::Ja);
    assert_eq!(ja["lang"], "ja");
    assert_eq!(ja["text"]["rule"]["new"], "新しい操作(スナップショットのどの項目でも説明されない)");
    assert_eq!(ja["text"]["risk"]["review"], "要確認");
    assert!(report::render_html(&ja).contains(r#"<html lang="ja">"#));
    assert!(back["files"][0]["source"].as_str().unwrap().contains("</script><script>alert"));
    assert_eq!(back["captures"][0]["targets"][0], "</script>");
}

#[test]
fn comment_a_short_summary_with_a_marker_failures_first() {
    let findings = vec![Finding {
        rule: "new",
        fail: true,
        number: Some(1),
        kind: Some("net".into()),
        targets: strings(&["1.2.3.4:80"]),
        site: Some("src/a.mts#f".into()),
        at: Some("src/a.mts:3".into()),
        entry: Some(pawtrail::snapshot::Entry { site: "src/a.mts#f".into(), kind: "net".into(), via: None, target: "1.2.3.4:80".into(), reason: None }),
        tests: strings(&["t1"]),
        count: 2,
        ..Default::default()
    }];
    let captures = vec![
        Capture {
            source: "js",
            rule: Some("new"),
            kind: "net".into(),
            ops: strings(&["fetch"]),
            site: Some("src/a.mts#f".into()),
            count: 2,
            ..Default::default()
        },
        Capture {
            source: "js",
            ok: true,
            basis: "allow.tests".into(),
            kind: "fs.write".into(),
            ops: strings(&["writeFile"]),
            site: Some("test/a.test.mts".into()),
            count: 1,
            confirmed: 1,
            ..Default::default()
        },
    ];
    let md = report::comment_markdown("x", "/r", &summary(), &findings, &captures, None, None, Lang::En);
    assert!(md.starts_with(&format!("{}\n", report::COMMENT_MARKER)));
    assert!(md.contains("❌ Failures: 1"), "{md}");
    assert!(md.contains("| Lines | 90.0% (9 / 10) |"), "{md}");
    assert!(md.contains("### Differences from the snapshot"), "{md}");
    assert!(md.contains("| 1 | `src/a.mts#f` (src/a.mts:3) | net |  | `1.2.3.4:80` | 1.2.3.4:80 | t1 | 2 |"), "{md}");
    assert!(md.contains("External operations of the tool (1 rows"), "{md}");
    assert!(md.encode_utf16().count() < 60_100);
    // The same in Japanese
    let md = report::comment_markdown("x", "/r", &summary(), &findings, &captures, None, None, Lang::Ja);
    assert!(md.contains("❌ 失敗 1 件"));
    assert!(md.contains("| 行 | 90.0%(9 / 10) |"));
    assert!(md.contains("### スナップショットとの違い"), "{md}");
    assert!(md.contains("| 1 | `src/a.mts#f` (src/a.mts:3) | net |  | `1.2.3.4:80` | 1.2.3.4:80 | t1 | 2 |"), "{md}");
    assert!(md.contains("ツール本体の外部操作(1 行"));
}

/// The code that never ran, the exclusions, the sinks not reached and a cut stack, in report.md and in the comment, in
/// both languages; and a comment that would be too long for GitHub is cut
#[test]
fn reports_list_what_never_ran_and_the_exclusions_in_both_languages() {
    use pawtrail::coverage::{Ignored, Risk};
    let coverage = vec![FileCoverage {
        file: "/r/src/a.mts".into(),
        lines: 10,
        covered: 7,
        uncovered: vec![4, 5, 6],
        executable: (1..=10).collect(),
        not_loaded: false,
        ignored: vec![
            Ignored { line: 8, lines: vec![8, 9], reason: "another OS".into(), risk: Some(Risk { level: "review", rule: "call" }) },
            Ignored { line: 10, lines: vec![10], reason: "defensive".into(), risk: Some(Risk { level: "low", rule: "throw" }) },
        ],
        problems: vec![],
        functions: Counts { total: 3, covered: 2 },
        branches: Counts { total: 4, covered: 3 },
        missed: vec![
            Missed {
                line: 4,
                col: 1,
                kind: "function",
                name: Some("save".into()),
                code: "function save() {".into(),
                start: 0,
                end: 1,
                risk: Some(Risk { level: "high", rule: "external-op" }),
            },
            Missed {
                line: 6,
                col: 3,
                kind: "branch",
                name: None,
                code: "if (x) `y`".into(),
                start: 2,
                end: 3,
                risk: Some(Risk { level: "low", rule: "value" }),
            },
        ],
    }];
    let lint =
        LintResult { sinks: vec![Sink { file: "/r/src/a.mts".into(), line: 5, kind: "fs.write", api: "fs.writeFileSync".into() }], ..Default::default() };
    let mut s = summary();
    s.functions = Some(pawtrail::verify::Counts { total: 3, covered: 2 });
    s.branches = Some(pawtrail::verify::Counts { total: 4, covered: 3 });
    s.cut_stacks = 2;

    let md = report::markdown(&[], &s, &[], &[], None, Some(&coverage), Some(&lint), "/r", Lang::En);
    for want in [
        "- Functions: 66.7% (2 / 3), branches: 75.0% (3 / 4)",
        "force-frame-pointers=yes` so that it can follow them): 2",
        "| src/a.mts | 70.0% | 66.7% | 75.0% | **1** / 1 (lines 5) | 4-6 | 3 |",
        "### Code that never ran (2: high 1, check 0, low 1)",
        "| high | src/a.mts:4:1 | function save | contains an external operation | `function save() {` |",
        "| low | src/a.mts:6:3 | branch | only a value | `if (x) 'y'` |",
        "### Lines excluded from coverage (2)",
        "| check | src/a.mts:8 | 8-9 | another OS | calls a function |",
    ] {
        assert!(md.contains(want), "{want}\n{md}");
    }
    let md = report::markdown(&[], &s, &[], &[], None, Some(&coverage), Some(&lint), "/r", Lang::Ja);
    for want in [
        "- 関数: 66.7%(2 / 3)、分岐: 75.0%(3 / 4)",
        "でビルドすると辿れる): 2 件",
        "| src/a.mts | 70.0% | 66.7% | 75.0% | **1** / 1(5 行) | 4-6 | 3 |",
        "### 通らなかった処理(2 件: 高 1、要確認 0、低 1)",
        "| 高 | src/a.mts:4:1 | 関数 save | 外部操作を含む | `function save() {` |",
        "### カバレッジから除外した行(2 箇所)",
        "| 要確認 | src/a.mts:8 | 8-9 | another OS | 関数を呼ぶ |",
    ] {
        assert!(md.contains(want), "{want}\n{md}");
    }

    let comment = report::comment_markdown("x", "/r", &s, &[], &[], None, Some(&coverage), Lang::En);
    assert!(comment.contains("| Stacks | "), "the cut stacks in the comment too: {comment}");
    for want in [
        "| Exclusions | 2 (high 0, check 1, low 1) |",
        "| `src/a.mts` | 70.0% | 66.7% | 75.0% | 4:1 high, 6:3 low |",
        "Exclusions classified \"high\" or \"check\" (1)",
        "| check | `src/a.mts:8` | another OS |",
    ] {
        assert!(comment.contains(want), "{want}\n{comment}");
    }
    let comment = report::comment_markdown("x", "/r", &s, &[], &[], None, Some(&coverage), Lang::Ja);
    for want in ["| 除外 | 2 か所(高 0、要確認 1、低 1) |", "| `src/a.mts` | 70.0% | 66.7% | 75.0% | 4:1 高、6:3 低 |", "除外のうち「高」「要確認」(1 か所)"]
    {
        assert!(comment.contains(want), "{want}\n{comment}");
    }

    // Too long for a comment: cut, with a pointer to report.html
    let many: Vec<Finding> = (0..2000)
        .map(|i| Finding { rule: "unannotated", fail: true, kind: Some("net".into()), targets: vec![format!("10.0.0.{i}:80")], count: 1, ..Default::default() })
        .collect();
    let captures: Vec<Capture> = (0..2000)
        .map(|i| Capture {
            source: "js",
            rule: Some("unannotated"),
            kind: "net".into(),
            ops: vec!["x".repeat(40)],
            site: Some(format!("src/f{i}.mts:1")),
            count: 1,
            ..Default::default()
        })
        .collect();
    for (lang, tail) in [(Lang::En, "… (cut: too long; see report.html)"), (Lang::Ja, "…(長すぎるので省略。report.html を参照)")] {
        let c = report::comment_markdown("x", "/r", &s, &many, &captures, None, None, lang);
        assert!(c.trim_end().ends_with(tail), "{lang:?}");
        assert!(c.encode_utf16().count() < 60_100);
        assert!(c.contains(lang.pick("1960 more (see report.html)", "ほか 1960 件(report.html を参照)")), "{lang:?}");
    }
}

/// Every syscall that writes, links, connects or sends is an operation, with its target resolved against the working
/// directory or the directory descriptor; reads are not
#[test]
fn strace_every_kind_of_write_with_its_target() {
    let log = [
        r#"100  execve("/usr/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0"#,
        r#"100  open("o1", O_WRONLY|O_APPEND) = 3</w/o1>"#,
        r#"100  open("r1", O_RDONLY) = 3</w/r1>"#,
        r#"100  creat("c1", 0644) = 3</w/c1>"#,
        r#"100  unlink("u1") = 0"#,
        r#"100  rmdir("d1") = 0"#,
        r#"100  truncate("t1", 0) = 0"#,
        r#"100  chmod("m1", 0755) = 0"#,
        r#"100  mkdirat(7</w/sub>, "d2", 0777) = 0"#,
        r#"100  unlinkat(AT_FDCWD</w>, "u2", 0) = 0"#,
        r#"100  fchmodat(7</w/sub>, "m2", 0644) = 0"#,
        r#"100  rename("a", "r1") = 0"#,
        r#"100  link("a", "l1") = 0"#,
        r#"100  symlink("/etc/passwd", "s1") = 0"#,
        r#"100  renameat(AT_FDCWD</w>, "a", 7</w/sub>, "r2") = 0"#,
        r#"100  linkat(AT_FDCWD</w>, "a", 7</w/sub>, "l2", 0) = 0"#,
        r#"100  symlinkat("/etc/passwd", 7</w/sub>, "s2") = 0"#,
        r#"100  chdir("sub") = 0"#,
        r#"100  unlink("u3") = 0"#,
        r#"100  fchdir(8</other>) = 0"#,
        r#"100  unlink("u4") = 0"#,
        r#"100  sendto(9<socket:[4]>, "x", 1, 0, {sa_family=AF_INET, sin_port=htons(53), sin_addr=inet_addr("192.0.2.53")}, 16) = 1"#,
        // the metadata of files: by path, at a directory, and through a descriptor (works on one opened read-only)
        r#"100  chown("/w/sub/c2", 1000, 1000) = 0"#,
        r#"100  lchown("k", 0, 0) = -1 EROFS (Read-only file system)"#,
        r#"100  fchownat(7</w/sub>, "c3", 0, 0, 0) = 0"#,
        r#"100  fchmodat2(7</w/sub>, "m3", 0600, AT_SYMLINK_NOFOLLOW) = 0"#,
        r#"100  fchmod(3</w/ro.txt>, 0777) = 0"#,
        r#"100  fchown(3</w/ro.txt>, 0, 0) = 0"#,
        r#"100  utimes("t2", NULL) = 0"#,
        r#"100  utimensat(7</w/sub>, "t3", NULL, 0) = 0"#,
        r#"100  utimensat(3</w/ro.txt>, NULL, NULL, 0) = 0"#,
        r#"100  mknod("p1", S_IFIFO|0644) = 0"#,
        r#"100  mknodat(AT_FDCWD</w/other>, "p2", S_IFIFO|0644) = 0"#,
        r#"100  setxattr("x1", "user.a", "b", 1, 0) = 0"#,
        r#"100  fsetxattr(3</w/ro.txt>, "user.a", "b", 1, 0) = 0"#,
        r#"100  removexattr("x1", "user.a") = 0"#,
        // io_uring, made to fail by strace: not an operation
        r#"100  io_uring_setup(256, {flags=0}) = -1 ENOSYS (Function not implemented) (INJECTED)"#,
        // UDP: the address of each message; none on a connected socket (its connect is the operation); never what the data says
        r#"100  sendmsg(20<socket:[5]>, {msg_name={sa_family=AF_INET, sin_port=htons(9), sin_addr=inet_addr("192.0.2.9")}, msg_namelen=16, msg_iov=[{iov_base="x", iov_len=1}], msg_iovlen=1, msg_controllen=0, msg_flags=0}, 0) = -1 ENETUNREACH (Network is unreachable)"#,
        r#"100  sendmsg(21<socket:[6]>, {msg_name=NULL, msg_namelen=0, msg_iov=[{iov_base="sa_family=AF_INET, sin_port=htons(1), sin_addr=inet_addr("6.6.6.6")", iov_len=60}], msg_iovlen=1, msg_controllen=0, msg_flags=0}, 0) = 60"#,
        r#"100  sendmmsg(22<socket:[7]>, [{msg_hdr={msg_name={sa_family=AF_INET6, sin6_port=htons(53), sin6_flowinfo=htonl(0), inet_pton(AF_INET6, "2001:db8::1", &sin6_addr), sin6_scope_id=0}, msg_namelen=28, msg_iov=[{iov_base="a", iov_len=1}], msg_iovlen=1, msg_controllen=0, msg_flags=0}, msg_len=1}, {msg_hdr={msg_name={sa_family=AF_INET6, sin6_port=htons(53), sin6_flowinfo=htonl(0), inet_pton(AF_INET6, "2001:db8::1", &sin6_addr), sin6_scope_id=0}, msg_namelen=28, msg_iov=[{iov_base="b", iov_len=1}], msg_iovlen=1, msg_controllen=0, msg_flags=0}, msg_len=1}, {msg_hdr={msg_name={sa_family=AF_INET, sin_port=htons(123), sin_addr=inet_addr("192.0.2.123")}, msg_namelen=16, msg_iov=[{iov_base="c", iov_len=1}], msg_iovlen=1, msg_controllen=0, msg_flags=0}, msg_len=1}], 3, 0) = 3"#,
        r#"100  sendmmsg(23<socket:[8]>, [{msg_hdr={msg_name=NULL, msg_namelen=0, msg_iov=[{iov_base="d", iov_len=1}], msg_iovlen=1, msg_controllen=0, msg_flags=0}, msg_len=1}], 1, 0) = 1"#,
    ]
    .join("\n");
    let r = parse_strace(&log, "/w");
    let ev: Vec<(&str, &str)> = r.events.iter().map(|e| (e.kind, e.target.as_str())).collect();
    assert_eq!(
        ev,
        [
            ("fs.write", "/w/o1"),
            ("fs.write", "/w/c1"),
            ("fs.write", "/w/u1"),
            ("fs.write", "/w/d1"),
            ("fs.write", "/w/t1"),
            ("fs.write", "/w/m1"),
            ("fs.write", "/w/sub/d2"),
            ("fs.write", "/w/u2"),
            ("fs.write", "/w/sub/m2"),
            ("fs.write", "/w/r1"),
            ("fs.write", "/w/l1"),
            ("fs.write", "/w/s1"),
            ("fs.write", "/w/sub/r2"),
            ("fs.write", "/w/sub/l2"),
            ("fs.write", "/w/sub/s2"),
            ("fs.write", "/w/sub/u3"),
            ("fs.write", "/other/u4"),
            ("net", "192.0.2.53:53"),
            ("fs.write", "/w/sub/c2"),
            ("fs.write", "/other/k"),
            ("fs.write", "/w/sub/c3"),
            ("fs.write", "/w/sub/m3"),
            ("fs.write", "/w/ro.txt"),
            ("fs.write", "/w/ro.txt"),
            ("fs.write", "/other/t2"),
            ("fs.write", "/w/sub/t3"),
            ("fs.write", "/w/ro.txt"),
            ("fs.write", "/other/p1"),
            ("fs.write", "/w/other/p2"),
            ("fs.write", "/other/x1"),
            ("fs.write", "/w/ro.txt"),
            ("fs.write", "/other/x1"),
            ("net", "192.0.2.9:9"),
            ("net", "[2001:db8::1]:53"),
            ("net", "192.0.2.123:123"),
        ]
    );
}

/// The sinks of a Rust file: HTTP crates, raw system calls, native libraries and extern blocks, found through renamed,
/// grouped and glob imports; nothing in test code (any(test, ..) is test code only when every other choice is false)
#[test]
fn rust_sinks_through_every_kind_of_import() {
    let src = r#"use std::fs::{self, write as put};
use std::process::Command as Cmd;
use ureq::get;
use libc::*;
fn a() {
    put("a", "x").unwrap();
    fs::remove_file("b").unwrap();
    Cmd::new("git").status().unwrap();
    get("https://example.com").call().unwrap();
    reqwest::Client::new();
    unsafe { syscall(1) };
    unsafe { libloading::Library::new("x.so") }.unwrap();
    ureq::json!({});
}
extern "C" {
    fn f();
}
struct S;
impl S {
    #[test]
    fn t() { put("t", "x").unwrap(); }
    fn u() { put("u", "x").unwrap(); }
}
#[cfg(any(not(test), unix))]
fn v() { put("v", "x").unwrap(); }
"#;
    let l = pawtrail::lint_rs::lint_file("/r/src/a.rs", src);
    let sinks: Vec<(usize, &str)> = l.sinks.iter().map(|s| (s.line, s.kind)).collect();
    assert_eq!(
        sinks,
        [
            (6, "fs.write"),
            (7, "fs.write"),
            (8, "exec"),
            (9, "net"),
            (10, "net"),
            (11, "dynamic"),
            (12, "addon"),
            (15, "dynamic"),
            (22, "fs.write"),
            (25, "fs.write")
        ],
        "{:?}",
        l.sinks
    );
}

/// Every way the lint recognizes a sink, and the look-alikes it must not count: one row per form, the sinks it must find
#[test]
fn lint_every_form_of_sink() {
    let cases: &[(&str, &[(&str, &str)])] = &[
        // bindings of node:fs
        ("import fs from 'node:fs';\nfs.writeFileSync('a', 'b');", &[("fs.write", "fs.writeFileSync")]),
        ("import * as fs from 'fs';\nfs.rmSync('a');", &[("fs.write", "fs.rmSync")]),
        ("import { writeFile } from 'node:fs/promises';\nwriteFile('a', 'b');", &[("fs.write", "fs/promises.writeFile")]),
        ("import { promises } from 'fs';\npromises.writeFile('a', 'b');", &[("fs.write", "fs/promises.writeFile")]),
        ("import { promises as p } from 'fs';\np.unlink('a');", &[("fs.write", "fs/promises.unlink")]),
        ("import fs from 'fs';\nfs.promises.mkdir('d');", &[("fs.write", "fs/promises.mkdir")]),
        ("const fs = require('fs');\nfs.appendFileSync('a', 'b');", &[("fs.write", "fs.appendFileSync")]),
        ("const { writeFileSync: w } = require('fs');\nw('a', 'b');", &[("fs.write", "fs.writeFileSync")]),
        ("const { promises } = require('node:fs');\npromises.rm('a');", &[("fs.write", "fs/promises.rm")]),
        ("import fs from 'fs';\nconst s = fs.createWriteStream('a');", &[("fs.write", "fs.createWriteStream")]),
        ("import fs from 'fs';\nfs.futimesSync(3, 0, 0);", &[("fs.write", "fs.futimesSync")]),
        ("const fs = require(`fs`);\nfs.rmSync('a');", &[("fs.write", "fs.rmSync")]),
        ("const { writeFileSync: w = null } = require('fs');\nw('a', 'b');", &[("fs.write", "fs.writeFileSync")]),
        ("const { writeFileSync = null } = require('fs');\nwriteFileSync('a', 'b');", &[("fs.write", "fs.writeFileSync")]),
        // a sink passed around is one, in a shorthand property too
        ("import { writeFile } from 'fs';\nconst o = { w: writeFile };", &[("fs.write", "fs.writeFile")]),
        ("import { writeFile } from 'fs';\nconst o = { writeFile };", &[("fs.write", "fs.writeFile")]),
        // what is not a require of a module, or not fs.promises
        ("const fs = load('fs');\nfs.rmSync('a');", &[]),
        ("const fs = require('fs', 1);\nfs.rmSync('a');", &[("dynamic", "require(computed)")]),
        ("const m = require(`${name}`);", &[("dynamic", "require(computed)")]),
        ("const o = {};\no.promises.writeFile('a', 'b');", &[]),
        ("import fs from 'fs';\nfs.other.writeFile('a', 'b');", &[]),
        // open: only with flags that write
        ("import fs from 'fs';\nfs.openSync('a', 'w');", &[("fs.write", "fs.openSync")]),
        ("import fs from 'fs';\nfs.openSync('a', flags);", &[("fs.write", "fs.openSync")]),
        ("import fs from 'fs';\nfs.openSync('a', 'r');", &[]),
        ("import fs from 'fs';\nfs.openSync('a');", &[]),
        // reads are not sinks
        ("import fs from 'fs';\nfs.readFileSync('a');\nfs.statSync('a');", &[]),
        // processes, connections, workers, the loopholes
        ("import cp from 'child_process';\ncp.spawn('git');", &[("exec", "child_process.spawn")]),
        ("import { execFile } from 'node:child_process';\nexecFile('git');", &[("exec", "child_process.execFile")]),
        ("import net from 'net';\nnet.connect(80);\nconst s = new net.Socket();", &[("net", "net.connect"), ("net", "net.Socket")]),
        ("import http from 'http';\nhttp.get('http://x');", &[("net", "http.get")]),
        ("import tls from 'tls';\ntls.connect(443);\nnew tls.TLSSocket(s);", &[("net", "tls.connect"), ("net", "tls.TLSSocket")]),
        ("import http2 from 'node:http2';\nhttp2.connect('https://x');", &[("net", "http2.connect")]),
        ("import dgram from 'dgram';\ndgram.createSocket('udp4');", &[("net", "dgram.createSocket")]),
        ("import { Worker } from 'worker_threads';\nnew Worker('./w.js');", &[("worker", "worker_threads.Worker")]),
        ("import vm from 'vm';\nvm.runInNewContext('1');", &[("dynamic", "vm.runInNewContext")]),
        ("import { createRequire } from 'module';\ncreateRequire(import.meta.url);", &[("dynamic", "module.createRequire")]),
        ("process.binding('fs');", &[("dynamic", "process.binding")]),
        ("process._linkedBinding('x');", &[("dynamic", "process._linkedBinding")]),
        ("process.dlopen(m, 'x.node');", &[("addon", "process.dlopen")]),
        ("fetch('http://x');", &[("net", "fetch")]),
        ("globalThis.fetch('http://x');", &[("net", "fetch")]),
        ("new WebSocket('ws://x');", &[("net", "WebSocket")]),
        ("eval('1');", &[("dynamic", "eval")]),
        ("new Function('return 1');", &[("dynamic", "Function")]),
        ("const m = require(name);", &[("dynamic", "require(computed)")]),
        ("const m = require('fs');", &[]),
        ("const m = await import(name);", &[("dynamic", "import(computed)")]),
        ("const m = await import('./x.mjs');", &[]),
        // names that are not the module or the global: parameters, local declarations
        ("function f(fs) {\n  fs.writeFileSync('a', 'b');\n}", &[]),
        ("const fetch = myFetch;\nfetch('http://x');", &[]),
        ("function eval2() {}\nfunction fetch() {}\nfetch('x');", &[]),
        ("function f(fetch) {\n  fetch('http://x');\n}", &[]),
        // a function expression's name is its own, not a declaration around it
        ("const f = function fetch() {};\nfetch('http://x');", &[("net", "fetch")]),
        // a global passed as an argument is not called; another object's fetch is not the global
        ("run(fetch);\nnew Thing(WebSocket);", &[]),
        ("api.fetch('x');\nglobalThis.setTimeout(f);", &[]),
        // comments, strings and types
        ("// fs.writeFileSync('a', 'b')\nconst s = 'fs.writeFileSync(\"a\")';", &[]),
        ("import type { WriteStream } from 'fs';\nlet w: WriteStream;", &[]),
    ];
    let mut wrong = vec![];
    for (src, want) in cases {
        let (sinks, _, _) = lint_file("/r/src/a.mts", src);
        let got: Vec<(&str, &str)> = sinks.iter().map(|s| (s.kind, s.api.as_str())).collect();
        if got != *want {
            wrong.push(format!("{src:?}\n  want {want:?}\n  got  {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Which files the lint reads in a source directory: JavaScript, TypeScript and Rust sources, not declaration files, not
/// node_modules nor hidden directories
#[test]
fn lint_reads_the_sources_and_only_them() {
    let dir = TempDir::new("pawtrail-lintdir-");
    for f in [
        "src/a.mts",
        "src/b.ts",
        "src/c.cjs",
        "src/d.jsx",
        "src/e.rs",
        "src/types.d.ts",
        "src/types.d.mts",
        "src/readme.md",
        "src/node_modules/x/i.js",
        "src/.cache/j.js",
    ] {
        let p = dir.path(f);
        std::fs::create_dir_all(std::path::Path::new(&p).parent().unwrap()).unwrap();
        std::fs::write(&p, "").unwrap();
    }
    let r = pawtrail::lint::lint(&dir.0, &["src".to_string()]).unwrap();
    let mut files: Vec<String> = r.files.iter().map(|f| f.trim_start_matches(&format!("{}/", dir.0)).to_string()).collect();
    files.sort();
    assert_eq!(files, ["src/a.mts", "src/b.ts", "src/c.cjs", "src/d.jsx", "src/e.rs"]);
}

/// The time report.html says it was made, as JavaScript's Date#toISOString writes it: leap years (2000 and 2024, not
/// 2100), the ends of days, months and years, milliseconds
#[test]
fn iso_time_is_date_to_iso_string() {
    let at = |ms: u64| report::iso_time(std::time::UNIX_EPOCH + std::time::Duration::from_millis(ms));
    for (ms, want) in [
        (0, "1970-01-01T00:00:00.000Z"),
        (68169599999, "1972-02-28T23:59:59.999Z"),
        (946684799999, "1999-12-31T23:59:59.999Z"),
        (951782400000, "2000-02-29T00:00:00.000Z"),
        (1709251199999, "2024-02-29T23:59:59.999Z"),
        (1795872377123, "2026-11-28T13:26:17.123Z"),
        (4107542400000, "2100-03-01T00:00:00.000Z"),
        (253402300799000, "9999-12-31T23:59:59.000Z"),
    ] {
        assert_eq!(at(ms), want, "{ms}");
    }
}

/// The small decisions of the reports: an empty origin is no "started by", a failure's detail in parentheses (with a
/// space in report.md, not in the comment in Japanese), an empty code is no code, the test code's rows apart, a
/// report with nothing reported has no section for it, and stacks strace could not follow only when there are some
#[test]
fn reports_small_decisions() {
    let f = |origin: Option<&str>, detail: Option<&str>| Finding {
        rule: "sandbox-denied",
        fail: true,
        kind: Some("net".into()),
        origin: origin.map(String::from),
        detail: detail.map(String::from),
        targets: strings(&["1.2.3.4:80"]),
        count: 1,
        ..Default::default()
    };
    let s = summary();
    let md = |findings: &[Finding], lang| report::markdown(findings, &s, &[], &[], None, None, None, "/r", lang);
    let en = md(&[f(Some(""), Some("ENETUNREACH")), f(Some("src/a.mts:3"), None)], Lang::En);
    assert!(en.contains("| An attempt the sandbox denied (ENETUNREACH) | net |  | 1.2.3.4:80 |  |"), "{en}");
    assert!(en.contains("| started by src/a.mts:3 |"), "{en}");
    assert!(!en.contains("## Reported"), "nothing reported, no section: {en}");
    assert!(!en.contains("could follow their stack"), "{en}");
    let mut cut = summary();
    cut.cut_stacks = 1;
    assert!(report::markdown(&[], &cut, &[], &[], None, None, None, "/r", Lang::En).contains("could follow their stack only part of the way"));
    let ja = report::comment_markdown("x", "/r", &s, &[f(None, Some("EROFS"))], &[], None, None, Lang::Ja);
    assert!(ja.contains("| サンドボックスが拒否した試み(EROFS) | net | `1.2.3.4:80` |  |"), "{ja}");
    let en = report::comment_markdown("x", "/r", &s, &[f(None, Some("EROFS"))], &[], None, None, Lang::En);
    assert!(en.contains("| An attempt the sandbox denied (EROFS) | net | `1.2.3.4:80` |  |"), "{en}");
    // the rows of the tool and of the test code
    let c = |basis: &str| Capture { source: "js", basis: basis.into(), kind: "fs.write".into(), ops: strings(&["writeFile"]), count: 1, ..Default::default() };
    let both = report::comment_markdown("x", "/r", &s, &[], &[c("annotation src/a.mts:1"), c("allow.tests"), c("allow.tests")], None, None, Lang::En);
    assert!(both.contains("| Observed external operations | 3 (the tool: 1 rows, the test code: 2 rows) |"), "{both}");
    assert!(!both.contains("Stacks"), "{both}");
}

/// Where code that never ran starts: past comments (line and block) and braces; a function's parameter list keeps its
/// parenthesis; a long line is cut at 100 characters; a range with only comments in it is not a branch; block comments
/// over several lines are not lines to run
#[test]
fn coverage_finds_the_first_code_past_comments() {
    let dir = TempDir::new("pawtrail-cov-");
    let src = dir.path("a.mts");
    let long = format!("    return '{}';", "x".repeat(120));
    let text = [
        "export function f(x: number) {",     // 1
        "  if (x > 0) {",                     // 2
        "    // the first line is a comment", // 3
        "    /* and a block */ return 1;",    // 4
        "  }",                                // 5
        "  /*",                               // 6
        "   a block comment",                 // 7
        "  */",                               // 8
        "  if (x < 0) {",                     // 9
        long.as_str(),                        // 10
        "  }",                                // 11
        "  return 0; // after",               // 12
        "}",                                  // 13
        "export const g = (y: number) => y;", // 14
        "",
    ]
    .join("\n");
    std::fs::write(&src, &text).unwrap();
    let at = |s: &str| text.find(s).unwrap();
    let range = |a: usize, b: usize, count: i64| json!({ "startOffset": a, "endOffset": b, "count": count });
    let f_end = at("}\nexport const g") + 1;
    let if1 = at("{\n    // the first");
    let if2 = at("{\n    return 'x");
    let comment_only = at(" // after");
    let functions = json!([
        { "ranges": [range(0, text.len(), 1)] },
        { "functionName": "f", "ranges": [
            range(0, f_end, 1),
            range(if1, at("  }\n  /*") + 3, 0),
            range(if2, at("  }\n  return 0") + 3, 0),
            range(comment_only, comment_only + " // after".len(), 0),
        ]},
        { "functionName": "g", "ranges": [range(at("(y: number) => y"), at("(y: number) => y") + "(y: number) => y".len(), 0)] },
    ]);
    std::fs::create_dir(dir.path("cov")).unwrap();
    std::fs::write(dir.path("cov/1.json"), json!({ "result": [{ "url": file_url(&src), "functions": functions }] }).to_string()).unwrap();
    let c = &collect_coverage(&dir.path("cov"), &[src])[0];
    let missed: Vec<(usize, usize, &str, String)> = c.missed.iter().map(|m| (m.line, m.col, m.kind, m.code.clone())).collect();
    let cut = format!("{}…", &long.trim()[..99]);
    assert_eq!(missed, [(4, 23, "branch", "return 1;".to_string()), (10, 5, "branch", cut), (14, 18, "function", "(y: number) => y;".to_string()),]);
    // a branch for each of the two ifs; the range with only a comment is none
    assert_eq!((c.branches.total, c.branches.covered), (2, 0));
    // lines that run: not the comments nor the braces
    assert_eq!(c.executable, [1, 2, 4, 9, 10, 12, 14]);
    // (line 14 ran: "export const g =" runs when the module loads, only the function did not)
    assert_eq!(c.uncovered, [4, 10]);
}

/// What strace's lines may hold that looks like their structure: a ")" and " = " in a quoted file name, a quote in it,
/// a "(" in the directory of a binary in a stack; a clone that failed starts no process; long arguments are cut at 300
/// characters, exactly
#[test]
fn strace_lines_with_structure_in_their_strings() {
    let long = "a".repeat(400);
    let exact = "b".repeat(300 - r#"AT_FDCWD</w>, "/w/", O_WRONLY|O_CREAT, 0666"#.len());
    let log = [
        r#"1  execve("/usr/bin/node", ["node"], 0x0 /* 3 vars */) = 0"#.to_string(),
        r#"1  openat(AT_FDCWD</w>, "/w/a) = 3", O_WRONLY|O_CREAT, 0666) = 4</w/a) = 3>"#.to_string(),
        r#"1  openat(AT_FDCWD</w>, "/w/q\"x", O_WRONLY|O_CREAT, 0666) = 4</w/q\"x>"#.to_string(),
        " > /opt/a(b)/tool(f+0x1) [0x10]".to_string(),
        r#"1  clone(child_stack=NULL, flags=SIGCHLD) = -1 EAGAIN (Resource temporarily unavailable)"#.to_string(),
        format!(r#"1  openat(AT_FDCWD</w>, "/w/{long}", O_WRONLY|O_CREAT, 0666) = 4"#),
        format!(r#"1  openat(AT_FDCWD</w>, "/w/{exact}", O_WRONLY|O_CREAT, 0666) = 4"#),
    ]
    .join("\n");
    let r = parse_strace(&log, "/w");
    let targets: Vec<&str> = r.events.iter().map(|e| e.target.as_str()).collect();
    assert_eq!(&targets[..2], ["/w/a) = 3", "/w/q\"x"]);
    assert_eq!(r.events[1].stack.iter().map(|s| (s.binary.as_str(), s.offset)).collect::<Vec<_>>(), [("/opt/a(b)/tool", 0x10)]);
    assert_eq!(r.procs.len(), 1, "the failed clone started nothing");
    assert_eq!(r.events[2].args.chars().count(), 301, "cut at 300, and the ellipsis");
    assert!(r.events[2].args.ends_with('…'));
    assert_eq!(r.events[3].args.chars().count(), 300, "300 is not cut: {}", r.events[3].args);
}

/// Runtime frames: node: modules and relative names (no path) are the runtime's, absolute paths are code
#[test]
fn stack_internal_frames() {
    use pawtrail::stack::is_internal;
    assert!(is_internal("node:fs") && is_internal("internal/fs/utils.js") && is_internal("evalmachine.<anonymous>"));
    assert!(!is_internal("/r/src/a.mts"));
}

/// file: URLs with an encoded slash are not a path (Node refuses them), in either case
#[test]
fn file_urls_with_an_encoded_slash() {
    use pawtrail::util::file_url_to_path;
    assert_eq!(file_url_to_path("file:///a%2fb"), None);
    assert_eq!(file_url_to_path("file:///a%2Fb"), None);
    assert_eq!(file_url_to_path("file:///a%41b").as_deref(), Some("/aAb"));
}

/// The page's title holds the tool's name (its directory's): escaped. The excluded lines' code is in the page's data
#[test]
fn html_title_escaped_and_the_excluded_code() {
    use pawtrail::coverage::Ignored;
    let dir = TempDir::new("pawtrail-html-");
    let root = dir.path("<b>&\"x");
    std::fs::create_dir_all(format!("{root}/src")).unwrap();
    let src = format!("{root}/src/a.mts");
    std::fs::write(&src, "const a = 1;\nif (x) {\n  other();\n}\n").unwrap();
    let coverage = vec![FileCoverage {
        file: src.clone(),
        lines: 4,
        covered: 2,
        uncovered: vec![],
        executable: vec![1, 2, 3],
        not_loaded: false,
        ignored: vec![Ignored { line: 2, lines: vec![2, 3], reason: "r".into(), risk: None }],
        problems: vec![],
        functions: Counts { total: 0, covered: 0 },
        branches: Counts { total: 0, covered: 0 },
        missed: vec![],
    }];
    let lint = LintResult { files: vec![src], ..Default::default() };
    let data = report::html_data(&root, &summary(), &[], &[], &[], None, Some(&coverage), &lint, "1970-01-01T00:00:00.000Z", Lang::En);
    assert_eq!(data["files"][0]["ignored"][0]["code"], "if (x) {\n  other();");
    let page = report::render_html(&data);
    assert!(page.contains("<title>pawtrail: &lt;b&gt;&amp;&quot;x</title>"), "{}", &page[..300]);
}

/// Paths as strace reports them: links resolved in the part that exists, the missing tail kept; an entry's own path
/// (real_dir) resolves its directory only, so a link is the link, not what it points to
#[test]
fn paths_resolved_like_the_kernel() {
    use pawtrail::verify::{canon, real_dir, real_path};
    let dir = TempDir::new("pawtrail-paths-");
    std::fs::create_dir_all(dir.path("real/sub")).unwrap();
    std::os::unix::fs::symlink(dir.path("real/sub"), dir.path("link")).unwrap();
    let d = &dir.0;
    // canon: the existing part resolved (here: all of it, then a missing tail)
    assert_eq!(canon(&format!("{d}/link")), format!("{d}/real/sub"));
    assert_eq!(canon(&format!("{d}/link/missing/x")), format!("{d}/real/sub/missing/x"));
    assert_eq!(canon("/"), "/");
    // real_path: the link, then `..` after it (the kernel's order), also below a missing part
    assert_eq!(real_path(&format!("{d}/link/../x")), format!("{d}/real/x"));
    assert_eq!(real_path(&format!("{d}/link/missing/../y")), format!("{d}/real/sub/y"));
    assert_eq!(real_path(&format!("{d}/link/missing/./y")), format!("{d}/real/sub/missing/y"));
    assert_eq!(real_path("/no-such-dir-pawtrail/x"), "/no-such-dir-pawtrail/x");
    // real_dir: the entry itself (a link stays the link); its directory resolved
    assert_eq!(real_dir(&format!("{d}/link")), format!("{d}/link"));
    assert_eq!(real_dir(&format!("{d}/link/new")), format!("{d}/real/sub/new"));
    assert_eq!(real_dir(&format!("{d}/link/..")), format!("{d}/real"));
    assert_eq!(real_dir(&format!("{d}/link/.")), format!("{d}/real/sub"));
}

/// The pattern variables: the built-in ones first, in their order; the user's after them, each expanded with the ones
/// before it; a user variable may not take a built-in's name. {node} is the node on PATH, links resolved
#[test]
fn variables_built_in_then_the_users() {
    let root = format!("{}/tests/fixtures/good", common::root());
    let mut config = pawtrail::config::load_config(&root).unwrap();
    config.vars = vec![("data".into(), "{root}/data".into()), ("sub".into(), "{data}/s".into())];
    let v = pawtrail::verify::default_vars(&config, "/tmp", "/tmp/c").unwrap();
    let names: Vec<&str> = v.list.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(names, ["tmp", "coverage", "cwd", "root", "home", "node", "hosttmp", "data", "sub"]);
    assert_eq!(v.list[0].1, pawtrail::verify::canon("/tmp"));
    assert_eq!(v.map["sub"], format!("{}/data/s", config.root));
    assert_eq!(v.list.last().unwrap().1, format!("{}/data/s", config.root));
    config.vars = vec![("home".into(), "/x".into())];
    let e = pawtrail::verify::default_vars(&config, "/tmp", "/tmp/c").err().unwrap().to_string();
    assert!(e.contains("vars.home is a built-in variable"), "{e}");
    if let Ok(o) = std::process::Command::new("sh").args(["-c", "command -v node"]).output() {
        let found = String::from_utf8_lossy(&o.stdout).trim().to_string();
        if !found.is_empty() {
            assert_eq!(pawtrail::verify::node_path(), std::fs::canonicalize(&found).unwrap().to_string_lossy());
        }
    }
}

/// The classification of code that never ran, by the rules in classify.rs, on the shapes the TypeScript corpus lacks: empty
/// functions of every form (exported, default, getters, methods), an arrow's expression body without its parameters,
/// `delete`, calls inside a throw and after it, a `new` of an Error; and a range past the end of the text (coverage of an
/// older version of the file) is clamped, not a crash
#[test]
fn classification_of_shapes_the_corpus_lacks() {
    use pawtrail::coverage::Ignored;
    fn run(src: &str, missed: &[(&'static str, &str)], ignored: &[Vec<usize>], past_end: usize) -> (Vec<String>, Vec<String>) {
        let file = "/r/src/a.mts".to_string();
        let (sinks, _, _) = lint_file(&file, src);
        let mut c = FileCoverage {
            file: file.clone(),
            lines: 0,
            covered: 0,
            uncovered: vec![],
            executable: vec![],
            not_loaded: false,
            ignored: ignored.iter().map(|l| Ignored { line: 0, lines: l.clone(), reason: String::new(), risk: None }).collect(),
            problems: vec![],
            functions: Counts { total: 0, covered: 0 },
            branches: Counts { total: 0, covered: 0 },
            missed: missed
                .iter()
                .map(|(kind, snip)| {
                    let s = src.find(snip).unwrap();
                    Missed { line: 0, col: 0, kind, name: None, code: String::new(), start: s, end: s + snip.len() + past_end, risk: None }
                })
                .collect(),
        };
        let texts: HashMap<String, String> = [(file, src.to_string())].into();
        classify(std::slice::from_mut(&mut c), &LintResult { sinks, ..Default::default() }, &texts);
        let r = |k: &Option<pawtrail::coverage::Risk>| k.as_ref().map(|k| format!("{} {}", k.level, k.rule)).unwrap();
        (c.missed.iter().map(|m| r(&m.risk)).collect(), c.ignored.iter().map(|g| r(&g.risk)).collect())
    }
    let src = "export function e() {}
export default function d() {}
const o = { get x() {}, m() {}, a: 1 };
const f = (a = g()) => 1;
function t(x) {
  if (x) { delete o.a; }
  if (x) { throw new Error(g()); }
  if (x) { if (x) throw new Error('a'); h(); }
  if (x) { throw new TypeError(String(x)); }
  if (x) { throw new Problem('x'); }
}
";
    let (missed, ignored) = run(
        src,
        &[
            ("function", "export function e() {}"),
            ("function", "export default function d() {}"),
            ("function", "get x() {}"),
            ("function", "m() {}"),
            ("function", "(a = g()) => 1"),
            ("branch", "{ delete o.a; }"),
            ("branch", "{ throw new Error(g()); }"),
            ("branch", "{ if (x) throw new Error('a'); h(); }"),
            ("branch", "{ throw new TypeError(String(x)); }"),
            ("branch", "{ throw new Problem('x'); }"),
        ],
        &[vec![6], vec![7], vec![8]],
        0,
    );
    assert_eq!(missed, ["low empty", "low empty", "low empty", "low empty", "low value", "review state", "low throw", "review call", "low throw", "low throw"]);
    assert_eq!(ignored, ["review state", "low throw", "review call"]);
    assert_eq!(
        // (an exclusion past the last line too: `ignore next 3` at the end of a file)
        run("function z() { k(); }\n", &[("function", "function z() { k(); }")], &[vec![1, 2, 3], vec![5]], 50),
        (vec!["review call".into()], vec!["review call".into(), "low empty".into()])
    );
}

/// JSX is read in .js, .mjs and .cjs files, as TypeScript reads them
#[test]
fn jsx_in_javascript_files() {
    for ext in ["js", "mjs", "cjs"] {
        let (sinks, _, issues) = lint_file(&format!("/r/src/a.{ext}"), "import fs from 'fs';\nconst x = <div>{fs.rmSync('a')}</div>;\n");
        assert_eq!(sinks.iter().map(|s| s.api.as_str()).collect::<Vec<_>>(), ["fs.rmSync"], "{ext}: {issues:?}");
    }
}

/// The comment lists 40 failures, and says how many more there are past them; a comment longer than GitHub takes
/// (60,000 characters, with room for what CI adds) is cut, saying so, and one exactly that long is not
#[test]
fn comments_are_cut_at_their_limits() {
    let fail = |target: String| Finding { rule: "unannotated", fail: true, kind: Some("net".into()), targets: vec![target], count: 1, ..Default::default() };
    let many = |n: usize| -> Vec<Finding> { (0..n).map(|i| fail(format!("10.0.0.{i}:80"))).collect() };
    let comment = |f: &[Finding]| report::comment_markdown("x", "/r", &summary(), f, &[], None, None, Lang::En);
    assert!(!comment(&many(40)).contains("more (see report.html)"));
    assert!(comment(&many(41)).contains("1 more (see report.html)"));
    // one failure whose target makes the comment exactly 60,000 characters long
    let len = |n: usize| comment(&[fail("x".repeat(n))]).encode_utf16().count();
    let n = 60_000 - (len(1) - 1);
    assert_eq!(len(n), 60_000, "the target appears once");
    assert!(!comment(&[fail("x".repeat(n))]).contains("cut: too long"));
    assert!(comment(&[fail("x".repeat(n + 1))]).contains("cut: too long"));
}

/// A Rust annotation on its own line covers the largest item that starts on the next line, also a second item there
#[test]
fn rust_annotations_cover_the_largest_item_on_the_line() {
    let src = "// pawtrail: fs.write {tmp}/** -- r\nfn a() {} fn b() {\n    std::fs::write(\"x\", \"y\").unwrap();\n}\n";
    let l = pawtrail::lint_rs::lint_file("/r/src/a.rs", src);
    assert_eq!(l.annotations.iter().map(|a| (a.start, a.end)).collect::<Vec<_>>(), [(2, 4)]);
    assert!(l.issues.is_empty(), "{:?}", l.issues.iter().map(|i| &i.message).collect::<Vec<_>>());
}

/// The manifest shows the test command with its secrets masked, as the reports do, and compares it by the hash of the
/// command as configured: a changed secret is a changed command, though both read `<secret>`
#[test]
fn the_manifest_masks_the_command_and_compares_its_hash() {
    use pawtrail::manifest::{compare, inputs, Manifest, Mode};
    let lint = LintResult { files: vec![], sinks: vec![], annotations: vec![], issues: vec![], test_code: vec![] };
    let argv = |pw: &str| ["node", "--test", "--password", pw].map(String::from).to_vec();
    let a = inputs("/nonexistent", &argv("hunter2a"), &lint, &[]);
    assert_eq!(a.command, ["node", "--test", "--password", "<secret>"]);
    assert!(!serde_json::to_string(&a).unwrap().contains("hunter2"), "{a:?}");
    let b = inputs("/nonexistent", &argv("hunter2b"), &lint, &[]);
    assert_eq!(a.command, b.command);
    assert_ne!(a.command_sha256, b.command_sha256);
    let m = |i| Manifest { inputs: i, ..Manifest::default() };
    assert!(compare(&m(a.clone()), &m(a.clone()), Mode::Inputs, Lang::En).1);
    let (lines, same) = compare(&m(a.clone()), &m(b), Mode::Inputs, Lang::En);
    assert!(!same && lines.iter().any(|l| l.contains("command")), "{lines:?}");
    // a manifest made elsewhere with the secret in it: the comparison does not print it
    let raw = pawtrail::manifest::Inputs { command: argv("hunter2c"), command_sha256: String::new(), ..a.clone() };
    let (lines, same) = compare(&m(raw), &m(a), Mode::Inputs, Lang::En);
    assert!(!same && !lines.join("\n").contains("hunter2") && lines.iter().any(|l| l.contains("<secret>")), "{lines:?}");
}

/// A manifest of format 1 (the command unmasked, with no hash of it) is refused with what to do, not compared
#[test]
fn a_manifest_of_an_earlier_format_is_refused() {
    use pawtrail::manifest::{read, Manifest, FORMAT};
    let dir = common::TempDir::new("pawtrail-manifest-");
    let path = dir.path("manifest.json");
    let mut v = serde_json::to_value(Manifest { format: FORMAT, ..Manifest::default() }).unwrap();
    std::fs::write(&path, v.to_string()).unwrap();
    assert!(read(&path).is_ok());
    v["format"] = 1.into();
    v["inputs"].as_object_mut().unwrap().remove("command_sha256");
    std::fs::write(&path, v.to_string()).unwrap();
    let e = read(&path).unwrap_err().to_string();
    assert!(e.contains("manifest format 1") && e.contains(&format!("reads format {FORMAT}")) && e.contains("again"), "{e}");
}
