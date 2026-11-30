//! Property-based tests. The helpers in util.rs exist to behave exactly like the Node.js functions the reports were first
//! written with, so the strongest property is Node.js itself: thousands of generated inputs, one Node process, the same
//! answers. Without Node the differential tests skip themselves; the other properties need nothing.

mod common;

use pawtrail::util;
use proptest::prelude::*;
use proptest::strategy::ValueTree;
use proptest::test_runner::TestRunner;
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

/// Paths made of the segments that matter: empty, ".", "..", names with dots and spaces; absolute or not, with a trailing
/// slash or not, with doubled slashes
fn path() -> impl Strategy<Value = String> {
    let seg = prop::sample::select(vec!["", ".", "..", "...", "a", "b", "c.d", ".e", " f", "g "]);
    (any::<bool>(), prop::collection::vec(seg, 0..7), any::<bool>()).prop_map(|(abs, segs, trail)| {
        let mut s = if abs { "/".to_string() } else { String::new() };
        s += &segs.join("/");
        if trail {
            s.push('/');
        }
        s
    })
}

/// Strings where UTF-16 and UTF-8 order differ, and JavaScript's white space
fn js_string() -> impl Strategy<Value = String> {
    let c = prop::sample::select(vec!['a', 'B', ' ', '\t', '\u{a0}', '\u{2028}', '\u{3000}', '\u{feff}', 'é', '\u{ffff}', '\u{10000}', '😀', '\u{1680}']);
    prop::collection::vec(c, 0..6).prop_map(|v| v.into_iter().collect())
}

/// Numbers around the roundings of toFixed(1): halves, binary fractions that are not what they print, negatives, zero
fn number() -> impl Strategy<Value = f64> {
    prop_oneof![
        (-2000i64..2000).prop_map(|n| n as f64 / 100.0),
        (-200i64..200).prop_map(|n| n as f64 / 40.0),
        (0.0f64..100.0),
        Just(-0.0),
        Just(0.05),
        Just(1.25),
        Just(99.95),
    ]
}

/// Absolute paths with what URLs escape: spaces, %, #, ?, non-ASCII, backslashes, new lines. Node turns them into the
/// file: URLs that V8's coverage holds (pathToFileURL)
fn url_path() -> impl Strategy<Value = String> {
    let part = prop::sample::select(vec!["a", "b c", "100%", "%41", "x#y", "q?r", "日本", "😀", "a\\b", "n\nl", "+&=;", "[]", "~"]);
    prop::collection::vec(part, 1..5).prop_map(|parts| format!("/{}", parts.join("/")))
}

