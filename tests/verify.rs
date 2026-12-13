//! The check (hook and strace records against the snapshot and the policy), and whole runs in the real sandbox

mod common;

use common::TempDir;
use pawtrail::config::{Allow, Config, CoverageMin, Policy};
use pawtrail::lint::{LintResult, Sink};
use pawtrail::sites::Sites;
use pawtrail::snapshot::{Entry, Snapshot};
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
        allow: Policy { tests: allow("fs.write", &["{tmp}/**"]) },
        ignore: allow("fs.write", &["/dev/**"]),
        coverage: CoverageMin::default(),
        generalize: vec![],
    }
}

fn vars() -> VarList {
    let list: Vec<(String, String)> = [("tmp", "/tmp-x"), ("cwd", ROOT), ("root", ROOT), ("home", "/home/u"), ("node", "/usr/bin/node"), ("hosttmp", "/tmp")]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    VarList { map: list.iter().cloned().collect(), list }
}

/// A source file with named functions at the given lines (first and last), the other lines empty
fn source(functions: &[(&str, usize, usize)], rust: bool) -> String {
    let n = functions.iter().map(|f| f.2).max().unwrap_or(0) + 5;
    let mut lines = vec![String::new(); n];
    for (name, a, b) in functions {
        lines[a - 1] = if rust { format!("fn {name}() {{") } else { format!("function {name}() {{") };
        lines[b - 1] = "}".into();
    }
    lines.join("\n")
}

/// The functions of the sources the records name (the files do not exist): src/a.mts has w (lines 8-12, a write at 10),
/// c (18-22, a connection at 20), s (28-32, a spawn at 30) and d (48-52, an eval at 50), and line 40 outside every
/// function; src/b.mts has b (3-7); src/c.mts has go (1-2); src/b.rs has b (5-9)
fn sites(path: &str) -> Sites {
    match path {
        "/r/src/a.mts" => Sites::of(path, &source(&[("w", 8, 12), ("c", 18, 22), ("s", 28, 32), ("d", 48, 52)], false)),
        "/r/src/b.mts" => Sites::of(path, &source(&[("b", 3, 7)], false)),
        "/r/src/c.mts" => Sites::of(path, &source(&[("go", 1, 2)], false)),
        "/r/src/b.rs" => Sites::of(path, &source(&[("b", 5, 9)], true)),
        _ => Sites::default(),
    }
}

fn entry(site: &str, kind: &str, via: Option<&str>, target: &str) -> Entry {
    Entry { site: site.into(), kind: kind.into(), via: via.map(String::from), target: target.into(), reason: Some("r".into()) }
}

/// What the tool does, as accepted: w writes under {tmp}/out, c connects through undici, s starts git
fn snapshot_of_the_tool() -> Snapshot {
    Snapshot {
        entries: vec![
            entry("src/a.mts#w", "fs.write", None, "{tmp}/out/**"),
            entry("src/a.mts#c", "net", Some("undici"), "*"),
            entry("src/a.mts#s", "exec", None, "git"),
        ],
    }
}

fn lint() -> LintResult {
    let file = "/r/src/a.mts".to_string();
    LintResult {
        files: vec![file.clone()],
        sinks: vec![Sink { file: file.clone(), line: 10, kind: "fs.write", api: "fs.writeFileSync".into() }],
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

/// Everything verify reads, with the defaults of these tests
struct Run<'a> {
    config: Config,
    vars: VarList,
    lint: LintResult,
    snapshot: Snapshot,
    hook: Vec<HookRecord>,
    log: Option<String>,
    own_paths: Vec<String>,
    exit_code: Option<i64>,
    coverage: Option<&'a [pawtrail::coverage::FileCoverage]>,
    missing: Vec<String>,
    rust: bool,
    /// A start record of process 1 first (a process with the JS hook)
    hooked: bool,
}

impl<'a> Run<'a> {
    fn new(hook: Vec<HookRecord>, log: Option<&str>) -> Run<'a> {
        Run {
            config: config(),
            vars: vars(),
            lint: lint(),
            snapshot: snapshot_of_the_tool(),
            hook,
            log: log.map(String::from),
            own_paths: vec![],
            exit_code: None,
            coverage: None,
            missing: vec![],
            rust: false,
            hooked: true,
        }
    }

    fn verify(self) -> Verified {
        let mut all = if self.hooked { vec![rec(json!({ "kind": "start" }))] } else { vec![] };
        all.extend(self.hook);
        verify(&VerifyInput {
            config: &self.config,
            lint: &self.lint,
            snapshot: &self.snapshot,
            hook: all,
            strace: self.log.as_deref().map(|l| parse_strace(l, ROOT)),
            vars: &self.vars,
            own_paths: self.own_paths,
            exit_code: self.exit_code,
            coverage: self.coverage,
            missing: self.missing,
            symbolize: if self.rust { Some(&fake_symbols) } else { None },
            sites: Some(&sites),
        })
        .unwrap()
    }
}

fn check(hook: Vec<HookRecord>, strace_log: Option<&str>) -> Verified {
    Run::new(hook, strace_log).verify()
}

/// The whole result (every finding and capture with all their fields, the summary and the snapshot's entries) against
/// tests/golden/verify/<name>.json: the rules a test lists say which checks fired, the golden file what each of them says
/// (kind, site, origin, package, process, basis, targets, calls, the entry a new operation would add). A difference is a
/// change of behavior: fix it, or, if it is intended, read the new file and set PAWTRAIL_UPDATE_GOLDEN=1 to write it.
fn golden(name: &str, v: &Verified) {
    let got = json!({ "findings": v.findings, "captures": v.captures, "summary": v.summary, "entries": v.entries });
    common::golden_text(&format!("verify/{name}.json"), &(serde_json::to_string_pretty(&got).unwrap() + "\n"));
}

/// A finding in a line: its rule, number, site, `via`, the entry a new operation would add, and the origin
fn line(f: &Finding) -> String {
    let mut s = f.rule.to_string();
    if let Some(n) = f.number {
        s += &format!(" #{n}");
    }
    if let Some(site) = &f.site {
        s += &format!(" {site}");
    }
    if let Some(p) = &f.pkg {
        s += &format!(" via {p}");
    }
    if let (Some(e), "new") = (&f.entry, f.rule) {
        s += &format!(" {} {}", e.kind, e.target);
    }
    if let Some(o) = &f.origin {
        s += &format!(" <- {o}");
    }
    s
}

fn rules(name: &str, hook: Vec<HookRecord>, strace_log: Option<&str>) -> Vec<String> {
    let v = check(hook, strace_log);
    golden(name, &v);
    v.findings.iter().map(line).collect()
}

#[test]
fn explained_operations_pass_and_the_entries_not_seen_are_reported() {
    let r = rules("explained", vec![rec(json!({ "op": "writeFile", "target": "/tmp-x/out/a", "stack": stack(&["w (/r/src/a.mts:10:3)"]) }))], None);
    assert_eq!(r, ["not-seen #1 src/a.mts#c via undici", "not-seen #2 src/a.mts#s"]);
}

