//! The check (hook and strace records against the annotations and the policy), and whole runs in the real sandbox

mod common;

use common::TempDir;
use pawtrail::config::{Allow, Config, CoverageMin, Policy};
use pawtrail::lint::{Annotation, LintResult, Sink};
use pawtrail::strace::parse_strace;
use pawtrail::verify::{verify, Finding, HookRecord, VarList, Verified, VerifyInput};
use serde_json::{json, Value};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const ROOT: &str = "/r";

fn allow(kind: &str, patterns: &[&str]) -> Allow {
    Allow::from([(kind.to_string(), patterns.iter().map(|s| s.to_string()).collect())])
}

fn config() -> Config {
    Config {
        root: ROOT.into(),
        sources: vec!["src".into()],
        tests: vec!["test".into()],
        command: vec!["true".into()],
        env: vec![],
        writable: vec![],
        vars: vec![],
        allow: Policy {
            tests: allow("fs.write", &["{tmp}/**"]),
            runtime: allow("exec", &["{node}"]),
            unhooked: allow("exec", &["{node}"]),
            dependencies: [("undici".to_string(), allow("net", &["*"]))].into(),
        },
        ignore: allow("fs.write", &["/dev/**"]),
        coverage: CoverageMin::default(),
    }
}

fn vars() -> VarList {
    let list: Vec<(String, String)> = [("tmp", "/tmp-x"), ("cwd", ROOT), ("root", ROOT), ("home", "/home/u"), ("node", "/usr/bin/node"), ("hosttmp", "/tmp")]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    VarList { map: list.iter().cloned().collect(), list }
}

fn lint() -> LintResult {
    let file = "/r/src/a.mts".to_string();
    let ann = |line: usize, kind: &str, pattern: &str| Annotation {
        file: file.clone(),
        line,
        kind: kind.into(),
        patterns: vec![pattern.into()],
        reason: "r".into(),
        start: line + 1,
        end: line + 1,
    };
    LintResult {
        files: vec![file.clone()],
        sinks: vec![Sink { file: file.clone(), line: 10, kind: "fs.write", api: "fs.writeFileSync".into() }],
        annotations: vec![ann(9, "fs.write", "{tmp}/out/**"), ann(19, "net", "*"), ann(29, "exec", "git")],
        issues: vec![],
        test_code: vec![],
    }
}

fn stack(frames: &[&str]) -> String {
    frames.iter().map(|f| format!("    at {f}")).collect::<Vec<_>>().join("\n")
}

static SEQ: AtomicU64 = AtomicU64::new(0);

/// A hook record: pid 1, kind fs.write unless given
fn rec(mut r: Value) -> HookRecord {
    let o = r.as_object_mut().unwrap();
    o.insert("seq".into(), json!(SEQ.fetch_add(1, Ordering::SeqCst)));
    o.entry("pid").or_insert(json!(1));
    o.entry("kind").or_insert(json!("fs.write"));
    serde_json::from_value(r).unwrap()
}

fn check(config: &Config, hook: Vec<HookRecord>, strace_log: Option<&str>) -> Verified {
    let lint = lint();
    let vars = vars();
    let mut all = vec![rec(json!({ "kind": "start" }))];
    all.extend(hook);
    verify(&VerifyInput {
        config,
        lint: &lint,
        hook: all,
        strace: strace_log.map(|l| parse_strace(l, ROOT)),
        vars: &vars,
        own_paths: vec![],
        exit_code: None,
        coverage: None,
        missing: vec![],
        symbolize: None,
    })
    .unwrap()
}

fn rules(hook: Vec<HookRecord>, strace_log: Option<&str>) -> Vec<String> {
    let line = |f: &Finding| {
        let mut s = f.rule.to_string();
        if let Some(site) = &f.site {
            s += &format!(" {site}");
        }
        if let Some(o) = &f.origin {
            s += &format!(" <- {o}");
        }
        s
    };
    check(&config(), hook, strace_log).findings.iter().map(line).collect()
}

#[test]
fn annotated_inside_the_pattern_only_the_uncovered_annotations_are_reported() {
    let r = rules(vec![rec(json!({ "op": "writeFile", "target": "/tmp-x/out/a", "stack": stack(&["w (/r/src/a.mts:10:3)"]) }))], None);
    assert_eq!(r, ["uncovered src/a.mts:19", "uncovered src/a.mts:29"]);
}