/// The number of cases of a property; PAWTRAIL_PROPTEST_CASES sets a smaller (or larger) one, e.g. for mutation testing
fn cases(default: u32) -> u32 {
    std::env::var("PAWTRAIL_PROPTEST_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn sample<S: Strategy>(s: S, n: usize) -> Vec<S::Value> {
    let mut runner = TestRunner::deterministic();
    (0..n).map(|_| s.new_tree(&mut runner).unwrap().current()).collect()
}

/// Runs `script` in Node with `input` on stdin (JSON) and returns its JSON output; None without Node
fn node(script: &str, input: &Value) -> Option<Value> {
    let mut child = Command::new("node").args(["-e", script]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().ok()?;
    child.stdin.take().unwrap().write_all(input.to_string().as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "node failed");
    Some(serde_json::from_slice(&out.stdout).unwrap())
}

const NODE_PATHS: &str = r#"
const path = require('node:path').posix;
const { fileURLToPath } = require('node:url');
const input = JSON.parse(require('node:fs').readFileSync(0, 'utf8'));
const tryOr = (f) => { try { return f(); } catch { return null; } };
const cmp = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
process.stdout.write(JSON.stringify({
  paths: input.paths.map(([a, b]) => [path.normalize(a), path.join(a, b), path.resolve(a, b), path.relative(a, b), path.dirname(a), path.basename(a)]),
  numbers: input.numbers.map((x) => x.toFixed(1)),
  urls: input.urls.map((p) => { const href = require('node:url').pathToFileURL(p).href; return [href, tryOr(() => fileURLToPath(href))]; }),
  strings: input.strings.map(([a, b]) => [cmp(a, b), a.trim()]),
}));
"#;

#[test]
fn util_behaves_like_node() {
    let paths: Vec<(String, String)> = sample((path(), path()), cases(3000) as usize);
    let numbers: Vec<f64> = sample(number(), cases(2000) as usize);
    let urls: Vec<String> = sample(url_path(), cases(2000) as usize);
    let strings: Vec<(String, String)> = sample((js_string(), js_string()), cases(2000) as usize);
    let input = json!({ "paths": paths, "numbers": numbers, "urls": urls, "strings": strings });
    let Some(want) = node(NODE_PATHS, &input) else {
        eprintln!("skipped: needs node");
        return;
    };
    let mut bad = vec![];
    for ((a, b), w) in paths.iter().zip(want["paths"].as_array().unwrap()) {
        let got = json!([util::normalize(a), util::join(&[a, b]), util::resolve(&[a, b]), util::relative(a, b), util::dirname(a), util::basename(a)]);
        if &got != w {
            bad.push(format!("paths {a:?} {b:?}: got {got}, node {w}"));
        }
    }
    for (x, w) in numbers.iter().zip(want["numbers"].as_array().unwrap()) {
        if util::to_fixed1(*x) != w.as_str().unwrap() {
            bad.push(format!("toFixed({x:?}): got {}, node {w}", util::to_fixed1(*x)));
        }
    }
    for (p, w) in urls.iter().zip(want["urls"].as_array().unwrap()) {
        let href = w[0].as_str().unwrap();
        let got = util::file_url_to_path(href);
        if got.as_deref() != w[1].as_str() || got.as_deref() != Some(p.as_str()) {
            bad.push(format!("fileURLToPath({href:?}) of {p:?}: got {got:?}, node {}", w[1]));
        }
    }
    for ((a, b), w) in strings.iter().zip(want["strings"].as_array().unwrap()) {
        let ord = util::js_cmp(a, b) as i8;
        if json!([ord, util::js_trim(a)]) != *w {
            bad.push(format!("strings {a:?} {b:?}: got [{ord}, {:?}], node {w}", util::js_trim(a)));
        }
    }
    bad.sort();
    bad.dedup();
    assert!(bad.is_empty(), "{} differences, e.g.:\n{:?}", bad.len(), &bad[..bad.len().min(15)]);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: cases(2000), ..ProptestConfig::default() })]

    /// Normalizing twice is normalizing once; resolve is always absolute and normalized
    #[test]
    fn paths_normalize_is_idempotent_and_resolve_absolute(a in path(), b in path()) {
        let n = util::normalize(&a);
        prop_assert_eq!(util::normalize(&n), n.clone());
        let r = util::resolve(&[&a, &b]);
        prop_assert!(r.starts_with('/'));
        prop_assert_eq!(util::normalize(&r), r);
    }

    /// Going from one absolute path to another by the relative path lands on the other
    #[test]
    fn paths_relative_leads_back(a in path(), b in path()) {
        let (from, to) = (util::resolve(&["/r", &a]), util::resolve(&["/r", &b]));
        let rel = util::relative(&from, &to);
        prop_assert_eq!(util::resolve(&[&from, &rel]), to);
    }

    /// dirname and basename put back together give the path (for a normalized absolute path other than "/")
    #[test]
    fn paths_dirname_and_basename_recombine(a in path()) {
        let p = util::resolve(&["/r", &a]);
        prop_assume!(p != "/");
        prop_assert_eq!(util::join(&[&util::dirname(&p), &util::basename(&p)]), p);
    }
}

// --- verify: random runs from a small, rich universe of hook records and syscalls ---

mod run {
    use pawtrail::config::{Allow, Config, CoverageMin, Policy};
    use pawtrail::lint::{Annotation, LintResult, Sink};
    use pawtrail::snapshot::{Entry, Snapshot};
    use pawtrail::strace::parse_strace;
    use pawtrail::verify::{verify, HookRecord, VarList, Verified, VerifyInput};
    use proptest::prelude::*;
    use serde_json::{json, Value};

    pub const ROOT: &str = "/r";
    /// A secret that some calls carry in their arguments; no report may hold it
    pub const SECRET: &str = "SEKRET-7f3a9c";

    fn allow(pairs: &[(&str, &[&str])]) -> Allow {
        pairs.iter().map(|(k, p)| (k.to_string(), p.iter().map(|s| s.to_string()).collect())).collect()
    }