#[test]
fn each_rule() {
    let r = rules(
        "each-rule",
        vec![
            // another target: new
            rec(json!({ "op": "writeFile", "target": "/tmp-x/elsewhere", "stack": stack(&["w (/r/src/a.mts:10:3)"]) })),
            // the same target from another function: new
            rec(json!({ "op": "writeFile", "target": "/tmp-x/out/a", "stack": stack(&["w (/r/src/b.mts:5:1)"]) })),
            // test code outside allow.tests
            rec(json!({ "op": "writeFile", "target": "/home/u/x", "stack": stack(&["t (/r/test/a.test.mts:3:1)"]) })),
            // a dependency the snapshot names, called from its function
            rec(
                json!({ "kind": "net", "op": "connect", "target": "1.2.3.4:443", "stack": stack(&["c (/r/node_modules/undici/x.js:1:1)", "f (/r/src/a.mts:20:5)"]) }),
            ),
            // another dependency: new
            rec(
                json!({ "kind": "net", "op": "connect", "target": "1.2.3.4:443", "stack": stack(&["c (/r/node_modules/evil/x.js:1:1)", "f (/r/src/c.mts:1:1)"]) }),
            ),
            // the single removals inside an rm -r: left out
            rec(json!({ "op": "unlink", "target": "/tmp-x/out/a/child", "stack": stack(&["rimraf (node:internal/fs/rimraf:79:5)"]) })),
            // the runtime's own: new, at <runtime>
            rec(json!({ "op": "unlink", "target": "/elsewhere", "stack": stack(&["x (node:internal/x:1:1)"]) })),
        ],
        None,
    );
    assert_eq!(
        r,
        [
            "new #1 <runtime> fs.write /elsewhere",
            "new #2 src/a.mts#w fs.write {tmp}/elsewhere",
            "new #3 src/b.mts#b fs.write {tmp}/out/a",
            "new #4 src/c.mts#go via evil net 1.2.3.4:443",
            "test-not-allowed test/a.test.mts",
            "not-seen #5 src/a.mts#s",
            // (w wrote elsewhere only)
            "not-seen #6 src/a.mts#w",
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
        r#"1  openat(AT_FDCWD</r>, "/tmp-x/hidden", O_WRONLY|O_CREAT, 0666) = 3</tmp-x/hidden>"#, // strace only
        r#"1  openat(AT_FDCWD</r>, "/home/u/.x", O_WRONLY|O_CREAT, 0666) = -1 EROFS (Read-only file system)"#, // sandbox-denied
        r#"1  openat(AT_FDCWD</r>, "/dev/null", O_WRONLY|O_CLOEXEC) = 4</dev/null>"#, // ignored
        // strace only: a loopback connection the hook did not see
        r#"1  connect(5<socket:[1]>, {sa_family=AF_INET, sin_port=htons(9), sin_addr=inet_addr("127.0.0.1")}, 16) = -1 EINPROGRESS (Operation now in progress)"#,
        r#"1  vfork() = 2"#,
        r#"2  execve("/usr/bin/git", ["git", "status"], 0x0 /* 3 vars */) = 0"#, // explained by the hook's exec
        r#"2  openat(AT_FDCWD</r>, ".git/index.lock", O_WRONLY|O_CREAT|O_EXCL, 0666) = 3</r/.git/index.lock>"#, // git's: new
    ]
    .join("\n");
    assert_eq!(
        rules("strace-explained", hook, Some(&log)),
        [
            "new #1 <runtime> fs.write {tmp}/hidden",
            "new #2 <runtime> net 127.0.0.1:9",
            "new #3 src/a.mts#s via git fs.write {root}/.git/index.lock <- src/a.mts:30",
            "sandbox-denied <runtime>",
            "not-seen #4 src/a.mts#c via undici",
        ]
    );
    // what strace alone saw says so
    let v = check(vec![], Some(&log));
    let f = v.findings.iter().find(|f| f.rule == "new" && f.kind.as_deref() == Some("net")).unwrap();
    assert_eq!(f.detail.as_deref(), Some(pawtrail::verify::STRACE_ONLY));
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
    let mut run = Run::new(hook, Some(&log));
    run.config.allow.tests = allow("fs.write", &["**"]);
    let v = run.verify();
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
    let mut run = Run::new(hook, Some(&log));
    let real = format!("{}/real/**", dir.0);
    run.config.allow.tests = allow("fs.write", &[real.as_str()]);
    let v = run.verify();
    assert!(v.findings.iter().all(|f| !f.fail));
    // One row (the write and the rename both land on real/x.txt), both confirmed by strace
    let rows: Vec<(Vec<String>, usize)> =
        v.captures.iter().map(|c| (c.targets.iter().map(|t| t.replace("{hosttmp}", "/tmp")).collect(), c.confirmed)).collect();
    assert_eq!(rows, [(vec![format!("{}/real/x.txt", dir.0)], 2)]);
}

/// The hook names a connection as it was given (a host name), strace by the address it went to: they are the same
/// connection when the ports agree
#[test]
fn strace_a_connection_by_name_matches_its_address() {
    let hook = vec![rec(
        json!({ "kind": "net", "op": "connect", "target": "localhost:9", "stack": stack(&["c (/r/node_modules/undici/x.js:1:1)", "c (/r/src/a.mts:20:3)"]) }),
    )];
    let log = [
        r#"1  execve("/usr/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0"#,
        r#"1  connect(5<socket:[1]>, {sa_family=AF_INET, sin_port=htons(9), sin_addr=inet_addr("127.0.0.1")}, 16) = 0"#,
    ]
    .join("\n");
    let v = check(hook, Some(&log));
    assert!(v.findings.iter().all(|f| !f.fail), "{:?}", v.findings.iter().map(line).collect::<Vec<_>>());
    let row = v.captures.iter().find(|c| c.kind == "net").unwrap();
    assert_eq!((row.count, row.confirmed), (1, 1), "the hook's connect, confirmed by strace");
}

/// The whole reports (report.md and the pull request comment, in English and Japanese) for a run with a finding of every
/// rule, captures of every basis, code that never ran at every level (out of order) and exclusions, against
/// tests/golden/report/
#[test]
fn reports_in_full() {
    use pawtrail::coverage::{Counts, FileCoverage, Ignored, Missed, Risk};
    use pawtrail::lang::Lang;
    use pawtrail::report::{comment_markdown, markdown};
    let hook = vec![
        rec(json!({ "op": "writeFile", "target": "/tmp-x/elsewhere", "test": "t1", "stack": stack(&["w (/r/src/a.mts:10:3)"]) })),
        rec(json!({ "op": "writeFile", "target": "/tmp-x/out/a", "params": ["utf8"], "stack": stack(&["w (/r/src/b.mts:5:1)"]) })),
        rec(json!({ "op": "writeFile", "target": "/home/u/x", "stack": stack(&["t (/r/test/a.test.mts:3:1)"]) })),
        rec(json!({ "kind": "net", "op": "connect", "target": "1.2.3.4:443", "stack": stack(&["c (/r/node_modules/evil/x.js:1:1)", "f (/r/src/c.mts:1:1)"]) })),
        rec(json!({ "op": "unlink", "target": "/elsewhere", "stack": stack(&["x (node:internal/x:1:1)"]) })),
        rec(json!({ "op": "writeFile", "target": "/tmp-x/t", "test": "t2", "stack": stack(&["t (/r/test/a.test.mts:4:1)"]) })),
        rec(json!({ "op": "writeFile", "target": "/dev/null", "stack": stack(&["w (/r/src/a.mts:40:3)"]) })),
        rec(json!({ "kind": "exec", "op": "spawn", "target": "/usr/bin/git", "args": ["status"], "stack": stack(&["s (/r/src/a.mts:30:3)"]) })),
        // an operation without a target
        rec(json!({ "kind": "net", "op": "connect", "stack": stack(&["c (/r/src/b.mts:6:1)"]) })),
    ];
    let log = [
        r#"1  execve("/usr/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0"#,
        r#"1  openat(AT_FDCWD</r>, "/tmp-x/hidden", O_WRONLY|O_CREAT, 0666) = 3</tmp-x/hidden>"#,
        r#"1  openat(AT_FDCWD</r>, "/home/u/.x", O_WRONLY|O_CREAT, 0666) = -1 EROFS (Read-only file system)"#,
        r#"1  vfork() = 2"#,
        r#"2  execve("/usr/bin/git", ["git", "status"], 0x0 /* 3 vars */) = 0"#,
        r#"2  openat(AT_FDCWD</r>, ".git/index.lock", O_WRONLY|O_CREAT|O_EXCL, 0666) = 3</r/.git/index.lock>"#,
    ]
    .join("\n");
    let mut lint = lint();
    // an untested external operation call whose line ran (b.mts is not in the coverage below: never reached)
    lint.sinks.push(Sink { file: "/r/src/a.mts".into(), line: 50, kind: "dynamic", api: "eval".into() });
    lint.sinks.push(Sink { file: "/r/src/b.mts".into(), line: 4, kind: "exec", api: "child_process.spawn".into() });
    let missed = |line: usize, kind: &'static str, name: Option<&str>, risk: Option<(&'static str, &'static str)>| Missed {
        line,
        col: 1,
        kind,
        name: name.map(String::from),
        code: format!("line {line} `x`"),
        start: 0,
        end: 1,
        risk: risk.map(|(level, rule)| Risk { level, rule }),
    };
    let coverage = vec![FileCoverage {
        file: "/r/src/a.mts".into(),
        lines: 40,
        covered: 30,
        uncovered: vec![2, 3, 4, 9, 20, 21, 22, 23, 30, 31, 50],
        executable: (1..=40).collect(),
        not_loaded: false,
        ignored: vec![
            Ignored { line: 12, lines: vec![12], reason: "defensive".into(), risk: Some(Risk { level: "low", rule: "throw" }) },
            Ignored { line: 14, lines: vec![14, 15], reason: "another OS".into(), risk: Some(Risk { level: "high", rule: "external-op" }) },
            Ignored { line: 17, lines: vec![17], reason: "slow".into(), risk: Some(Risk { level: "review", rule: "loop" }) },
        ],
        problems: vec![],
        functions: Counts { total: 8, covered: 5 },
        branches: Counts { total: 10, covered: 6 },
        missed: vec![
            missed(2, "branch", None, Some(("low", "value"))),
            missed(9, "function", Some("save"), Some(("high", "external-op"))),
            missed(20, "branch", None, None),
            missed(30, "function", Some("load"), Some(("review", "call"))),
            missed(3, "branch", None, Some(("high", "external-op"))),
        ],
    }];
    // a file the tests covered whole, and one with lines (but no function or branch) not reached
    let mut coverage = coverage;
    let whole = FileCoverage { file: "/r/src/whole.mts".into(), uncovered: vec![], covered: 40, ignored: vec![], missed: vec![], ..coverage[0].clone() };
    let lines = FileCoverage { file: "/r/src/lines.mts".into(), uncovered: vec![7], covered: 39, ignored: vec![], missed: vec![], ..coverage[0].clone() };
    coverage.extend([whole, lines]);
    let mut run = Run::new(hook, Some(&log));
    run.lint = lint.clone();
    run.coverage = Some(&coverage);
    let v = run.verify();
    let mut summary = v.summary.clone();
    summary.lines = Some(pawtrail::verify::Counts { total: 40, covered: 30 });
    summary.functions = Some(pawtrail::verify::Counts { total: 8, covered: 5 });
    summary.branches = Some(pawtrail::verify::Counts { total: 10, covered: 6 });
    for (lang, tag) in [(Lang::En, "en"), (Lang::Ja, "ja")] {
        let md = markdown(&v.findings, &summary, &v.captures, &v.entries, None, Some(&coverage), Some(&lint), ROOT, lang);
        common::golden_text(&format!("report/report.{tag}.md"), &md);
        let comment = comment_markdown("tool", ROOT, &summary, &v.findings, &v.captures, None, Some(&coverage), lang);
        common::golden_text(&format!("report/comment.{tag}.md"), &comment);
    }
}