#[test]
fn each_rule() {
    let r = rules(
        vec![
            rec(json!({ "op": "writeFile", "target": "/tmp-x/elsewhere", "stack": stack(&["w (/r/src/a.mts:10:3)"]) })), // outside-pattern
            rec(json!({ "op": "writeFile", "target": "/tmp-x/out/a", "stack": stack(&["w (/r/src/b.mts:5:1)"]) })),      // unannotated
            rec(json!({ "op": "writeFile", "target": "/home/u/x", "stack": stack(&["t (/r/test/a.test.mts:3:1)"]) })),   // test-not-allowed
            // an allowed dependency, called from an annotated line
            rec(
                json!({ "kind": "net", "op": "connect", "target": "1.2.3.4:443", "stack": stack(&["c (/r/node_modules/undici/x.js:1:1)", "f (/r/src/a.mts:20:5)"]) }),
            ),
            // dependency-not-allowed
            rec(
                json!({ "kind": "net", "op": "connect", "target": "1.2.3.4:443", "stack": stack(&["c (/r/node_modules/evil/x.js:1:1)", "f (/r/src/c.mts:1:1)"]) }),
            ),
            // the single removals inside an rm -r: ignored
            rec(json!({ "op": "unlink", "target": "/tmp-x/out/a/child", "stack": stack(&["rimraf (node:internal/fs/rimraf:79:5)"]) })),
            rec(json!({ "op": "unlink", "target": "/elsewhere", "stack": stack(&["x (node:internal/x:1:1)"]) })), // runtime-not-allowed
        ],
        None,
    );
    assert_eq!(
        r,
        [
            "unannotated src/b.mts:5",
            "outside-pattern src/a.mts:10",
            "test-not-allowed test/a.test.mts:3",
            "dependency-not-allowed src/c.mts:1",
            "runtime-not-allowed",
            "uncovered src/a.mts:29",
        ]
    );
}

#[test]
fn strace_explained_by_the_hook_strace_only_unhooked_and_sandbox_denied() {
    let hook = vec![
        rec(json!({ "op": "writeFile", "target": "/tmp-x/out/a", "stack": stack(&["w (/r/src/a.mts:10:3)"]) })),
        rec(json!({ "kind": "exec", "op": "spawn", "target": "/usr/bin/git", "args": ["status"], "stack": stack(&["s (/r/src/a.mts:30:3)"]) })),
    ];
    let log = [
        r#"1  execve("/usr/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0"#,
        r#"1  openat(AT_FDCWD</r>, "/tmp-x/out/a", O_WRONLY|O_CREAT, 0666) = 3</tmp-x/out/a>"#, // explained
        r#"1  openat(AT_FDCWD</r>, "/tmp-x/hidden", O_WRONLY|O_CREAT, 0666) = 3</tmp-x/hidden>"#, // strace-only
        r#"1  openat(AT_FDCWD</r>, "/home/u/.x", O_WRONLY|O_CREAT, 0666) = -1 EROFS (Read-only file system)"#, // sandbox-denied
        r#"1  openat(AT_FDCWD</r>, "/dev/null", O_WRONLY|O_CLOEXEC) = 4</dev/null>"#, // ignored
        // strace-only: a loopback connection the hook did not see
        r#"1  connect(5<socket:[1]>, {sa_family=AF_INET, sin_port=htons(9), sin_addr=inet_addr("127.0.0.1")}, 16) = -1 EINPROGRESS (Operation now in progress)"#,
        r#"1  vfork() = 2"#,
        r#"2  execve("/usr/bin/git", ["git", "status"], 0x0 /* 3 vars */) = 0"#, // explained by the hook's exec
        r#"2  openat(AT_FDCWD</r>, ".git/index.lock", O_WRONLY|O_CREAT|O_EXCL, 0666) = 3</r/.git/index.lock>"#, // unhooked
    ]
    .join("\n");
    assert_eq!(rules(hook, Some(&log)), ["strace-only", "strace-only", "unhooked-not-allowed <- src/a.mts:30", "sandbox-denied", "uncovered src/a.mts:19"]);
}