    pub fn config(ignore_all: bool) -> Config {
        let all: &[(&str, &[&str])] = &[("fs.write", &["**"]), ("net", &["*"]), ("exec", &["**"]), ("worker", &["**"]), ("addon", &["**"])];
        Config {
            root: ROOT.into(),
            sources: vec!["src".into()],
            tests: vec!["test".into()],
            command: vec!["true".into()],
            env: vec![],
            writable: vec![],
            vars: vec![],
            allow: Policy { tests: allow(&[("fs.write", &["{tmp}/**"])]) },
            ignore: if ignore_all { allow(all) } else { allow(&[("fs.write", &["/dev/**"])]) },
            coverage: CoverageMin::default(),
            generalize: vec![],
        }
    }

    pub fn vars() -> VarList {
        let list: Vec<(String, String)> = [
            ("tmp", "/tmp-x"),
            ("cwd", ROOT),
            ("root", ROOT),
            ("home", "/home/u"),
            ("node", "/usr/bin/node"),
            ("hosttmp", "/tmp"),
            ("coverage", "/o/coverage"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        VarList { map: list.iter().cloned().collect(), list }
    }

    pub fn lint() -> LintResult {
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
            sinks: vec![
                Sink { file: file.clone(), line: 10, kind: "fs.write", api: "fs.writeFileSync".into() },
                Sink { file: file.clone(), line: 20, kind: "net", api: "net.connect".into() },
                Sink { file: file.clone(), line: 30, kind: "exec", api: "child_process.spawn".into() },
                Sink { file: file.clone(), line: 40, kind: "dynamic", api: "eval".into() },
            ],
            annotations: vec![ann(9, "fs.write", "{tmp}/out/**"), ann(19, "net", "127.0.0.1:*"), ann(29, "exec", "git"), ann(39, "dynamic", "")],
            issues: vec![],
            test_code: vec![],
        }
    }

    const STACKS: [&str; 8] = [
        "    at w (/r/src/a.mts:10:3)",
        "    at c (/r/src/a.mts:20:5)",
        "    at s (/r/src/a.mts:30:3)",
        "    at u (/r/src/b.mts:5:1)",
        "    at t (/r/test/a.test.mts:3:1)",
        "    at c (/r/node_modules/undici/x.js:1:1)\n    at f (/r/src/a.mts:20:5)",
        "    at c (/r/node_modules/evil/x.js:1:1)\n    at f (/r/src/c.mts:1:1)",
        "    at x (node:internal/x:1:1)",
    ];
    const FS_TARGETS: [&str; 7] = ["/tmp-x/out/a", "/tmp-x/out/d", "/tmp-x/out/d/x", "/tmp-x/t", "/home/u/x", "/dev/null", "/r/z"];
    const NET_TARGETS: [&str; 5] = ["1.2.3.4:443", "127.0.0.1:9", "localhost:9", "unix:/run/s", "example.com:443"];
    const EXEC_TARGETS: [&str; 3] = ["/usr/bin/git", "/usr/bin/node", "/bin/sh"];

    /// A hook record (pid 1, the process with the hook)
    pub fn record() -> impl Strategy<Value = Value> {
        let fs = (prop::sample::select(vec!["writeFile", "mkdir", "mkdtemp", "rm", "unlink", "rename"]), prop::sample::select(FS_TARGETS.to_vec()))
            .prop_map(|(op, t)| json!({ "kind": "fs.write", "op": op, "target": t }));
        let net = (prop::sample::select(vec!["connect", "fetch", "dgram.send"]), prop::sample::select(NET_TARGETS.to_vec()), any::<bool>()).prop_map(
            |(op, t, via)| {
                let mut r = json!({ "kind": "net", "op": op, "target": t });
                if via {
                    r["via"] = json!({ "op": "fetch", "stack": STACKS[1] });
                }
                r
            },
        );
        let exec = (prop::sample::select(EXEC_TARGETS.to_vec()), any::<bool>()).prop_map(|(t, secret)| {
            let args = if secret { vec!["--password".to_string(), SECRET.to_string()] } else { vec!["status".to_string()] };
            json!({ "kind": "exec", "op": "spawn", "target": t, "args": args, "params": [t, args] })
        });
        (prop_oneof![fs, net, exec], prop::sample::select(STACKS.to_vec()), prop::option::of(prop::sample::select(vec!["t1", "t2"]))).prop_map(
            |(mut r, stack, test)| {
                r["pid"] = json!(1);
                r["stack"] = json!(stack);
                if let Some(t) = test {
                    r["test"] = json!(t);
                }
                r
            },
        )
    }

    /// A syscall line, of the process with the hook (1) or of its child without it (2)
    pub fn syscall() -> impl Strategy<Value = String> {
        let fs = (prop::sample::select(FS_TARGETS.to_vec()), 0..4u8, any::<bool>()).prop_map(|(t, how, denied)| {
            let ret = if denied { " = -1 EROFS (Read-only file system)".to_string() } else { format!(" = 3<{t}>") };
            match how {
                0 => format!(r#"openat(AT_FDCWD</r>, "{t}", O_WRONLY|O_CREAT, 0666){ret}"#),
                1 => format!(r#"mkdir("{t}", 0777){}"#, if denied { " = -1 EROFS (Read-only file system)" } else { " = 0" }),
                2 => format!(r#"unlink("{t}"){}"#, if denied { " = -1 EACCES (Permission denied)" } else { " = 0" }),
                _ => format!(r#"rename("/tmp-x/q", "{t}") = 0"#),
            }
        });
        let net = (prop::sample::select(vec![("1.2.3.4", 443), ("127.0.0.1", 9), ("93.184.216.34", 443)]), any::<bool>(), any::<bool>()).prop_map(
            |((h, p), denied, udp)| {
                let ret = if denied { " = -1 ENETUNREACH (Network is unreachable)" } else { " = 0" };
                let addr = format!(r#"{{sa_family=AF_INET, sin_port=htons({p}), sin_addr=inet_addr("{h}")}}"#);
                if udp {
                    format!(r#"sendmsg(9<socket:[3]>, {{msg_name={addr}, msg_namelen=16, msg_iov=[{{iov_base="x", iov_len=1}}], msg_iovlen=1, msg_controllen=0, msg_flags=0}}, 0){ret}"#)
                } else {
                    format!("connect(5<socket:[1]>, {addr}, 16){ret}")
                }
            },
        );
        let unix = Just(r#"connect(6<socket:[2]>, {sa_family=AF_UNIX, sun_path="/run/s"}, 110) = 0"#.to_string());
        (prop_oneof![fs, net, unix], prop::sample::select(vec![1, 1, 2])).prop_map(|(l, pid)| format!("{pid}  {l}"))
    }

    pub fn strace_log(lines: &[String], child_exec: Option<(&str, bool)>) -> String {
        let mut log = vec![r#"1  execve("/usr/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0"#.to_string(), "1  vfork() = 2".to_string()];
        if let Some((exe, secret)) = child_exec {
            let base = exe.rsplit('/').next().unwrap();
            let arg = if secret { format!(r#""--password", "{SECRET}""#) } else { r#""status""#.to_string() };
            log.push(format!(r#"2  execve("{exe}", ["{base}", {arg}], 0x0 /* 3 vars */) = 0"#));
        }
        log.extend(lines.iter().cloned());
        log.join("\n")
    }

    /// What the tool does, as accepted (the sources do not exist: every line is outside a function, `<module>`)
    pub fn snapshot() -> Snapshot {
        let e = |site: &str, kind: &str, via: Option<&str>, target: &str| Entry {
            site: site.into(),
            kind: kind.into(),
            via: via.map(String::from),
            target: target.into(),
            reason: None,
        };
        Snapshot {
            entries: vec![
                e("src/a.mts#<module>", "fs.write", None, "{tmp}/out/**"),
                e("src/a.mts#<module>", "net", None, "127.0.0.1:*"),
                e("src/a.mts#<module>", "net", Some("undici"), "*"),
                e("src/a.mts#<module>", "exec", None, "git"),
                e("<runtime>", "exec", None, "{node}"),
            ],
        }
    }

    pub fn check(config: &Config, records: &[Value], log: &str, exit_code: Option<i64>, missing: &[String]) -> Verified {
        check_with(config, &snapshot(), records, log, exit_code, missing)
    }

    pub fn check_with(config: &Config, snapshot: &Snapshot, records: &[Value], log: &str, exit_code: Option<i64>, missing: &[String]) -> Verified {
        let (lint, vars) = (lint(), vars());
        let mut hook: Vec<HookRecord> = vec![serde_json::from_value(json!({ "seq": 0, "pid": 1, "kind": "start" })).unwrap()];
        for (i, r) in records.iter().enumerate() {
            let mut r = r.clone();
            r["seq"] = json!(i + 1);
            hook.push(serde_json::from_value(r).unwrap());
        }
        verify(&VerifyInput {
            config,
            lint: &lint,
            snapshot,
            hook,
            strace: Some(parse_strace(log, ROOT)),
            vars: &vars,
            own_paths: vec!["/o/hook".into()],
            exit_code,
            coverage: None,
            missing: missing.to_vec(),
            symbolize: None,
            sites: None,
        })
        .unwrap()
    }
}

/// The rules about one operation (the others are about the run as a whole)
const OPERATION_RULES: [&str; 3] = ["new", "test-not-allowed", "sandbox-denied"];

proptest! {
    #![proptest_config(ProptestConfig { cases: cases(3000), ..ProptestConfig::default() })]

    /// For any run: verify does not fail; it gives the same result twice; every failing operation shows up in the list of
    /// captures with the same count; ignoring everything leaves no failing operation; no secret reaches the reports; and
    /// once every new operation's entry is accepted, no operation is new (an entry explains the targets it was made from)
    #[test]
    fn verify_invariants(
        records in prop::collection::vec(run::record(), 0..12),
        lines in prop::collection::vec(run::syscall(), 0..12),
        child in prop::option::of((prop::sample::select(vec!["/usr/bin/git", "/usr/bin/node", "/bin/sh"]), any::<bool>())),
        exit_code in prop::option::of(0i64..3),
        missing in prop::collection::vec(prop::sample::select(vec!["exit-code: missing".to_string(), "strace.log: missing".to_string()]), 0..3),
    ) {
        let log = run::strace_log(&lines, child);
        let v = run::check(&run::config(false), &records, &log, exit_code, &missing);
        let again = run::check(&run::config(false), &records, &log, exit_code, &missing);
        let json = |v: &pawtrail::verify::Verified| serde_json::json!({ "f": v.findings, "c": v.captures, "s": v.summary }).to_string();
        prop_assert_eq!(json(&v), json(&again));

        for rule in OPERATION_RULES {
            let found: usize = v.findings.iter().filter(|f| f.rule == rule).map(|f| f.count).sum();
            let captured: usize = v.captures.iter().filter(|c| c.rule == Some(rule)).map(|c| c.count).sum();
            prop_assert_eq!(found, captured, "{}", rule);
        }
        prop_assert!(v.findings.iter().all(|f| f.fail || ["uncovered", "executed-unrecorded", "not-seen"].contains(&f.rule)));
        // the numbers: 1, 2, ... over the new operations, then the entries not seen
        let numbers: Vec<usize> = v.findings.iter().filter_map(|f| f.number).collect();
        prop_assert_eq!(numbers, (1..=v.findings.iter().filter(|f| f.entry.is_some()).count()).collect::<Vec<_>>());
        let mut accepted = run::snapshot();
        accepted.entries.extend(v.findings.iter().filter(|f| f.rule == "new").map(|f| f.entry.clone().unwrap()));
        let after = run::check_with(&run::config(false), &accepted, &records, &log, exit_code, &missing);
        let still: Vec<String> = after.findings.iter().filter(|f| f.rule == "new").map(|f| format!("{:?} {:?}", f.entry, f.targets)).collect();
        prop_assert!(still.is_empty(), "new after accepting: {:?}", still);
        prop_assert!(!json(&v).contains(run::SECRET), "a secret in the reports");

        let ignored = run::check(&run::config(true), &records, &log, exit_code, &missing);
        let left: Vec<&str> = ignored.findings.iter().filter(|f| OPERATION_RULES.contains(&f.rule)).map(|f| f.rule).collect();
        prop_assert!(left.is_empty(), "ignored, yet {:?}", left);
        // the failures about the run as a whole do not depend on the operations
        let whole = |v: &pawtrail::verify::Verified| -> Vec<String> {
            v.findings.iter().filter(|f| ["records-missing", "tests-failed"].contains(&f.rule)).map(|f| format!("{} {:?}", f.rule, f.detail)).collect()
        };
        prop_assert_eq!(whole(&v), whole(&ignored));
    }
}

// --- patterns: against a model written separately, segment by segment ---

/// The documented meaning: `*` is any text within one path segment, `?` one character of it, `**` as a whole segment any
/// number of segments (none included), so `dir/**` matches `dir` itself
fn glob_model(pattern: &[&str], target: &[&str]) -> bool {
    fn seg(p: &[char], t: &[char]) -> bool {
        match (p.first(), t.first()) {
            (None, None) => true,
            (Some('*'), _) => seg(&p[1..], t) || (!t.is_empty() && seg(p, &t[1..])),
            (Some('?'), Some(_)) => seg(&p[1..], &t[1..]),
            (Some(a), Some(b)) if a == b => seg(&p[1..], &t[1..]),
            _ => false,
        }
    }
    match (pattern.first(), target.first()) {
        (None, None) => true,
        (Some(&"**"), _) => glob_model(&pattern[1..], target) || (!target.is_empty() && glob_model(pattern, &target[1..])),
        (Some(p), Some(t)) => seg(&p.chars().collect::<Vec<_>>(), &t.chars().collect::<Vec<_>>()) && glob_model(&pattern[1..], &target[1..]),
        _ => false,
    }
}

fn glob_segments() -> impl Strategy<Value = Vec<&'static str>> {
    prop::collection::vec(prop::sample::select(vec!["a", "b", "ab", "*", "a*", "*b", "?", "a?", "**", "x.y", "*.y"]), 1..5)
}

fn target_segments() -> impl Strategy<Value = Vec<&'static str>> {
    // at least one segment: "/" itself is never the target of a write
    prop::collection::vec(prop::sample::select(vec!["a", "b", "ab", "aab", "x.y", "z.y", "c"]), 1..5)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: cases(5000), ..ProptestConfig::default() })]

    /// Path patterns mean what the documentation says, for any pattern and path
    #[test]
    fn patterns_match_like_the_documented_globs(p in glob_segments(), t in target_segments()) {
        let pattern = format!("/{}", p.join("/"));
        let target = format!("/{}", t.join("/"));
        let got = pawtrail::patterns::matches("fs.write", &pattern, &target, &Default::default()).unwrap();
        // "/" alone is the target with no segments
        let t: Vec<&str> = t.into_iter().collect();
        prop_assert_eq!(got, glob_model(&p, &t), "{} vs {}", pattern, target);
    }
}

// --- strace strings, secrets, annotations, stacks, line ranges, lint ---

/// A string as strace prints it: printable ASCII as is (\" and \\ escaped), common controls by name, every other byte in
/// octal, three digits only when a digit follows (as strace does)
fn strace_quote(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::new();
    for (i, &c) in b.iter().enumerate() {
        match c {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\t' => out.push_str("\\t"),
            0x20..=0x7e => out.push(c as char),
            _ if b.get(i + 1).is_some_and(|n| n.is_ascii_digit()) => out.push_str(&format!("\\{c:03o}")),
            _ => out.push_str(&format!("\\{c:o}")),
        }
    }
    out
}

/// Secret values: what a token or a password looks like, quoted or escaped the ways a shell allows
fn secret_value() -> impl Strategy<Value = String> {
    "[A-Za-z0-9_.+/=-]{8,24}".prop_filter("not an option", |v| !v.starts_with('-'))
}

/// Words of a command line with no secret in them: no option or variable whose name says token, secret, password, key,
/// auth or credential, no URL with a password
fn harmless_word() -> impl Strategy<Value = String> {
    prop::sample::select(vec!["ls", "-la", "/tmp/x", "a=b", "--verbose", "run", "x.txt", "'q r'", "https://example.com/p?q=1", "-o", "out", "&&", "echo"])
        .prop_map(String::from)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: cases(3000), ..ProptestConfig::default() })]

    /// Any text, as strace prints it, decodes back to itself
    #[test]
    fn strace_strings_decode_back(s in "\\PC{0,30}|[\\x00-\\x7f]{0,30}") {
        prop_assert_eq!(pawtrail::strace::cstring(&strace_quote(&s)), s);
    }

    /// A secret given to an option or a variable whose name says so never survives, however it is written
    #[test]
    fn redact_secrets_never_survive(
        before in prop::collection::vec(harmless_word(), 0..4),
        name in prop::sample::select(vec!["--password", "--token", "--api-key", "-secret", "--db-password", "--client-credential", "--auth"]),
        style in 0..6u8,
        value in secret_value(),
        after in prop::collection::vec(harmless_word(), 0..4),
    ) {
        let written = match style {
            0 => format!("{name} {value}"),
            1 => format!("{name}={value}"),
            2 => format!("{name} '{value} more'"),
            3 => format!("{name}=\"{value} more\""),
            4 => format!("{}={value}", name.trim_start_matches('-').to_uppercase().replace('-', "_")),
            _ => format!("Authorization: Bearer {value}"),
        };
        let line = [before.join(" "), written, after.join(" ")].join(" ");
        let masked = util::redact(&line);
        prop_assert!(!masked.contains(&value), "{} -> {}", line, masked);
        prop_assert_eq!(util::redact(&masked), masked.clone(), "masking twice changes nothing");
        // the same as strace prints a shell's arguments
        let args = format!(r#"["sh", "-c", "{}"]"#, strace_quote(&line));
        prop_assert!(!util::redact_strace(&args).contains(&value));
        // and as an argument list: the value after the option, whatever it looks like
        let argv: Vec<String> = [name, value.as_str(), "next"].map(String::from).to_vec();
        prop_assert!(!util::redact_argv(&argv).contains(&value));
    }

    /// Text with no secret in it is left as it is
    #[test]
    fn redact_leaves_harmless_text_alone(words in prop::collection::vec(harmless_word(), 0..8)) {
        let line = words.join(" ");
        prop_assert_eq!(util::redact(&line), line.clone());
        let args = format!(r#"["sh", "-c", "{}"]"#, strace_quote(&line));
        prop_assert_eq!(util::redact_strace(&args), args);
    }

    /// An annotation's kind, patterns and reason come back as written
    #[test]
    fn annotations_parse_back(
        kind in prop::sample::select(vec!["fs.write", "net", "exec", "worker", "addon", "dynamic"]),
        // (not "--" alone: that is the separator of the reason, " -- "; see annotation_text in tests/units.rs)
        patterns in prop::collection::vec("[a-z{}/*.:0-9_-]{1,12}".prop_filter("not the separator", |p| p != "--"), 1..4),
        reason in "[A-Za-z][A-Za-z ,.()'-]{0,30}[A-Za-z.)]",
    ) {
        let patterns = if kind == "dynamic" { vec![] } else { patterns };
        let text = format!(" {kind} {} -- {reason}", patterns.join(", "));
        let p = pawtrail::lint::parse_annotation_text(&text).unwrap();
        prop_assert_eq!((p.kind, p.patterns, p.reason), (kind.to_string(), patterns, reason));
    }

    /// V8 stack frames come back with their file and line, named or not, as paths or file: URLs
    #[test]
    fn stack_frames_parse_back(frames in prop::collection::vec((prop::option::of("[a-zA-Z_.<>]{1,10}"), "/[a-z]{1,6}(/[a-z ]{1,6}){0,3}\\.m?ts", 1..5000u32, 1..200u32, any::<bool>()), 1..6)) {
        let text: Vec<String> = frames
            .iter()
            .map(|(name, file, line, col, url)| {
                let f = if *url { format!("file://{}", file.replace(' ', "%20")) } else { file.clone() };
                match name {
                    Some(n) => format!("    at {n} ({f}:{line}:{col})"),
                    None => format!("    at {f}:{line}:{col}"),
                }
            })
            .collect();
        let got: Vec<(String, i64)> = pawtrail::stack::parse_stack(&text.join("\n")).into_iter().map(|f| (f.file, f.line)).collect();
        let want: Vec<(String, i64)> = frames.iter().map(|(_, file, line, _, _)| (file.clone(), *line as i64)).collect();
        prop_assert_eq!(got, want);
    }

    /// Line ranges list exactly the lines given
    #[test]
    fn line_ranges_list_the_lines(lines in prop::collection::btree_set(1..300usize, 0..60)) {
        let lines: Vec<usize> = lines.into_iter().collect();
        let text = pawtrail::coverage::line_ranges(&lines, usize::MAX, pawtrail::lang::Lang::En);
        let mut back = vec![];
        for part in text.split(", ").filter(|p| !p.is_empty()) {
            match part.split_once('-') {
                Some((a, b)) => back.extend(a.parse::<usize>().unwrap()..=b.parse::<usize>().unwrap()),
                None => back.push(part.parse().unwrap()),
            }
        }
        prop_assert_eq!(back, lines);
    }

    /// In a generated program, every sink is found, and every annotation is read (for `pawtrail snapshot import`); a
    /// sink without one is no problem
    #[test]
    fn lint_finds_every_sink_and_reads_every_annotation(lines in prop::collection::vec(0..5u8, 0..30)) {
        let mut src = vec!["import fs from 'node:fs';".to_string(), "import { spawn } from 'node:child_process';".to_string()];
        let (mut sinks, mut annotated) = (0, 0);
        for l in &lines {
            match l {
                0 => {
                    src.push("// pawtrail: fs.write {tmp}/** -- writes the output".into());
                    src.push("fs.writeFileSync('a', 'b');".into());
                    sinks += 1;
                    annotated += 1;
                }
                1 => {
                    src.push("fs.mkdirSync('d', { recursive: true });".into());
                    sinks += 1;
                }
                2 => {
                    src.push("spawn('git', ['status']); // pawtrail: exec git -- reads the status".into());
                    sinks += 1;
                    annotated += 1;
                }
                3 => src.push("const x = fs.readFileSync('r', 'utf8');".into()),
                _ => src.push("// fs.writeFileSync('c', 'd') in a comment is not code".into()),
            }
        }
        let (s, a, issues) = pawtrail::lint::lint_file("/r/src/gen.mts", &src.join("\n"));
        prop_assert_eq!(s.len(), sinks);
        prop_assert_eq!(a.len(), annotated);
        prop_assert!(issues.is_empty(), "{:?}", issues);
    }
}

// --- the JS hook masks secrets exactly as pawtrail does ---

/// Words of command lines and argument lists, secret and not, in the forms both masks know
fn mixed_word() -> impl Strategy<Value = String> {
    prop_oneof![
        harmless_word(),
        prop::sample::select(vec!["--password", "--token", "-api-key", "--db-secret", "--auth", "--key", "--keep", "--passwords"]).prop_map(String::from),
        secret_value(),
        secret_value().prop_map(|v| format!("--password={v}")),
        secret_value().prop_map(|v| format!("TOKEN={v}")),
        secret_value().prop_map(|v| format!("Bearer {v}")),
        secret_value().prop_map(|v| format!("https://u:{v}@example.com/x")),
        secret_value().prop_map(|v| format!("'{v} x'")),
        secret_value().prop_map(|v| format!("ghp_{v}{v}")),
        Just("-----BEGIN RSA PRIVATE KEY-----\nAAA\n-----END RSA PRIVATE KEY-----".to_string()),
    ]
}

#[test]
fn the_hook_masks_like_pawtrail() {
    let argvs: Vec<Vec<String>> = sample(prop::collection::vec(mixed_word(), 0..6), cases(800) as usize);
    // a whole command line as one argument too
    let lines: Vec<Vec<String>> = sample(prop::collection::vec(mixed_word(), 1..6), cases(800) as usize).into_iter().map(|w| vec![w.join(" ")]).collect();
    let cases: Vec<Vec<String>> = argvs.into_iter().chain(lines).collect();
    let dir = common::TempDir::new("pawtrail-hookmask-");
    let script = "const cases = JSON.parse(require('fs').readFileSync(0, 'utf8'));\nfor (const c of cases) require('child_process').spawnSync('true', c);";
    let hook = format!("--import={}/assets/hook.mjs", common::root());
    let Ok(mut child) =
        Command::new("node").args([hook.as_str(), "-e", script]).env("PAWTRAIL_LOG_DIR", &dir.0).env("NODE_OPTIONS", "").stdin(Stdio::piped()).spawn()
    else {
        eprintln!("skipped: needs node");
        return;
    };
    child.stdin.take().unwrap().write_all(serde_json::to_string(&cases).unwrap().as_bytes()).unwrap();
    assert!(child.wait().unwrap().success());
    let logs: String = std::fs::read_dir(&dir.0).unwrap().map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap()).collect();
    let recorded: Vec<Vec<String>> = logs
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|r| r["kind"] == "exec" && r["op"] == "spawnSync")
        .map(|r| r["args"].as_array().map(|a| a.iter().map(|s| s.as_str().unwrap().to_string()).collect()).unwrap_or_default())
        .collect();
    assert_eq!(recorded.len(), cases.len(), "one record per call");
    let mut differ = vec![];
    for (case, hook) in cases.iter().zip(&recorded) {
        let rust = util::redact_argv(case);
        if *hook != rust {
            differ.push(format!("{case:?}\n  hook: {hook:?}\n  rust: {rust:?}"));
        }
    }
    assert!(differ.is_empty(), "{} differences, e.g.:\n{}", differ.len(), differ[..differ.len().min(8)].join("\n"));
}