/// A process is started by its program's path as given: links are resolved only in the paths of fs operations
#[test]
fn exec_targets_are_kept_as_given() {
    let dir = TempDir::new("pawtrail-exec-");
    std::fs::create_dir(dir.path("real")).unwrap();
    std::os::unix::fs::symlink(dir.path("real"), dir.path("link")).unwrap();
    let prog = dir.path("link/prog");
    // (the temporary directory as {hosttmp}, or under no variable: whatever TMPDIR the machine has)
    let base = pawtrail::util::dirname(&dir.0);
    let target = |hosttmp: &str| {
        let mut run = Run::new(vec![rec(json!({ "kind": "exec", "op": "spawn", "target": prog, "stack": stack(&["s (/r/src/a.mts:30:3)"]) }))], None);
        for (k, v) in run.vars.list.iter_mut() {
            if k == "hosttmp" {
                *v = hosttmp.into();
            }
        }
        run.vars.map.insert("hosttmp".into(), hosttmp.into());
        let v = run.verify();
        v.captures.iter().find(|c| c.kind == "exec").unwrap().calls[0].target.clone()
    };
    assert_eq!(target("/no-such-hosttmp"), prog);
    assert_eq!(target(&base), format!("{{hosttmp}}{}", &prog[base.len()..]));
}

/// The site of a dependency's operation is the innermost frame outside the packages: a callback of the tool's that a
/// package calls back, or the test code that called the package
#[test]
fn a_dependency_called_back_is_judged_at_the_innermost_frame_outside_the_packages() {
    let connect = |frames: &[&str]| {
        let v = check(vec![rec(json!({ "kind": "net", "op": "connect", "target": "1.2.3.4:443", "stack": stack(frames) }))], None);
        let row = v.captures.iter().find(|c| c.kind == "net").unwrap().clone();
        (row.site.unwrap_or_default(), row.pkg.unwrap_or_default(), row.rule.unwrap_or("ok"))
    };
    // the tool's callback (c, at a.mts:20) called back by a package
    assert_eq!(
        connect(&["x (/r/node_modules/undici/x.js:1:1)", "cb (/r/src/a.mts:20:5)", "y (/r/node_modules/undici/y.js:1:1)", "g (/r/src/b.mts:5:1)"]),
        ("src/a.mts#c".into(), "undici".into(), "ok")
    );
    // no frame outside the packages: the runtime's, through the innermost package
    assert_eq!(connect(&["x (/r/node_modules/undici/x.js:1:1)", "y (/r/node_modules/other/y.js:1:1)"]).0, "<runtime>");
    assert_eq!(connect(&["x (/r/node_modules/undici/x.js:1:1)", "y (/r/node_modules/other/y.js:1:1)"]).1, "undici");
    // a test's callback: the test's operation (allow.tests has no net)
    assert_eq!(
        connect(&["x (/r/node_modules/undici/x.js:1:1)", "cb (/r/test/a.test.mts:5:1)", "f (/r/src/b.mts:5:1)", "g (/r/src/a.mts:20:5)"]),
        ("test/a.test.mts".into(), "".into(), "test-not-allowed")
    );
}

/// A finding of the JS hook (a site, no process) is one row for its site and operation, whatever the target: the targets
/// are its examples
#[test]
fn a_hook_finding_is_one_row_for_its_targets() {
    let connect = |target: &str| rec(json!({ "kind": "net", "op": "connect", "target": target, "stack": stack(&["t (/r/test/a.test.mts:5:1)"]) }));
    let v = check(vec![connect("1.2.3.4:443"), connect("5.6.7.8:80")], None);
    let rows: Vec<(&str, Vec<String>, usize)> =
        v.findings.iter().filter(|f| f.rule == "test-not-allowed").map(|f| (f.rule, f.targets.clone(), f.count)).collect();
    assert_eq!(rows, [("test-not-allowed", vec!["1.2.3.4:443".to_string(), "5.6.7.8:80".to_string()], 2)]);
}

/// What strace alone saw in a process with the JS hook is put to the test that was running when the process started
#[test]
fn strace_only_operations_name_the_test_the_process_started_in() {
    let hook = vec![
        rec(json!({ "kind": "start", "pid": 3, "test": "T-start" })),
        rec(json!({ "pid": 3, "op": "writeFile", "target": "/tmp-x/out/a", "test": "t-later", "stack": stack(&["w (/r/src/a.mts:10:3)"]) })),
    ];
    let log = [
        r#"3  execve("/usr/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0"#,
        r#"3  openat(AT_FDCWD</r>, "/tmp-x/hidden", O_WRONLY|O_CREAT, 0666) = 3</tmp-x/hidden>"#,
    ]
    .join("\n");
    let v = check(hook, Some(&log));
    let f = v.findings.iter().find(|f| f.rule == "new").unwrap();
    assert_eq!((f.site.as_deref(), f.tests.as_slice()), (Some("<runtime>"), ["T-start".to_string()].as_slice()));
}

/// A process without the hook is put to the hook's record that started it: of the same program, with the same
/// arguments; else the first record that started that program (not a write to a file of that name, not another program)
#[test]
fn unhooked_processes_are_put_to_the_call_that_started_them() {
    let s = |line: u32| stack(&[&format!("s (/r/src/a.mts:{line}:3)")]);
    let hook = vec![
        rec(json!({ "op": "writeFile", "target": "/tmp-x/out/git", "stack": stack(&["w (/r/src/a.mts:10:3)"]) })),
        rec(json!({ "kind": "exec", "op": "spawn", "target": "/usr/bin/node", "args": [], "stack": s(32) })),
        rec(json!({ "kind": "exec", "op": "spawn", "target": "/usr/bin/git", "args": ["log"], "stack": s(31) })),
        rec(json!({ "kind": "exec", "op": "spawn", "target": "/usr/bin/git", "args": ["status"], "stack": s(30) })),
    ];
    let log = [
        r#"1  execve("/usr/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0"#,
        r#"1  vfork() = 2"#,
        r#"2  execve("/usr/bin/git", ["git", "status"], 0x0 /* 3 vars */) = 0"#,
        r#"2  openat(AT_FDCWD</r>, "/r/.git/a.lock", O_WRONLY|O_CREAT|O_EXCL, 0666) = 3</r/.git/a.lock>"#,
        r#"1  vfork() = 3"#,
        r#"3  execve("/usr/bin/git", ["git", "diff"], 0x0 /* 3 vars */) = 0"#,
        r#"3  openat(AT_FDCWD</r>, "/r/.git/b.lock", O_WRONLY|O_CREAT|O_EXCL, 0666) = 3</r/.git/b.lock>"#,
    ]
    .join("\n");
    let v = check(hook, Some(&log));
    let origins: Vec<(&str, Option<&str>, Option<&str>)> = v
        .findings
        .iter()
        .filter(|f| f.rule == "new" && f.kind.as_deref() == Some("fs.write"))
        .map(|f| (f.targets[0].as_str(), f.pkg.as_deref(), f.origin.as_deref()))
        .collect();
    assert_eq!(origins, [("{root}/.git/a.lock", Some("git"), Some("src/a.mts:30")), ("{root}/.git/b.lock", Some("git"), Some("src/a.mts:31"))]);
}

