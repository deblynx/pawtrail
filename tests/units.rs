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
    assert_eq!(l.issues.len(), 2, "both need an annotation");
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
    assert_eq!(issues.len(), sinks.len(), "none is annotated");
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
    assert_eq!(annotations.iter().map(|a| (a.line, a.start, a.end)).collect::<Vec<_>>(), [(2, 3, 6), (7, 7, 7), (8, 9, 9)]);
    assert_eq!(
        issues.iter().map(|i| format!("{}: {}", i.line, i.message)).collect::<Vec<_>>(),
        [
            r#"10: pawtrail: the reason is missing (write it after " -- ")"#,
            "9: fs.mkdirSync (fs.write) has no pawtrail annotation",
            "11: fs.unlinkSync (fs.write) has no pawtrail annotation",
            "8: pawtrail: net annotation does not cover any net operation (lines 9-9)",
        ]
    );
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
    assert_eq!(line_ranges(&[1, 3, 5], 2, Lang::Ja), "1, 3, …(ほか 1 箇所)");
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
        annotations: 2,
        covered: 1,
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
    let data = report::html_data(&dir.0, &summary(), &[], &captures, Some(&coverage), &lint, "1970-01-01T00:00:00.000Z", Lang::En);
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
    let ja = report::html_data(&dir.0, &summary(), &[], &captures, Some(&coverage), &lint, "1970-01-01T00:00:00.000Z", Lang::Ja);
    assert_eq!(ja["lang"], "ja");
    assert_eq!(ja["text"]["rule"]["unannotated"], "注釈の無い場所から発生");
    assert_eq!(ja["text"]["risk"]["review"], "要確認");
    assert!(report::render_html(&ja).contains(r#"<html lang="ja">"#));
    assert!(back["files"][0]["source"].as_str().unwrap().contains("</script><script>alert"));
    assert_eq!(back["captures"][0]["targets"][0], "</script>");
}

#[test]
fn comment_a_short_summary_with_a_marker_failures_first() {
    let findings = vec![Finding {
        rule: "unannotated",
        fail: true,
        kind: Some("net".into()),
        targets: strings(&["1.2.3.4:80"]),
        site: Some("src/a.mts:3".into()),
        tests: strings(&["t1"]),
        count: 2,
        ..Default::default()
    }];
    let captures = vec![
        Capture {
            source: "js",
            rule: Some("unannotated"),
            kind: "net".into(),
            ops: strings(&["fetch"]),
            site: Some("src/a.mts:3".into()),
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
    let md = report::comment_markdown("x", "/r", &summary(), &findings, &captures, None, Lang::En);
    assert!(md.starts_with(&format!("{}\n", report::COMMENT_MARKER)));
    assert!(md.contains("❌ Failures: 1"), "{md}");
    assert!(md.contains("| Lines | 90.0% (9 / 10) |"), "{md}");
    assert!(md.contains("| From a place with no annotation | net | `1.2.3.4:80` | `src/a.mts:3` |  | t1 | 2 |"), "{md}");
    assert!(md.contains("External operations of the tool (1 rows"), "{md}");
    assert!(md.encode_utf16().count() < 60_100);
    // The same in Japanese
    let md = report::comment_markdown("x", "/r", &summary(), &findings, &captures, None, Lang::Ja);
    assert!(md.contains("❌ 失敗 1 件"));
    assert!(md.contains("| 行 | 90.0%(9 / 10) |"));
    assert!(md.contains("| 注釈の無い場所から発生 | net | `1.2.3.4:80` | `src/a.mts:3` |  | t1 | 2 |"));
    assert!(md.contains("ツール本体の外部操作(1 行"));
}