#[test]
fn strace_an_operation_on_a_link_that_still_exists_matches_the_link_not_its_target() {
    let dir = TempDir::new("pawtrail-link-");
    std::fs::create_dir(dir.path("target")).unwrap();
    std::os::unix::fs::symlink(dir.path("target"), dir.path("link")).unwrap();
    let hook = vec![rec(json!({ "op": "symlink", "target": dir.path("link"), "stack": stack(&["t (/r/test/a.test.mts:1:1)"]) }))];
    let log = [
        r#"1  execve("/usr/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0"#.to_string(),
        format!(r#"1  symlinkat("{}/target", AT_FDCWD</r>, "{}/link") = 0"#, dir.0, dir.0),
    ]
    .join("\n");
    let mut c = config();
    c.allow.tests = allow("fs.write", &["**"]);
    let v = check(&c, hook, Some(&log));
    assert!(v.findings.iter().all(|f| !f.fail), "{:?}", v.findings.iter().map(|f| f.rule).collect::<Vec<_>>());
}

#[test]
fn strace_a_path_with_dotdot_after_a_link_is_resolved_like_the_kernel_does_on_both_sides() {
    let dir = TempDir::new("pawtrail-dotdot-");
    std::fs::create_dir_all(dir.path("real/sub")).unwrap();
    std::os::unix::fs::symlink(dir.path("real/sub"), dir.path("link")).unwrap();
    // link/../x.txt is real/x.txt for the kernel, x.txt for a plain normalization
    std::fs::write(dir.path("real/x.txt"), "x").unwrap();
    let given = format!("{}/link/../x.txt", dir.0);
    let hook = vec![
        rec(json!({ "op": "writeFile", "target": given, "stack": stack(&["t (/r/test/a.test.mts:1:1)"]) })),
        rec(json!({ "op": "rename", "target": given, "from": format!("{}/link/../y.tmp", dir.0), "stack": stack(&["t (/r/test/a.test.mts:2:1)"]) })),
    ];
    let log = [
        r#"1  execve("/usr/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0"#.to_string(),
        format!(r#"1  openat(AT_FDCWD</r>, "{given}", O_WRONLY|O_CREAT|O_TRUNC, 0666) = 3<{}/real/x.txt>"#, dir.0),
        format!(r#"1  renameat2(AT_FDCWD</r>, "{}/link/../y.tmp", AT_FDCWD</r>, "{given}", 0) = 0"#, dir.0),
    ]
    .join("\n");
    let mut c = config();
    let real = format!("{}/real/**", dir.0);
    c.allow.tests = allow("fs.write", &[real.as_str()]);
    let v = check(&c, hook, Some(&log));
    assert!(v.findings.iter().all(|f| !f.fail));
    // One row (the write and the rename both land on real/x.txt), both confirmed by strace
    let rows: Vec<(Vec<String>, usize)> =
        v.captures.iter().map(|c| (c.targets.iter().map(|t| t.replace("{hosttmp}", "/tmp")).collect(), c.confirmed)).collect();
    assert_eq!(rows, [(vec![format!("{}/real/x.txt", dir.0)], 2)]);
}

/// A minimum coverage that could not be checked (nothing recorded it) is a failure, not a pass
#[test]
fn a_coverage_minimum_without_coverage_fails() {
    let mut c = config();
    c.coverage.lines = Some(100.0);
    let v = check(&c, vec![], None);
    assert!(v.findings.iter().any(|f| f.rule == "coverage-missing" && f.fail), "{:?}", v.findings);
    let v = check(&config(), vec![], None);
    assert!(!v.findings.iter().any(|f| f.rule == "coverage-missing"));
}

/// The JS hook keeps secrets out of the arguments it records: a child's standard input, credentials in options, tokens
/// in a command line (runs Node with the hook, without the sandbox; skipped without Node)
#[test]
fn the_hook_masks_secrets_in_the_arguments_it_records() {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("skipped: needs node");
        return;
    }
    let dir = TempDir::new("pawtrail-hooktest-");
    let script = r#"
const cp = require('node:child_process');
cp.spawnSync('true', ['--token=abcdef', 'ghp' + '_0123456789abcdefghijABCDEFGHIJ', '--password', 'CANARY1'], { input: 'secret-stdin', cwd: '/', env: { K: 'v' } });
cp.execSync('true --password CANARY2');
cp.execSync("true --password 'ALPHA CANARY3' --x");
cp.spawnSync('true', ['--password', '-DASH_CANARY4']);
cp.execSync('true --password CANARY5 ' + 'x'.repeat(600));
"#;
    let r = Command::new("node")
        .args([&format!("--import={}/assets/hook.mjs", common::root()), "-e", script])
        .env("PAWTRAIL_LOG_DIR", &dir.0)
        .env("NODE_OPTIONS", "")
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let logs: String = std::fs::read_dir(&dir.0).unwrap().map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap()).collect();
    let exec = logs.lines().find(|l| l.contains("\"kind\":\"exec\"")).expect("the exec is recorded");
    for secret in ["secret-stdin", "abcdef", "ghp_0123", "\"v\""] {
        assert!(!exec.contains(secret), "{secret} in {exec}");
    }
    // (the script itself, in the start record's execArgv, holds them as source text)
    let execs: Vec<&str> = logs.lines().filter(|l| l.contains("\"kind\":\"exec\"")).collect();
    assert_eq!(execs.len(), 5, "{logs}");
    for secret in ["CANARY1", "CANARY2", "CANARY3", "CANARY4", "CANARY5"] {
        assert!(!execs.iter().any(|l| l.contains(secret)), "{secret} in {execs:?}");
    }
    assert!(exec.contains("\"cwd\":\"/\"") && exec.contains("--token=<secret>"), "{exec}");
}

// --- the whole run, in the real sandbox (needs bubblewrap with user namespaces, and strace) ---

fn sandbox_ok() -> bool {
    // strace must be able to trace: not under another strace (when pawtrail audits itself, a process has one tracer only)
    let ok = Command::new("bwrap").args(["--ro-bind", "/", "/", "--unshare-net", "true"]).output().is_ok_and(|o| o.status.success())
        && Command::new("strace").args(["-o", "/dev/null", "true"]).output().is_ok_and(|o| o.status.success());
    if !ok {
        // CI sets this: there, a missing sandbox is a failure, not a skip
        assert!(std::env::var("PAWTRAIL_REQUIRE_SANDBOX").is_err(), "bwrap (with user namespaces) and strace are required");
        eprintln!("skipped: needs bwrap (with user namespaces) and strace");
    }
    ok
}

/// Runs the audit of a fixture; returns the exit code, report.json and the output
fn audit(name: &str) -> (i32, Value, String) {
    let out = TempDir::new("pawtrail-test-");
    let r = Command::new(env!("CARGO_BIN_EXE_pawtrail"))
        .args(["run", &format!("{}/tests/fixtures/{name}", common::root()), "--out", &out.0])
        .env("NODE_OPTIONS", "")
        .output()
        .unwrap();
    let report: Value = serde_json::from_str(&std::fs::read_to_string(out.path("report.json")).unwrap()).unwrap();
    // The run's temporary directory (outside --out)
    if let Ok(t) = std::fs::read_to_string(out.path("tmpdir")) {
        if t.contains("pawtrail-tmp-") {
            let _ = std::fs::remove_dir_all(t.trim());
        }
    }
    (r.status.code().unwrap_or(-1), report, String::from_utf8_lossy(&r.stdout).into_owned() + &String::from_utf8_lossy(&r.stderr))
}

#[test]
fn run_a_clean_project_passes_with_the_line_coverage_of_every_process() {
    if !sandbox_ok() {
        return;
    }
    let (code, report, out) = audit("good");
    assert_eq!(code, 0, "{out}");
    assert_eq!(report["findings"], json!([]));
    let cov: Vec<(String, u64, u64)> = report["coverage"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["file"].as_str().unwrap().to_string(), c["lines"].as_u64().unwrap(), c["covered"].as_u64().unwrap()))
        .collect();
    assert_eq!(cov, [("src/app.mts".to_string(), 4, 4)]);
}