/// The syscalls behind each hook call: the removals inside an rm -r, the parents a recursive mkdir makes, mkdtemp's
/// random name, a unix socket; each syscall to the earliest call it can be (a write, then the rm -r of its directory);
/// a call that failed without effect (ENOENT) is no operation
#[test]
fn strace_syscalls_are_matched_to_the_calls_behind_them() {
    let w = |kind: &str, op: &str, target: &str, line: u32| {
        rec(json!({ "kind": kind, "op": op, "target": target, "stack": stack(&[&format!("w (/r/src/a.mts:{line}:3)")]) }))
    };
    let hook = vec![
        w("fs.write", "writeFile", "/tmp-x/out/d/f", 10),
        w("fs.write", "rm", "/tmp-x/out/d", 10),
        w("fs.write", "mkdir", "/tmp-x/out/m/n", 10),
        w("fs.write", "mkdtemp", "/tmp-x/out/t-", 10),
        w("net", "connect", "unix:/tmp-x/s", 20),
    ];
    let log = [
        r#"1  execve("/usr/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0"#,
        r#"1  openat(AT_FDCWD</r>, "/tmp-x/out/d/f", O_WRONLY|O_CREAT|O_TRUNC, 0666) = 3</tmp-x/out/d/f>"#,
        r#"1  unlinkat(AT_FDCWD</r>, "/tmp-x/out/d/g", 0) = 0"#,
        r#"1  unlinkat(AT_FDCWD</r>, "/tmp-x/out/d", AT_REMOVEDIR) = 0"#,
        r#"1  mkdir("/tmp-x/out/m", 0777) = 0"#,
        r#"1  mkdir("/tmp-x/out/m/n", 0777) = 0"#,
        r#"1  mkdir("/tmp-x/out/t-Ab12Cd", 0700) = 0"#,
        r#"1  connect(5<socket:[1]>, {sa_family=AF_UNIX, sun_path="/tmp-x/s"}, 11) = 0"#,
        r#"1  openat(AT_FDCWD</r>, "/tmp-x/out/missing", O_WRONLY) = -1 ENOENT (No such file or directory)"#,
    ]
    .join("\n");
    let mut run = Run::new(hook, Some(&log));
    run.snapshot.entries.push(entry("src/a.mts#c", "net", None, "unix:{tmp}/*"));
    let v = run.verify();
    assert!(v.findings.iter().all(|f| !f.fail), "{:?}", v.findings.iter().map(line).collect::<Vec<_>>());
    let mut rows: Vec<(&str, usize, usize)> = v.captures.iter().map(|c| (c.ops[0].as_str(), c.count, c.confirmed)).collect();
    rows.sort();
    assert_eq!(rows, [("connect", 1, 1), ("mkdir", 1, 1), ("mkdtemp", 1, 1), ("rm", 1, 1), ("writeFile", 1, 1)]);
    assert_eq!(v.summary.strace_events, 7, "the ENOENT is not counted");
}

/// A syscall goes to the earliest call it can be: the directory a cp -r made is the cp's, not a later mkdir's of it
/// (whose own syscall failed with EEXIST, no operation)
#[test]
fn strace_a_syscall_goes_to_the_earliest_call() {
    let w = |op: &str, target: &str| rec(json!({ "op": op, "target": target, "stack": stack(&["w (/r/src/a.mts:10:3)"]) }));
    let hook = vec![w("cp", "/tmp-x/out/d"), w("mkdir", "/tmp-x/out/d/x")];
    let log = [
        r#"1  execve("/usr/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0"#,
        r#"1  mkdir("/tmp-x/out/d/x", 0777) = 0"#,
        r#"1  mkdir("/tmp-x/out/d/x", 0777) = -1 EEXIST (File exists)"#,
    ]
    .join("\n");
    let v = check(hook, Some(&log));
    let mut rows: Vec<(&str, usize)> = v.captures.iter().map(|c| (c.ops[0].as_str(), c.confirmed)).collect();
    rows.sort();
    assert_eq!(rows, [("cp", 1), ("mkdir", 0)]);
}

/// The audit's own files (its logs) are not operations of the tool, whoever writes them; a process without the hook is
/// put to the call that started it in every row: a write the sandbox denied, a write the policy ignores, a write an
/// entry explains
#[test]
fn own_files_and_the_origin_of_unhooked_processes() {
    let hook = vec![
        rec(json!({ "op": "appendFile", "target": "/tmp-x/out/.pawtrail/hook/1.jsonl", "stack": stack(&["w (/r/src/b.mts:5:1)"]) })),
        rec(json!({ "kind": "exec", "op": "spawn", "target": "/usr/bin/git", "args": ["status"], "stack": stack(&["s (/r/src/a.mts:30:3)"]) })),
    ];
    let log = [
        r#"1  execve("/usr/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0"#,
        r#"1  openat(AT_FDCWD</r>, "/tmp-x/out/.pawtrail/hook/1.jsonl", O_WRONLY|O_CREAT|O_APPEND, 0666) = 3</tmp-x/out/.pawtrail/hook/1.jsonl>"#,
        r#"1  vfork() = 2"#,
        r#"2  execve("/usr/bin/git", ["git", "status"], 0x0 /* 3 vars */) = 0"#,
        r#"2  openat(AT_FDCWD</r>, "/home/u/.gitconfig.lock", O_WRONLY|O_CREAT, 0666) = -1 EROFS (Read-only file system)"#,
        r#"2  openat(AT_FDCWD</r>, "/dev/null", O_WRONLY) = 3</dev/null>"#,
    ]
    .join("\n");
    let mut run = Run::new(hook.clone(), Some(&log));
    run.own_paths = vec!["/tmp-x/out/.pawtrail".into()];
    let v = run.verify();
    let rows: Vec<(String, Option<&str>)> = v.captures.iter().map(|c| (format!("{} {}", c.rule.unwrap_or("ok"), c.basis), c.origin.as_deref())).collect();
    assert_eq!(
        rows,
        [("sandbox-denied ".to_string(), Some("src/a.mts:30")), ("ok pawtrail.snap".to_string(), None), ("ok ignore".to_string(), Some("src/a.mts:30"))]
    );
    let denied = v.findings.iter().find(|f| f.rule == "sandbox-denied").unwrap();
    assert_eq!(
        (denied.origin.as_deref(), denied.site.as_deref(), denied.at.as_deref(), denied.pkg.as_deref()),
        (Some("src/a.mts:30"), Some("src/a.mts#s"), Some("src/a.mts:30"), Some("git"))
    );
    // explained by an entry of the function that started git, through git
    let log = log.replace("= -1 EROFS (Read-only file system)", "= 3</home/u/.gitconfig.lock>");
    let mut run = Run::new(hook[1..].to_vec(), Some(&log));
    run.snapshot.entries.push(entry("src/a.mts#s", "fs.write", Some("git"), "{home}/**"));
    let v = run.verify();
    let row = v.captures.iter().find(|c| c.kind == "fs.write" && c.basis == "pawtrail.snap").unwrap();
    assert_eq!((row.origin.as_deref(), row.site.as_deref(), row.pkg.as_deref()), (Some("src/a.mts:30"), Some("src/a.mts#s"), Some("git")));
}

/// Tests that failed are a finding with their exit code; what strace alone saw in a process with the hook is the
/// runtime's (<runtime>), explained by an entry like the rest
#[test]
fn failed_tests_and_the_runtime_seen_by_strace_only() {
    let mut run = Run::new(vec![], None);
    run.exit_code = Some(3);
    let v = run.verify();
    let f: Vec<(&str, bool, Option<&str>)> = v.findings.iter().filter(|f| f.fail).map(|f| (f.rule, f.fail, f.detail.as_deref())).collect();
    assert_eq!(f, [("tests-failed", true, Some("exit code 3"))]);
    let mut run = Run::new(vec![], None);
    run.exit_code = Some(0);
    assert!(run.verify().findings.iter().all(|f| !f.fail));
    let log = [
        r#"1  execve("/usr/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0"#,
        r#"1  vfork() = 2"#,
        r#"2  execve("/usr/bin/node", ["node", "worker.mjs"], 0x0 /* 3 vars */) = 0"#,
    ]
    .join("\n");
    let mut run = Run::new(vec![], Some(&log));
    run.snapshot.entries.push(entry("<runtime>", "exec", None, "{node}"));
    let v = run.verify();
    let rows: Vec<(&str, &str, Option<&str>)> = v.captures.iter().map(|c| (c.kind.as_str(), c.basis.as_str(), c.site.as_deref())).collect();
    assert_eq!(rows, [("exec", "pawtrail.snap", Some("<runtime>"))]);
}

