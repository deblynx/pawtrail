//! The whole check on records the code under audit can shape: hook records (JSON lines) and strace's output. Never
//! fails, gives the same result twice, every failing operation is in the list of captures with the same count, and
//! once every new operation's entry is in the snapshot, no operation is new
#![no_main]
use libfuzzer_sys::fuzz_target;
use pawtrail::config::{Config, CoverageMin, Policy};
use pawtrail::lint::{LintResult, Sink};
use pawtrail::snapshot::{Entry, Snapshot};
use pawtrail::verify::{verify, HookRecord, VarList, VerifyInput};

fn config() -> Config {
    let allow = |k: &str, p: &str| [(k.to_string(), vec![p.to_string()])].into_iter().collect();
    Config {
        root: "/r".into(),
        sources: vec!["src".into()],
        tests: vec!["test".into()],
        command: vec!["true".into()],
        env: vec![],
        writable: vec![],
        vars: vec![],
        allow: Policy { tests: allow("fs.write", "{tmp}/**") },
        ignore: allow("fs.write", "/dev/**"),
        coverage: CoverageMin::default(),
        generalize: vec![],
    }
}

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let (hook_text, strace_text) = text.split_once("\n--\n").unwrap_or(("", &text));
    let hook: Vec<HookRecord> = hook_text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let file = "/r/src/a.mts".to_string();
    let lint = LintResult {
        files: vec![file.clone()],
        sinks: vec![Sink { file: file.clone(), line: 10, kind: "fs.write", api: "fs.writeFileSync".into() }],
        ..Default::default()
    };
    let entry = |site: &str, kind: &str, via: Option<&str>, target: &str| Entry {
        site: site.into(),
        kind: kind.into(),
        via: via.map(String::from),
        target: target.into(),
        reason: None,
    };
    let snapshot = Snapshot {
        entries: vec![
            entry("src/a.mts#<module>", "fs.write", None, "{tmp}/**"),
            entry("src/a.mts#<module>", "net", Some("undici"), "*"),
            entry("<runtime>", "exec", None, "{node}"),
        ],
    };
    let list: Vec<(String, String)> =
        [("tmp", "/t"), ("cwd", "/r"), ("root", "/r"), ("home", "/h"), ("node", "/usr/bin/node"), ("hosttmp", "/tmp"), ("coverage", "/o/c")]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
    let vars = VarList { map: list.iter().cloned().collect(), list };
    let c = config();
    let run_with = |snapshot: &Snapshot| {
        verify(&VerifyInput {
            config: &c,
            lint: &lint,
            snapshot,
            hook: hook.clone(),
            strace: Some(pawtrail::strace::parse_strace(strace_text, "/r")),
            vars: &vars,
            own_paths: vec!["/o/hook".into()],
            exit_code: Some(0),
            coverage: None,
            missing: vec![],
            symbolize: None,
            sites: None,
        })
    };
    let run = || run_with(&snapshot);
    let Ok(v) = run() else { return };
    let again = run().unwrap();
    let json = |v: &pawtrail::verify::Verified| serde_json::json!({ "f": v.findings, "c": v.captures }).to_string();
    assert_eq!(json(&v), json(&again));
    for f in v.findings.iter().filter(|f| f.fail && f.source.is_some()) {
        let found: usize = v.findings.iter().filter(|g| g.rule == f.rule).map(|g| g.count).sum();
        let captured: usize = v.captures.iter().filter(|c| c.rule == Some(f.rule)).map(|c| c.count).sum();
        assert_eq!(found, captured, "{}", f.rule);
    }
    let mut accepted = snapshot.clone();
    accepted.entries.extend(v.findings.iter().filter(|f| f.rule == "new").filter_map(|f| f.entry.clone()));
    let after = run_with(&accepted).unwrap();
    let still: Vec<_> = after.findings.iter().filter(|f| f.rule == "new").map(|f| (&f.entry, &f.targets)).collect();
    assert!(still.is_empty(), "new after accepting: {still:?}");
});