#[test]
fn run_violations_are_found_with_the_site_and_the_test() {
    if !sandbox_ok() {
        return;
    }
    let (code, report, out) = audit("bad");
    assert_eq!(code, 1, "{out}");
    let mut got: Vec<String> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let tests: Vec<&str> = f["tests"].as_array().unwrap().iter().map(|t| t.as_str().unwrap()).collect();
            format!("{} {} {}", f["rule"].as_str().unwrap(), f["site"].as_str().unwrap_or(""), tests.join("|")).trim().to_string()
        })
        .collect();
    got.sort();
    assert_eq!(
        got,
        [
            "outside-pattern src/app.mts:7 saves into a temporary directory",
            "sandbox-denied src/app.mts:12 does something sneaky", // EROFS: the home directory is read-only
            "sandbox-denied src/app.mts:15 does something sneaky", // ENETUNREACH: no network
            "unannotated src/app.mts:12 does something sneaky",
            "unannotated src/app.mts:15 does something sneaky", // the fetch the lint can't see
        ]
    );
    assert!(out.contains("src/app.mts:12: fs.writeFileSync (fs.write) has no pawtrail annotation"), "{out}");
}

/// UDP: sends and connects are judged by the annotation of the socket's createSocket (the sink the lint sees); a send
/// outside the network is denied by the sandbox and recorded (sendmsg), connected or not
#[test]
fn run_udp_is_judged_by_where_the_socket_was_created() {
    if !sandbox_ok() {
        return;
    }
    let (code, report, out) = audit("udp");
    assert_eq!(code, 1, "{out}");
    let mut got: Vec<String> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            format!(
                "{} {} {} {}",
                f["rule"].as_str().unwrap(),
                f["op"].as_str().unwrap_or(""),
                f["site"].as_str().unwrap_or(""),
                f["targets"][0].as_str().unwrap_or("")
            )
        })
        .collect();
    got.sort();
    assert_eq!(
        got,
        [
            "outside-pattern dgram.connect src/app.mts:16 192.0.2.10:9",
            "outside-pattern dgram.send src/app.mts:6 192.0.2.9:9",
            "sandbox-denied connect src/app.mts:16 192.0.2.10:9",
            "sandbox-denied sendmsg src/app.mts:6 192.0.2.9:9",
        ],
        "{out}"
    );
    // The local send is allowed by the annotation, once, and strace saw it
    let local: Vec<(String, u64, u64)> = report["captures"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["targets"][0] == "127.0.0.1:9")
        .map(|c| (c["basis"].as_str().unwrap().to_string(), c["count"].as_u64().unwrap(), c["confirmed"].as_u64().unwrap()))
        .collect();
    assert_eq!(local, [("annotation src/app.mts:5".to_string(), 1, 1)]);
}