/// A floor of any one kind (lines, functions or branches) with no coverage recorded is a failure that says so; a sink in
/// a function with no entry of its kind is "executed but not recorded" when coverage ran its line, else "never reached"
/// (its line not run, or the file never loaded); a function with an entry, or a new operation, has nothing to report
#[test]
fn coverage_floors_without_coverage_and_sinks_without_entries_by_coverage() {
    use pawtrail::coverage::{Counts, FileCoverage};
    for floors in [CoverageMin { branches: Some(50.0), ..Default::default() }, CoverageMin { functions: Some(50.0), ..Default::default() }] {
        let mut run = Run::new(vec![], None);
        run.config.coverage = floors;
        let v = run.verify();
        let f: Vec<&Finding> = v.findings.iter().filter(|f| f.rule == "coverage-missing").collect();
        assert_eq!(f.len(), 1, "{:?}", v.findings);
        assert!(f[0].fail, "a failure");
        assert_eq!(f[0].detail.as_deref(), Some("no coverage was recorded (it is measured for JavaScript and TypeScript sources run by Node)"));
    }
    let file = |uncovered: Vec<usize>, not_loaded: bool| FileCoverage {
        file: "/r/src/b.mts".into(),
        lines: 10,
        covered: 10 - uncovered.len(),
        uncovered,
        executable: (1..=10).collect(),
        not_loaded,
        ignored: vec![],
        problems: vec![],
        functions: Counts { total: 1, covered: 1 },
        branches: Counts { total: 1, covered: 1 },
        missed: vec![],
    };
    let rules = |cov: FileCoverage, hook: Vec<HookRecord>| -> Vec<String> {
        let cov = [cov];
        let mut run = Run::new(hook, None);
        run.exit_code = Some(0);
        run.coverage = Some(&cov);
        run.snapshot.entries.clear();
        // sinks in a.mts#w (an entry below) and b.mts#b (none)
        run.snapshot.entries.push(entry("src/a.mts#w", "fs.write", None, "**"));
        run.lint.sinks.push(Sink { file: "/r/src/b.mts".into(), line: 5, kind: "fs.write", api: "fs.rmSync".into() });
        run.verify()
            .findings
            .iter()
            .filter(|f| !f.fail && f.rule != "not-seen")
            .map(|f| format!("{} {} {}", f.rule, f.site.as_deref().unwrap_or(""), f.at.as_deref().unwrap_or("")))
            .collect()
    };
    assert_eq!(rules(file(vec![], false), vec![]), ["executed-unrecorded src/b.mts#b src/b.mts:5"]);
    assert_eq!(rules(file(vec![5], false), vec![]), ["uncovered src/b.mts#b src/b.mts:5"]);
    assert_eq!(rules(file(vec![], true), vec![]), ["uncovered src/b.mts#b src/b.mts:5"]);
    // the function made the operation, a new one: not reported as a sink too
    let w = rec(json!({ "op": "rm", "target": "/tmp-x/x", "stack": stack(&["b (/r/src/b.mts:5:1)"]) }));
    assert_eq!(rules(file(vec![], false), vec![w]), Vec::<String>::new());
}

/// A dynamic sink (eval, a computed require) is never seen at run time: it is reported only when coverage shows its line
/// did not run
#[test]
fn dynamic_sinks_only_by_coverage() {
    use pawtrail::coverage::{Counts, FileCoverage};
    let file = |uncovered: Vec<usize>| FileCoverage {
        file: "/r/src/a.mts".into(),
        lines: 60,
        covered: 60 - uncovered.len(),
        uncovered,
        executable: (1..=60).collect(),
        not_loaded: false,
        ignored: vec![],
        problems: vec![],
        functions: Counts { total: 1, covered: 1 },
        branches: Counts { total: 1, covered: 1 },
        missed: vec![],
    };
    let at_d = |cov: Option<&[FileCoverage]>| {
        let mut run = Run::new(vec![], None);
        run.exit_code = Some(0);
        run.coverage = cov;
        run.lint.sinks.push(Sink { file: "/r/src/a.mts".into(), line: 50, kind: "dynamic", api: "eval".into() });
        run.verify().findings.iter().filter(|f| f.site.as_deref() == Some("src/a.mts#d")).map(|f| f.rule).collect::<Vec<_>>()
    };
    assert_eq!(at_d(None), Vec::<&str>::new(), "without coverage: unknown");
    assert_eq!(at_d(Some(&[file(vec![])])), Vec::<&str>::new(), "its line ran");
    assert_eq!(at_d(Some(&[file(vec![50])])), ["uncovered"]);
}