/// A file's metadata: changed through a descriptor opened read-only (fchmod), and its times set (utimes). strace sees
/// both, so they are confirmed, and the attempt outside the writable places is denied by the sandbox and reported
#[test]
fn run_metadata_changes_are_recorded_by_both() {
    if !sandbox_ok() {
        return;
    }
    let (code, report, out) = audit("meta");
    assert_eq!(code, 1, "{out}");
    let mut got: Vec<String> =
        report["findings"].as_array().unwrap().iter().map(|f| format!("{} {}", f["rule"].as_str().unwrap(), f["site"].as_str().unwrap_or(""))).collect();
    got.sort();
    assert_eq!(got, ["sandbox-denied src/app.mts:13", "unannotated src/app.mts:13"], "{out}");
    let fchmod: Vec<(String, u64)> = report["captures"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["ops"][0] == "fchmod")
        .map(|c| (c["basis"].as_str().unwrap().to_string(), c["confirmed"].as_u64().unwrap()))
        .collect();
    assert_eq!(fchmod, [("annotation src/app.mts:6".to_string(), 1)], "the descriptor's path, and strace saw it");
}

// --- Rust tools: the stacks of strace -k, mapped to source lines ---

use pawtrail::strace::StackEntry;
use pawtrail::symbolize::SourceFrame;

/// A stand-in for the line tables: the offset of a frame stands for a source line, by a table
fn fake_symbols(stack: &[StackEntry]) -> Vec<SourceFrame> {
    let table: &[(u64, &str, i64)] = &[
        (1, "/rustc/abc/library/std/src/fs.rs", 10),
        (2, "/r/src/a.mts", 10), // an annotated line (fs.write {tmp}/out/**)
        (3, "/r/src/b.rs", 7),
        (4, "/home/u/.cargo/registry/src/index.crates.io-1/ureq-2.9.1/src/lib.rs", 5),
        (5, "/r/src/a.mts", 30),                 // an annotated line (exec git)
        (6, "/r/test/t.rs", 3),                  // test code (config.tests is ["test"] here)
        (7, "../../deps/uv/src/unix/fs.c", 369), // the line tables of another program (Node's libuv)
        (8, "/build/node/src/node.cc", 10),
        // one address, several functions (inlined; innermost first): a dependency's code inlined into a test, and into
        // the tool's own code
        (9, "/home/u/.cargo/registry/src/index.crates.io-1/ureq-2.9.1/src/lib.rs", 9),
        (9, "/r/test/t.rs", 8),
        (10, "/home/u/.cargo/registry/src/index.crates.io-1/ureq-2.9.1/src/lib.rs", 9),
        (10, "/r/src/b.rs", 7),
    ];
    stack.iter().flat_map(|e| table.iter().filter(|t| t.0 == e.offset).map(|t| SourceFrame { file: t.1.into(), line: t.2 })).collect()
}

/// Source lines from outside the audited directory (another program's line tables, like Node's) are not the tool's code:
/// such a process is judged like one without the hook and without stacks
#[test]
fn source_lines_of_other_programs_are_not_the_tools() {
    let log = [
        r#"1  execve("/r/target/release/tool", ["tool"], 0x0 /* 3 vars */) = 0"#,
        r#"1  vfork() = 2"#,
        r#"2  execve("/usr/bin/node", ["node", "-e", "x"], 0x0 /* 3 vars */) = 0"#,
        r#"2  openat(AT_FDCWD</r>, "/home/u/x", O_WRONLY|O_CREAT, 0666) = 3</home/u/x>"#,
        " > /usr/bin/node(uv_fs_open+0x1) [0x7]",
        " > /usr/bin/node(main+0x1) [0x8]",
    ]
    .join("\n");
    assert_eq!(rust_rules(&log), ["unhooked-not-allowed - -", "uncovered src/a.mts:19 -", "uncovered src/a.mts:29 -", "uncovered src/a.mts:9 -"]);
}

fn rust_rules(log: &str) -> Vec<String> {
    let lint = lint();
    let vars = vars();
    let config = config();
    let v = verify(&VerifyInput {
        config: &config,
        lint: &lint,
        hook: vec![],
        strace: Some(parse_strace(log, ROOT)),
        vars: &vars,
        own_paths: vec![],
        exit_code: None,
        coverage: None,
        missing: vec![],
        symbolize: Some(&fake_symbols),
    })
    .unwrap();
    v.findings.iter().map(|f| format!("{} {} {}", f.rule, f.site.as_deref().unwrap_or("-"), f.pkg.as_deref().unwrap_or("-"))).collect()
}

/// In an optimized build, the line tables can put a call inside a dependency's code inlined at that address. Inlined
/// into a test, the call is the test's (test code is never inlined into a dependency); inlined into the tool's own code,
/// it is the dependency's
#[test]
fn rust_inlined_dependency_code_in_a_test_is_the_tests() {
    let frame = |o: u64| format!(" > /r/target/release/tool(f+0x1) [0x{o:x}]");
    let log = |o: u64| {
        [
            r#"1  execve("/r/target/release/tool", ["tool"], 0x0 /* 3 vars */) = 0"#.to_string(),
            r#"1  openat(AT_FDCWD</r>, "/tmp-x/t", O_WRONLY|O_CREAT, 0666) = 3</tmp-x/t>"#.to_string(),
            frame(1),
            frame(o),
        ]
        .join("\n")
    };
    assert_eq!(
        rust_rules(&log(9)),
        ["uncovered src/a.mts:19 -", "uncovered src/a.mts:29 -", "uncovered src/a.mts:9 -"],
        "the test's write, allowed by allow.tests"
    );
    assert_eq!(rust_rules(&log(10))[0], "dependency-not-allowed src/b.rs:7 ureq");
}

#[test]
fn rust_stacks_decide_like_the_js_hook() {
    let frame = |o: u64| format!(" > /r/target/release/tool(f+0x1) [0x{o:x}]");
    let log = [
        r#"1  execve("/r/target/release/tool", ["tool"], 0x0 /* 3 vars */) = 0"#.to_string(),
        // annotated, inside the pattern
        r#"1  openat(AT_FDCWD</r>, "/tmp-x/out/a", O_WRONLY|O_CREAT, 0666) = 3</tmp-x/out/a>"#.into(),
        frame(1),
        frame(2),
        // not annotated
        r#"1  openat(AT_FDCWD</r>, "/tmp-x/b", O_WRONLY|O_CREAT, 0666) = 3</tmp-x/b>"#.into(),
        frame(1),
        frame(3),
        // a crate that is not allowed, called from b.rs
        r#"1  connect(5<socket:[1]>, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("1.2.3.4")}, 16) = 0"#.into(),
        frame(4),
        frame(3),
        // test code inside the allowed paths
        r#"1  openat(AT_FDCWD</r>, "/tmp-x/t", O_WRONLY|O_CREAT, 0666) = 3</tmp-x/t>"#.into(),
        frame(6),
        // a program started with posix_spawn: its own stack has no source frames; the parent's rt_sigprocmask before the
        // clone has
        r#"1  rt_sigprocmask(SIG_BLOCK, ~[], [], 8) = 0"#.into(),
        frame(5),
        r#"1  clone3({flags=CLONE_VM|CLONE_VFORK|CLONE_CLEAR_SIGHAND, exit_signal=SIGCHLD, stack=0x1, stack_size=0x9000}, 88 <unfinished ...>"#.into(),
        r#"2  execve("/usr/bin/git", ["git", "status"], 0x0 /* 3 vars */) = 0"#.into(),
        " > /usr/lib/x86_64-linux-gnu/libc.so.6(execve+0xb) [0xef03b]".into(),
        r#"1  <... clone3 resumed>) = 2"#.into(),
        " > /usr/lib/x86_64-linux-gnu/libc.so.6(__clone+0x23d) [0x129ebd]".into(),
        " > unexpected_backtracing_error [0x1000]".into(),
        // a process without line tables (or not Rust): the unhooked rules, with the code that started it
        r#"2  openat(AT_FDCWD</r>, "/r/.git/index.lock", O_WRONLY|O_CREAT|O_EXCL, 0666) = 3</r/.git/index.lock>"#.into(),
        " > /usr/bin/git(main+0x1) [0x99]".into(),
    ]
    .join("\n");
    assert_eq!(
        rust_rules(&log),
        ["unannotated src/b.rs:7 -", "dependency-not-allowed src/b.rs:7 ureq", "unhooked-not-allowed - -", "uncovered src/a.mts:19 -",]
    );
}