/// Each row lists its distinct calls (target, test, arguments) with how often each happened, up to CALLS_LIMIT (the rest
/// only counted), and up to 3 example targets and tests; the arguments are the hook's, masked again
#[test]
fn calls_are_counted_by_target_test_and_arguments() {
    use pawtrail::verify::CALLS_LIMIT;
    let w = |target: &str, test: &str, params: Value| {
        rec(json!({ "op": "writeFile", "target": target, "test": test, "params": params, "stack": stack(&["w (/r/src/a.mts:10:3)"]) }))
    };
    let mut hook = vec![
        w("/tmp-x/out/a", "t1", json!(["utf8", { "mode": 420 }])),
        w("/tmp-x/out/a", "t1", json!(["utf8", { "mode": 420 }])), // the same call again: counted
        w("/tmp-x/out/a", "t2", json!(["utf8", { "mode": 420 }])), // in another test
        w("/tmp-x/out/a", "t1", json!([])),                        // without arguments
        w("/tmp-x/out/a", "t1", json!({ "password": "hunter2" })), // masked again
    ];
    for i in 0..CALLS_LIMIT {
        hook.push(w(&format!("/tmp-x/out/f{i}"), "t3", json!([])));
    }
    hook.push(w("/tmp-x/out/a", "t4", json!([])));
    let v = check(hook, None);
    assert_eq!(v.captures.len(), 1, "one row: the same site, operation and basis");
    let row = &v.captures[0];
    assert_eq!(row.count, 6 + CALLS_LIMIT);
    assert_eq!(row.ops, ["writeFile"], "each operation once");
    let calls: Vec<(&str, Option<&str>, Option<&str>, usize)> =
        row.calls.iter().take(4).map(|c| (c.target.as_str(), c.test.as_deref(), c.params.as_deref(), c.count)).collect();
    assert_eq!(
        calls,
        [
            ("{tmp}/out/a", Some("t1"), Some(r#"writeFile("utf8",{"mode":420})"#), 2),
            ("{tmp}/out/a", Some("t2"), Some(r#"writeFile("utf8",{"mode":420})"#), 1),
            ("{tmp}/out/a", Some("t1"), Some("writeFile()"), 1),
            ("{tmp}/out/a", Some("t1"), Some(r#"writeFile({"password":"<7 characters>"})"#), 1),
        ]
    );
    // 4 distinct calls above, then CALLS_LIMIT - 4 of the files kept: the 4 other files and the call of t4 are counted
    assert_eq!((row.calls.len(), row.calls_omitted), (CALLS_LIMIT, 5));
    assert_eq!(row.targets, ["{tmp}/out/a", "{tmp}/out/f0", "{tmp}/out/f1"]);
    assert_eq!(row.tests, ["t1", "t2", "t3"]);
    let json = serde_json::to_value(row).unwrap();
    assert_eq!(json["callsOmitted"], 5);
    // (and no callsOmitted when nothing is left out)
    let v = check(vec![w("/tmp-x/out/a", "t1", json!([]))], None);
    assert!(serde_json::to_value(&v.captures[0]).unwrap().get("callsOmitted").is_none());
}

/// Paths are shortened with the variables, longest value first, by whole path components only; a one-character value
/// (a home of `/`) shortens nothing
#[test]
fn paths_are_shortened_by_whole_components() {
    let t = |target: &str| rec(json!({ "op": "writeFile", "target": target, "stack": stack(&["t (/r/test/a.test.mts:1:1)"]) }));
    let mut run = Run::new(vec![t("/tmp-x"), t("/tmp-x/a"), t("/tmp-xy/b"), t("/tmp/c"), t("/")], None);
    for (k, v) in run.vars.list.iter_mut() {
        if k == "home" {
            *v = "/".into();
        }
    }
    let v = run.verify();
    let mut targets: Vec<&str> = v.captures.iter().flat_map(|c| c.calls.iter().map(|c| c.target.as_str())).collect();
    targets.sort();
    assert_eq!(targets, ["/", "/tmp-xy/b", "{hosttmp}/c", "{tmp}", "{tmp}/a"]);
}

/// A new operation's entry: the target with the variables put back ({node} too, which the reports' targets leave as
/// they are) and what varies from run to run made `*`, then the tool's own rules
#[test]
fn a_new_operations_entry_is_generalized() {
    let hook = vec![
        rec(json!({ "op": "mkdtemp", "target": "/tmp-x/out-Ab12Cd", "stack": stack(&["w (/r/src/b.mts:5:1)"]) })),
        rec(json!({ "kind": "exec", "op": "spawn", "target": "/usr/bin/node", "stack": stack(&["w (/r/src/b.mts:5:1)"]) })),
        rec(json!({ "kind": "exec", "op": "spawn", "target": "/usr/local/bin/git", "stack": stack(&["w (/r/src/b.mts:5:1)"]) })),
        rec(json!({ "kind": "net", "op": "connect", "target": "127.0.0.1:45678", "stack": stack(&["w (/r/src/b.mts:5:1)"]) })),
        rec(json!({ "op": "writeFile", "target": "/home/u/.cache/tool/k-9f", "stack": stack(&["w (/r/src/b.mts:5:1)"]) })),
    ];
    let mut run = Run::new(hook, None);
    run.config.generalize = vec![(regex::Regex::new(r"/\.cache/tool/[^/]+$").unwrap(), "/.cache/tool/*".into())];
    let v = run.verify();
    let entries: Vec<String> =
        v.findings.iter().filter_map(|f| f.entry.as_ref().filter(|_| f.rule == "new")).map(|e| format!("{} {}", e.kind, e.target)).collect();
    assert_eq!(entries, ["exec git", "exec {node}", "fs.write {home}/.cache/tool/*", "fs.write {tmp}/out-*", "net 127.0.0.1:*"]);
}

/// Only mkdtemp's targets are prefixes of directories with a random part (six letters or digits after the prefix, even
/// when they read like a word): a file written next to another is not one
#[test]
fn only_mkdtemp_makes_a_prefix() {
    let w = |op: &str, target: &str| rec(json!({ "op": op, "target": target, "stack": stack(&["w (/r/src/b.mts:5:1)"]) }));
    let v = check(
        vec![w("mkdtemp", "/tmp-x/run-"), w("writeFile", "/tmp-x/run-abcdef/x"), w("writeFile", "/tmp-x/out/a"), w("writeFile", "/tmp-x/out/abcdefg/c")],
        None,
    );
    let entries: Vec<&str> = v.findings.iter().filter(|f| f.rule == "new").filter_map(|f| f.entry.as_ref()).map(|e| e.target.as_str()).collect();
    assert_eq!(entries, ["{tmp}/out/a", "{tmp}/out/abcdefg/c", "{tmp}/run-", "{tmp}/run-*/x"]);
}

/// A minimum coverage that could not be checked (nothing recorded it) is a failure, not a pass
#[test]
fn a_coverage_minimum_without_coverage_fails() {
    let mut run = Run::new(vec![], None);
    run.config.coverage.lines = Some(100.0);
    let v = run.verify();
    assert!(v.findings.iter().any(|f| f.rule == "coverage-missing" && f.fail), "{:?}", v.findings);
    let v = check(vec![], None);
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
    common::sandbox_usable()
}

/// Runs the audit of a fixture; returns the exit code, report.json and the output
fn audit(name: &str) -> (i32, Value, String) {
    audit_with(name, &[])
}

fn audit_with(name: &str, args: &[&str]) -> (i32, Value, String) {
    let out = TempDir::new("pawtrail-test-");
    let r = Command::new(env!("CARGO_BIN_EXE_pawtrail"))
        .args(["run", &format!("{}/tests/fixtures/{name}", common::root()), "--out", &out.0])
        .args(args)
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
    // What only the run knows: the machine, the programs the tests ran by their hashes; the self-check, every step seen
    let m = &report["manifest"];
    assert!(m["run"]["environment"]["strace"].as_str().is_some_and(|v| v.chars().next().unwrap().is_ascii_digit()), "{m}");
    let node = m["run"]["programs"].as_array().unwrap().iter().find(|p| p["path"] == "{node}").expect("node, by its variable");
    assert_eq!(node["sha256"].as_str(), pawtrail::manifest::sha256_file(node["real"].as_str().unwrap()).as_deref());
    let steps = m["trust"]["selfCheck"].as_array().unwrap();
    assert!(steps.len() >= 10 && steps.iter().all(|s| s[1] == true), "{steps:?}");
    assert_eq!((m["trust"]["atFunction"].as_u64(), m["trust"]["atCommand"].as_u64()), (Some(1), Some(1)), "save, and node --test starting the test file");
    // Run again against that manifest: the same result, by what does not vary (the temporary names differ)
    let saved = TempDir::new("pawtrail-manifest-");
    std::fs::write(saved.path("manifest.json"), m.to_string()).unwrap();
    let (code, _, out) = audit_with("good", &["--manifest", &saved.path("manifest.json")]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("records   (a new run: not compared)") && out.contains("The result is reproduced."), "{out}");
    // and against the manifest of a result that differs
    let mut other = m.clone();
    other["result"]["digest"] = "0".repeat(64).into();
    other["result"]["lines"] = json!(["new src/app.mts#save fs.write {home}/x", "passed false"]);
    std::fs::write(saved.path("other.json"), other.to_string()).unwrap();
    let (code, _, out) = audit_with("good", &["--manifest", &saved.path("other.json")]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("- new src/app.mts#save fs.write {home}/x") && out.contains("+ passed true"), "{out}");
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
            // the snapshot says save writes under only-here/
            "new src/app.mts#save saves into a temporary directory",
            // the home directory and the network: not in the snapshot, and the fetch is one the lint can't see
            "new src/app.mts#sneaky does something sneaky",
            "new src/app.mts#sneaky does something sneaky",
            "not-seen src/app.mts#save",
            "sandbox-denied src/app.mts#sneaky does something sneaky", // EROFS: the home directory is read-only
            "sandbox-denied src/app.mts#sneaky does something sneaky", // ENETUNREACH: no network
        ],
        "{out}"
    );
    let entries: Vec<String> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["rule"] == "new")
        .map(|f| format!("{} {} {}", f["number"], f["entry"]["kind"].as_str().unwrap(), f["entry"]["target"].as_str().unwrap()))
        .collect();
    assert_eq!(entries, ["1 fs.write {tmp}/bad-*/a.txt", "2 fs.write {home}/.pawtrail-fixture-leak", "3 net 192.0.2.1:80"]);
}

/// UDP: sends and connects are judged as operations of the function that made the call; a send outside the network is
/// denied by the sandbox and recorded (sendmsg), connected or not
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
            "new  src/app.mts#ping 192.0.2.9:9",
            "new  src/app.mts#pingConnected 192.0.2.10:9",
            // (no test pings the local service through a connected socket)
            "not-seen  src/app.mts#pingConnected 127.0.0.1:*",
            "sandbox-denied connect src/app.mts#pingConnected 192.0.2.10:9",
            "sandbox-denied sendmsg src/app.mts#ping 192.0.2.9:9",
        ],
        "{out}"
    );
    // The local send is explained by ping's entry, once, and strace saw it
    let local: Vec<(String, u64, u64)> = report["captures"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["targets"][0] == "127.0.0.1:9")
        .map(|c| (c["basis"].as_str().unwrap().to_string(), c["count"].as_u64().unwrap(), c["confirmed"].as_u64().unwrap()))
        .collect();
    assert_eq!(local, [("pawtrail.snap".to_string(), 1, 1)]);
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
    // touch's entry is for the output; touching Node's binary is new, and denied
    assert_eq!(got, ["new src/app.mts#touch", "sandbox-denied src/app.mts#touch"], "{out}");
    let fchmod: Vec<(String, u64)> = report["captures"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["ops"][0] == "fchmod")
        .map(|c| (c["basis"].as_str().unwrap().to_string(), c["confirmed"].as_u64().unwrap()))
        .collect();
    assert_eq!(fchmod, [("pawtrail.snap".to_string(), 1)], "the descriptor's path, and strace saw it");
}

// --- Rust tools: the stacks of strace -k, mapped to source lines ---

use pawtrail::strace::StackEntry;
use pawtrail::symbolize::SourceFrame;

/// A stand-in for the line tables: the offset of a frame stands for a source line, by a table
fn fake_symbols(stack: &[StackEntry]) -> Vec<SourceFrame> {
    let table: &[(u64, &str, i64)] = &[
        (1, "/rustc/abc/library/std/src/fs.rs", 10),
        (2, "/r/src/a.mts", 10), // in w (an entry: fs.write {tmp}/out/**)
        (3, "/r/src/b.rs", 7),   // in b (no entry)
        (4, "/home/u/.cargo/registry/src/index.crates.io-1/ureq-2.9.1/src/lib.rs", 5),
        (5, "/r/src/a.mts", 30),                 // in s (an entry: exec git)
        (6, "/r/test/t.rs", 3),                  // test code (config.tests is ["test"] here)
        (7, "../../deps/uv/src/unix/fs.c", 369), // the line tables of another program (Node's libuv)
        (8, "/build/node/src/node.cc", 10),
        // one address, several functions (inlined; innermost first): a dependency's code inlined into a test, and into
        // the tool's own code
        (9, "/home/u/.cargo/registry/src/index.crates.io-1/ureq-2.9.1/src/lib.rs", 9),
        (9, "/r/test/t.rs", 8),
        (10, "/home/u/.cargo/registry/src/index.crates.io-1/ureq-2.9.1/src/lib.rs", 9),
        (10, "/r/src/b.rs", 7),
        // the tool's own function inlined into a test
        (11, "/r/src/b.rs", 7),
        (11, "/r/test/t.rs", 8),
    ];
    stack.iter().flat_map(|e| table.iter().filter(|t| t.0 == e.offset).map(|t| SourceFrame { file: t.1.into(), line: t.2 })).collect()
}

fn frame(o: u64) -> String {
    format!(" > /r/target/release/tool(f+0x1) [0x{o:x}]")
}

/// A Rust tool's run (no process with the JS hook), its findings in lines
fn rust_run(log: &str) -> Run<'static> {
    let mut run = Run::new(vec![], Some(log));
    run.rust = true;
    run.hooked = false;
    run
}

fn rust_rules(name: &str, log: &str) -> Vec<String> {
    let v = rust_run(log).verify();
    golden(name, &v);
    v.findings.iter().map(line).collect()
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
    let r = rust_rules("rust-other-programs", &log);
    // (the tool is the command itself here: what it started, without a stack, is the command's)
    assert_eq!(r[..2], ["new #1 <command> via tool exec {node}", "new #2 <command> via node fs.write {home}/x"], "{r:?}");
}