#[test]
fn a_stack_strace_could_not_follow_is_counted() {
    let lint = lint();
    let vars = vars();
    let config = config();
    let log = [
        r#"1  execve("/r/target/release/tool", ["tool"], 0x0 /* 3 vars */) = 0"#,
        r#"1  openat(AT_FDCWD</r>, "/tmp-x/out/a", O_WRONLY|O_CREAT, 0666) = 3</tmp-x/out/a>"#,
        " > /usr/lib/x86_64-linux-gnu/libc.so.6(__open64+0x55) [0x11b445]",
        " > /r/target/release/tool(std::fs::write::inner+0xb8) [0x99]",
        " > unexpected_backtracing_error [0xb000007ffeed9020]",
    ]
    .join("\n");
    let strace = parse_strace(&log, ROOT);
    assert!(strace.events[0].stack_cut);
    let v = verify(&VerifyInput {
        config: &config,
        lint: &lint,
        hook: vec![],
        strace: Some(strace),
        vars: &vars,
        own_paths: vec![],
        exit_code: None,
        coverage: None,
        missing: vec![],
        symbolize: Some(&fake_symbols),
    })
    .unwrap();
    assert_eq!(v.summary.cut_stacks, 1);
    let md = pawtrail::report::markdown(&v.findings, &v.summary, &v.captures, None, None, ROOT, pawtrail::lang::Lang::En);
    assert!(md.contains("force-frame-pointers"), "{md}");
}

/// Every capture says what allowed it, in English in report.json, and the reports show it in their language
#[test]
fn every_capture_says_what_allowed_it() {
    use pawtrail::lang::Lang;
    use pawtrail::verify::basis_text;
    let own = |line: u32| stack(&[&format!("w (/r/src/a.mts:{line}:3)")]);
    let runtime = stack(&["x (node:internal/x:1:1)"]);
    let hook = vec![
        // allowed by the annotation at line 9
        rec(json!({ "op": "writeFile", "target": "/tmp-x/out/a", "stack": own(10) })),
        // ignored by the policy
        rec(json!({ "op": "writeFile", "target": "/dev/null", "stack": own(40) })),
        // a connection inside fetch: judged by the fetch call
        rec(json!({ "kind": "net", "op": "connect", "target": "1.2.3.4:443", "stack": runtime, "via": { "op": "fetch", "stack": own(20) } })),
        // runtime frames only, below an earlier write: its follow-up
        rec(json!({ "op": "mkdir", "target": "/tmp-x/out/d", "stack": own(10) })),
        rec(json!({ "op": "unlink", "target": "/tmp-x/out/d/x", "stack": runtime })),
        // runtime frames only, allowed by allow.runtime
        rec(json!({ "kind": "exec", "op": "spawn", "target": "/usr/bin/node", "stack": runtime })),
        // an allowed dependency, called from an annotated line
        rec(
            json!({ "kind": "net", "op": "connect", "target": "5.6.7.8:443", "stack": stack(&["c (/r/node_modules/undici/x.js:1:1)", "f (/r/src/a.mts:20:5)"]) }),
        ),
        // the test code
        rec(json!({ "op": "writeFile", "target": "/tmp-x/t", "stack": stack(&["t (/r/test/a.test.mts:3:1)"]) })),
    ];
    let v = check(&config(), hook, None);
    assert!(!v.findings.iter().any(|f| f.fail), "{:?}", v.findings);
    let mut bases: Vec<&str> = v.captures.iter().map(|c| c.basis.as_str()).collect();
    bases.sort();
    bases.dedup();
    assert_eq!(
        bases,
        [
            "a connection inside fetch (judged by that call)",
            "allow.dependencies.undici + annotation src/a.mts:19",
            "allow.runtime",
            "allow.tests",
            "annotation src/a.mts:9",
            "follow-up of an earlier operation (rm -r, ...)",
            "ignore",
        ]
    );
    let ja: Vec<String> = [
        "a connection inside fetch (judged by that call)",
        "allow.dependencies.undici + annotation src/a.mts:19",
        "annotation src/a.mts:9",
        "follow-up of an earlier operation (rm -r, ...)",
        "allow.runtime (strace only)",
        "allow.tests",
    ]
    .iter()
    .map(|b| basis_text(b, Lang::Ja))
    .collect();
    assert_eq!(
        ja,
        [
            "fetch の中の接続(fetch の呼び出しで判定)",
            "allow.dependencies.undici + 注釈 src/a.mts:19",
            "注釈 src/a.mts:9",
            "前の操作の続き(rm -r など)",
            "allow.runtime(strace のみ)",
            "allow.tests",
        ]
    );
    assert_eq!(basis_text("annotation src/a.mts:9", Lang::En), "annotation src/a.mts:9");
}

/// The coverage floors (lines, functions, branches) and malformed exclusions are failures; a coverage above them is not
#[test]
fn coverage_below_the_floors_and_malformed_exclusions_fail() {
    use pawtrail::coverage::{Counts, FileCoverage, Problem};
    let file = |problems: Vec<Problem>| FileCoverage {
        file: "/r/src/a.mts".into(),
        lines: 10,
        covered: 8,
        uncovered: vec![3, 4],
        executable: (1..=10).collect(),
        not_loaded: false,
        ignored: vec![],
        problems,
        functions: Counts { total: 4, covered: 3 },
        branches: Counts { total: 10, covered: 5 },
        missed: vec![],
    };
    let run = |lines: f64, functions: f64, branches: f64, cov: &[FileCoverage]| -> Vec<String> {
        let mut c = config();
        c.coverage = CoverageMin { lines: Some(lines), functions: Some(functions), branches: Some(branches) };
        let (lint, vars) = (lint(), vars());
        let v = verify(&VerifyInput {
            config: &c,
            lint: &lint,
            hook: vec![rec(json!({ "kind": "start" }))],
            strace: None,
            vars: &vars,
            own_paths: vec![],
            exit_code: Some(0),
            coverage: Some(cov),
            missing: vec![],
            symbolize: None,
        })
        .unwrap();
        v.findings.iter().filter(|f| f.fail).map(|f| format!("{} {}", f.rule, f.detail.as_deref().unwrap_or(""))).collect()
    };
    assert_eq!(
        run(90.0, 80.0, 60.0, &[file(vec![])]),
        ["coverage-below functions 75.0% < 80%", "coverage-below branches 50.0% < 60%", "coverage-below lines 80.0% < 90%"]
    );
    assert!(run(80.0, 75.0, 50.0, &[file(vec![])]).is_empty());
    let bad = Problem { line: 7, message: "coverage: ignore needs a reason (after \" -- \")".into() };
    assert_eq!(run(0.0, 0.0, 0.0, &[file(vec![bad])]), ["coverage-ignore-invalid coverage: ignore needs a reason (after \" -- \")"]);
}

/// Two missing records are two findings, each with what is missing
#[test]
fn each_missing_record_is_a_finding_of_its_own() {
    let (c, lint, vars) = (config(), lint(), vars());
    let v = verify(&VerifyInput {
        config: &c,
        lint: &lint,
        hook: vec![],
        strace: None,
        vars: &vars,
        own_paths: vec![],
        exit_code: None,
        coverage: None,
        missing: vec!["exit-code: missing".into(), "strace.log: missing".into()],
        symbolize: None,
    })
    .unwrap();
    let missing: Vec<&str> = v.findings.iter().filter(|f| f.rule == "records-missing").filter_map(|f| f.detail.as_deref()).collect();
    assert_eq!(missing, ["exit-code: missing", "strace.log: missing"]);
}