/// In an optimized build, the line tables can put a call inside a dependency's code inlined at that address. Inlined
/// into a test, the call is the test's (test code is never inlined into a dependency); inlined into the tool's own code,
/// it is the dependency's
#[test]
fn rust_inlined_dependency_code_in_a_test_is_the_tests() {
    let log = |o: u64| {
        [
            r#"1  execve("/r/target/release/tool", ["tool"], 0x0 /* 3 vars */) = 0"#.to_string(),
            r#"1  openat(AT_FDCWD</r>, "/tmp-x/t", O_WRONLY|O_CREAT, 0666) = 3</tmp-x/t>"#.to_string(),
            frame(1),
            frame(o),
        ]
        .join("\n")
    };
    let fails = |r: Vec<String>| r.into_iter().filter(|l| !l.starts_with("not-seen")).collect::<Vec<_>>();
    assert_eq!(fails(rust_rules("rust-inlined-in-a-test", &log(9))), Vec::<String>::new(), "the test's write, allowed by allow.tests");
    assert_eq!(fails(rust_rules("rust-inlined-in-the-tool", &log(10))), ["new #1 src/b.rs#b via ureq fs.write {tmp}/t"]);
    // the tool's function inlined into a test (past a frame of the standard library): the test's too
    let basis = |log: &str| {
        let v = rust_run(log).verify();
        v.captures.iter().map(|c| (c.basis.clone(), c.site.clone().unwrap_or_default())).collect::<Vec<_>>()
    };
    assert_eq!(basis(&log(11)), [("allow.tests".to_string(), "test/t.rs".to_string())]);
    // a crate's code called by a test (a caller's frame, not inlined): the test's
    let called = [log(1), frame(4), frame(6)].join("\n");
    assert_eq!(basis(&called), [("allow.tests".to_string(), "test/t.rs".to_string())]);
}

/// A Rust stack with no frame of the tool's own code (the standard library, then a crate): the runtime's, through the
/// crate
#[test]
fn rust_stacks_without_the_tools_code_are_the_runtimes() {
    let log = [
        r#"1  execve("/r/target/release/tool", ["tool"], 0x0 /* 3 vars */) = 0"#.to_string(),
        r#"1  openat(AT_FDCWD</r>, "/home/u/x", O_WRONLY|O_CREAT, 0666) = 3</home/u/x>"#.into(),
        frame(1),
        frame(4),
    ]
    .join("\n");
    let v = rust_run(&log).verify();
    assert_eq!(v.findings.iter().filter(|f| f.fail).map(line).collect::<Vec<_>>(), ["new #1 <runtime> via ureq fs.write {home}/x"]);
}

/// Test code in a Rust source file (a #[cfg(test)] module, from the lint): an operation from inside its lines is the
/// test's; from outside them, or from another file's test code, it is the tool's
#[test]
fn rust_test_code_inside_a_source_file() {
    let log = [
        r#"1  execve("/r/target/release/tool", ["tool"], 0x0 /* 3 vars */) = 0"#.to_string(),
        r#"1  openat(AT_FDCWD</r>, "/tmp-x/t", O_WRONLY|O_CREAT, 0666) = 3</tmp-x/t>"#.into(),
        frame(1),
        frame(3),
    ]
    .join("\n");
    let run = |test_code: Vec<(String, usize, usize)>| -> Vec<String> {
        let mut run = rust_run(&log);
        run.lint.test_code = test_code;
        run.verify().captures.iter().map(|c| format!("{} {} {}", c.rule.unwrap_or("ok"), c.basis, c.site.as_deref().unwrap_or(""))).collect()
    };
    assert_eq!(run(vec![("/r/src/b.rs".into(), 5, 9)]), ["ok allow.tests src/b.rs"]);
    assert_eq!(run(vec![("/r/src/b.rs".into(), 8, 9), ("/r/src/other.rs".into(), 1, 100)]), ["new  src/b.rs#b"]);
}

/// A crate's operation is explained by an entry of the tool's function that called it, through that crate; a process
/// started with posix_spawn whose own stack strace could not read is judged where its parent started it (the parent's
/// stack at the spawn); in a process with the JS hook, the hook decides
#[test]
fn rust_crates_and_processes_started_without_a_stack() {
    let run = |entries: Vec<Entry>, log: &str| -> Vec<String> {
        let mut run = rust_run(log);
        run.snapshot.entries = entries;
        run.verify().captures.iter().map(|c| format!("{} {} {}", c.kind, c.rule.unwrap_or("ok"), c.basis)).collect()
    };
    let connect = [
        r#"1  execve("/r/target/release/tool", ["tool"], 0x0 /* 3 vars */) = 0"#.to_string(),
        r#"1  connect(5<socket:[1]>, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("1.2.3.4")}, 16) = 0"#.into(),
        frame(4),
        frame(3),
    ]
    .join("\n");
    assert_eq!(run(vec![entry("src/b.rs#b", "net", Some("ureq"), "*")], &connect), ["net ok pawtrail.snap"]);
    assert_eq!(run(vec![entry("src/b.rs#b", "net", Some("ureq"), "5.6.7.8:*")], &connect), ["net new "]);
    assert_eq!(run(vec![entry("src/b.rs#b", "net", None, "*")], &connect), ["net new "], "not without the crate");
    let spawn = [
        r#"1  execve("/r/target/release/tool", ["tool"], 0x0 /* 3 vars */) = 0"#.to_string(),
        r#"1  rt_sigprocmask(SIG_BLOCK, ~[], [], 8) = 0"#.into(),
        frame(5),
        r#"1  clone3({flags=CLONE_VM|CLONE_VFORK|CLONE_CLEAR_SIGHAND, exit_signal=SIGCHLD, stack=0x1, stack_size=0x9000}, 88 <unfinished ...>"#.into(),
        r#"2  execve("/usr/bin/git", ["git", "status"], 0x0 /* 3 vars */) = 0"#.into(),
        r#"1  <... clone3 resumed>) = 2"#.into(),
    ]
    .join("\n");
    assert_eq!(run(snapshot_of_the_tool().entries, &spawn), ["exec ok pawtrail.snap"]);
    // In a process with the JS hook, the hook decides: an operation it did not record is the runtime's (seen only by
    // strace), even with a stack that leads to the tool's code (an addon built from the repository)
    let log = [
        r#"1  execve("/usr/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0"#.to_string(),
        r#"1  openat(AT_FDCWD</r>, "/tmp-x/b", O_WRONLY|O_CREAT, 0666) = 3</tmp-x/b>"#.into(),
        frame(1),
        frame(3),
    ]
    .join("\n");
    let mut run = rust_run(&log);
    run.hooked = true;
    let v = run.verify();
    assert_eq!(v.findings.iter().filter(|f| f.fail).map(line).collect::<Vec<_>>(), ["new #1 <runtime> fs.write {tmp}/b"]);
}

/// A Rust tool's operations the sandbox denied carry where they came from (the tool's function, the crate); an ignored
/// operation explains no entry; a process the tool started is put to the tool's own line in the spawn's stack, not to
/// the standard library's or a crate's frames above it
#[test]
fn rust_denied_ignored_and_spawned() {
    let log = [
        r#"1  execve("/r/target/release/tool", ["tool"], 0x0 /* 3 vars */) = 0"#.to_string(),
        // denied, from b.rs:7 through ureq
        r#"1  openat(AT_FDCWD</r>, "/home/u/x", O_WRONLY|O_CREAT, 0666) = -1 EROFS (Read-only file system)"#.into(),
        frame(4),
        frame(3),
        // ignored (/dev/**), from w: it explains nothing
        r#"1  openat(AT_FDCWD</r>, "/dev/null", O_WRONLY) = 3</dev/null>"#.into(),
        frame(1),
        frame(2),
        // git started with posix_spawn: the spawn's stack goes through std and ureq to a.mts:30
        r#"1  rt_sigprocmask(SIG_BLOCK, ~[], [], 8) = 0"#.into(),
        frame(1),
        frame(4),
        frame(5),
        r#"1  clone3({flags=CLONE_VM|CLONE_VFORK|CLONE_CLEAR_SIGHAND, exit_signal=SIGCHLD, stack=0x1, stack_size=0x9000}, 88 <unfinished ...>"#.into(),
        r#"2  execve("/usr/bin/git", ["git", "status"], 0x0 /* 3 vars */) = 0"#.into(),
        r#"1  <... clone3 resumed>) = 2"#.into(),
        r#"2  openat(AT_FDCWD</r>, "/r/.git/index.lock", O_WRONLY|O_CREAT|O_EXCL, 0666) = 3</r/.git/index.lock>"#.into(),
    ]
    .join("\n");
    let v = rust_run(&log).verify();
    let denied = v.captures.iter().find(|c| c.rule == Some("sandbox-denied")).unwrap();
    assert_eq!((denied.site.as_deref(), denied.pkg.as_deref(), denied.at.as_deref()), (Some("src/b.rs#b"), Some("ureq"), Some("src/b.rs:7")));
    // the finding too, in the reports' failures
    let denied = v.findings.iter().find(|f| f.rule == "sandbox-denied").unwrap();
    assert_eq!((denied.site.as_deref(), denied.pkg.as_deref()), (Some("src/b.rs#b"), Some("ureq")));
    let git = v.findings.iter().find(|f| f.rule == "new" && f.kind.as_deref() == Some("fs.write")).unwrap();
    assert_eq!((git.site.as_deref(), git.pkg.as_deref(), git.origin.as_deref()), (Some("src/a.mts#s"), Some("git"), Some("src/a.mts:30")));
    assert!(v.findings.iter().any(|f| f.rule == "not-seen" && f.site.as_deref() == Some("src/a.mts#w")), "the ignored write explains nothing");
}

/// A process without the hook that no code of the tool started directly is put to the code that started the process
/// that started it, up the tree (a test starts bwrap, bwrap starts the process that makes the mount points), with the
/// program that made the syscall, as it was then, in `via`
#[test]
fn processes_are_put_to_the_code_that_started_them_up_the_tree() {
    let log = |starter: u64| {
        [
            r#"1  execve("/r/target/release/tool", ["tool"], 0x0 /* 3 vars */) = 0"#.to_string(),
            r#"1  rt_sigprocmask(SIG_BLOCK, ~[], [], 8) = 0"#.into(),
            frame(starter),
            r#"1  clone3({flags=CLONE_VM|CLONE_VFORK, exit_signal=SIGCHLD, stack=0x1, stack_size=0x9000}, 88) = 2"#.into(),
            r#"2  execve("/usr/bin/bwrap", ["bwrap", "true"], 0x0 /* 3 vars */) = 0"#.into(),
            r#"2  clone(child_stack=NULL, flags=SIGCHLD) = 3"#.into(),
            r#"3  mkdir("/tmp/newroot", 0755) = 0"#.into(),
            r#"3  execve("/usr/bin/true", ["true"], 0x0 /* 3 vars */) = 0"#.into(),
        ]
        .join("\n")
    };
    let run = |starter: u64| -> Vec<String> {
        let mut run = rust_run(&log(starter));
        run.snapshot.entries.clear();
        run.verify()
            .captures
            .iter()
            .filter(|c| c.kind == "fs.write")
            .map(|c| format!("{} {} via {}", c.rule.unwrap_or("ok"), c.site.as_deref().unwrap_or(""), c.pkg.as_deref().unwrap_or("-")))
            .collect()
    };
    // started by a test: the test's (allow.tests here has {tmp} only)
    assert_eq!(run(6), ["test-not-allowed test/t.rs via -"]);
    // started by the tool's s: the tool's, through bwrap (the process ran bwrap when it made the directory, true after)
    assert_eq!(run(5), ["new src/a.mts#s via bwrap"]);
}

#[test]
fn rust_stacks_decide_like_the_js_hook() {
    let log = [
        r#"1  execve("/r/target/release/tool", ["tool"], 0x0 /* 3 vars */) = 0"#.to_string(),
        // explained by w's entry
        r#"1  openat(AT_FDCWD</r>, "/tmp-x/out/a", O_WRONLY|O_CREAT, 0666) = 3</tmp-x/out/a>"#.into(),
        frame(1),
        frame(2),
        // from b, which has no entry
        r#"1  openat(AT_FDCWD</r>, "/tmp-x/b", O_WRONLY|O_CREAT, 0666) = 3</tmp-x/b>"#.into(),
        frame(1),
        frame(3),
        // a crate called from b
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
        // a process without line tables (or not Rust): put to the code that started it, through the program
        r#"2  openat(AT_FDCWD</r>, "/r/.git/index.lock", O_WRONLY|O_CREAT|O_EXCL, 0666) = 3</r/.git/index.lock>"#.into(),
        " > /usr/bin/git(main+0x1) [0x99]".into(),
    ]
    .join("\n");
    assert_eq!(
        rust_rules("rust-stacks", &log),
        [
            "new #1 src/a.mts#s via git fs.write {root}/.git/index.lock <- src/a.mts:30",
            "new #2 src/b.rs#b fs.write {tmp}/b",
            "new #3 src/b.rs#b via ureq net 1.2.3.4:443",
            "not-seen #4 src/a.mts#c via undici",
        ]
    );
}

#[test]
fn a_stack_strace_could_not_follow_is_counted() {
    let log = [
        r#"1  execve("/r/target/release/tool", ["tool"], 0x0 /* 3 vars */) = 0"#,
        r#"1  openat(AT_FDCWD</r>, "/tmp-x/out/a", O_WRONLY|O_CREAT, 0666) = 3</tmp-x/out/a>"#,
        " > /usr/lib/x86_64-linux-gnu/libc.so.6(__open64+0x55) [0x11b445]",
        " > /r/target/release/tool(std::fs::write::inner+0xb8) [0x99]",
        " > unexpected_backtracing_error [0xb000007ffeed9020]",
    ]
    .join("\n");
    assert!(parse_strace(&log, ROOT).events[0].stack_cut);
    let v = rust_run(&log).verify();
    assert_eq!(v.summary.cut_stacks, 1);
    golden("rust-cut-stack", &v);
    let md = pawtrail::report::markdown(&v.findings, &v.summary, &v.captures, &v.entries, None, None, None, ROOT, pawtrail::lang::Lang::En);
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
        // explained by w's entry
        rec(json!({ "op": "writeFile", "target": "/tmp-x/out/a", "stack": own(10) })),
        // ignored by the policy
        rec(json!({ "op": "writeFile", "target": "/dev/null", "stack": own(40) })),
        // a connection inside fetch: judged by the fetch call
        rec(json!({ "kind": "net", "op": "connect", "target": "1.2.3.4:443", "stack": runtime, "via": { "op": "fetch", "stack": own(20) } })),
        // runtime frames only, below an earlier write: its follow-up
        rec(json!({ "op": "mkdir", "target": "/tmp-x/out/d", "stack": own(10) })),
        rec(json!({ "op": "unlink", "target": "/tmp-x/out/d/x", "stack": runtime })),
        // runtime frames only: the runtime's, explained by an entry of <runtime>
        rec(json!({ "kind": "exec", "op": "spawn", "target": "/usr/bin/node", "stack": runtime })),
        // a dependency, called from c
        rec(
            json!({ "kind": "net", "op": "connect", "target": "5.6.7.8:443", "stack": stack(&["c (/r/node_modules/undici/x.js:1:1)", "f (/r/src/a.mts:20:5)"]) }),
        ),
        // the test code
        rec(json!({ "op": "writeFile", "target": "/tmp-x/t", "stack": stack(&["t (/r/test/a.test.mts:3:1)"]) })),
    ];
    let mut run = Run::new(hook, None);
    run.snapshot.entries.push(entry("<runtime>", "exec", None, "{node}"));
    let v = run.verify();
    golden("every-basis", &v);
    assert!(!v.findings.iter().any(|f| f.fail), "{:?}", v.findings);
    let mut bases: Vec<&str> = v.captures.iter().map(|c| c.basis.as_str()).collect();
    bases.sort();
    bases.dedup();
    assert_eq!(
        bases,
        ["a connection inside fetch (judged by that call)", "allow.tests", "follow-up of an earlier operation (rm -r, ...)", "ignore", "pawtrail.snap"]
    );
    let ja: Vec<String> = bases.iter().map(|b| basis_text(b, Lang::Ja)).collect();
    assert_eq!(ja, ["fetch の中の接続(fetch の呼び出しで判定)", "allow.tests", "前の操作の続き(rm -r など)", "ignore", "pawtrail.snap"]);
    assert_eq!(basis_text("pawtrail.snap", Lang::En), "pawtrail.snap");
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
        let mut run = Run::new(vec![], None);
        run.config.coverage = CoverageMin { lines: Some(lines), functions: Some(functions), branches: Some(branches) };
        run.exit_code = Some(0);
        run.coverage = Some(cov);
        let v = run.verify();
        v.findings
            .iter()
            .filter(|f| f.fail)
            .map(|f| format!("{}{} {}", f.rule, f.site.as_deref().map(|s| format!(" @{s}")).unwrap_or_default(), f.detail.as_deref().unwrap_or("")))
            .collect()
    };
    assert_eq!(
        run(90.0, 80.0, 60.0, &[file(vec![])]),
        ["coverage-below functions 75.0% < 80%", "coverage-below branches 50.0% < 60%", "coverage-below lines 80.0% < 90%"]
    );
    assert!(run(80.0, 75.0, 50.0, &[file(vec![])]).is_empty());
    let bad = Problem { line: 7, message: "coverage: ignore needs a reason (after \" -- \")".into() };
    assert_eq!(run(0.0, 0.0, 0.0, &[file(vec![bad])]), ["coverage-ignore-invalid @src/a.mts:7 coverage: ignore needs a reason (after \" -- \")"]);
}

/// Two missing records are two findings, each with what is missing
#[test]
fn each_missing_record_is_a_finding_of_its_own() {
    let mut run = Run::new(vec![], None);
    run.hooked = false;
    run.missing = vec!["exit-code: missing".into(), "strace.log: missing".into()];
    let v = run.verify();
    golden("records-missing", &v);
    let missing: Vec<&str> = v.findings.iter().filter(|f| f.rule == "records-missing").filter_map(|f| f.detail.as_deref()).collect();
    assert_eq!(missing, ["exit-code: missing", "strace.log: missing"]);
}
