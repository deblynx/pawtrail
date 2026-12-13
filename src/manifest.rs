//! The manifest of a run (`<out>/manifest.json`, also in report.json): what the result was made from, by SHA-256 (the
//! pawtrail that ran and the one that verified, the machine, the inputs, the programs that ran), the records, the result,
//! and how far to trust the run. With it, a result can be tied to a commit and a build, and checked again: from the
//! records without running anything (`verify --manifest`), or by running the tests again (`run --manifest`).
//!
//! The result's digest is made from what does not vary from run to run (the verdicts by function, kind, `via` and entry
//! target, the entries seen, and whether the run passed), not from the records' targets, counts or times: two runs of the
//! same code on two machines give the same digest when they do the same.

use crate::coverage::FileCoverage;
use crate::lint::LintResult;
use crate::snapshot::{generalize, Rules, COMMAND, RUNTIME};
use crate::strace::StraceResult;
use crate::util;
use crate::verify::{Capture, Counts, Finding, SeenEntry, Summary};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;

pub const RUN_FILE: &str = "run.json";
pub const MANIFEST_FILE: &str = "manifest.json";
/// The version of the manifest's format
pub const FORMAT: u32 = 1;

pub fn sha256_bytes(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}

/// The SHA-256 of a file, read in pieces (programs can be large); None when it cannot be read
pub fn sha256_file(path: &str) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(format!("{:x}", h.finalize()))
}

/// The digest of named hashes: the SHA-256 of their `name hash` lines, sorted
pub fn digest(files: &BTreeMap<String, String>) -> String {
    sha256_bytes(files.iter().map(|(k, v)| format!("{k} {v}\n")).collect::<String>().as_bytes())
}

/// A pawtrail binary
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Pawtrail {
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// The binary itself
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// The recording hook embedded in it
    pub hook: String,
}

impl Pawtrail {
    /// This pawtrail
    pub fn this() -> Pawtrail {
        let exe = std::env::current_exe().ok().map(|p| p.to_string_lossy().into_owned());
        Pawtrail {
            version: env!("CARGO_PKG_VERSION").to_string(),
            commit: option_env!("PAWTRAIL_COMMIT").map(String::from),
            sha256: exe.as_deref().and_then(sha256_file),
            hook: sha256_bytes(crate::run::hook_source().as_bytes()),
        }
    }

    /// `0.1.0 (88ad61e1, sha256 866941ee…)`
    pub fn describe(&self) -> String {
        let mut parts = vec![];
        parts.extend(self.commit.clone());
        parts.extend(self.sha256.as_ref().map(|s| format!("sha256 {}", short(s))));
        if parts.is_empty() {
            self.version.clone()
        } else {
            format!("{} ({})", self.version, parts.join(", "))
        }
    }
}

/// A program the tests ran, by the path it was started by and the file it is
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Program {
    /// With the variables put back (`{node}`, `{root}/target/...`)
    pub path: String,
    /// The file, links resolved
    pub real: String,
    /// How many times it was started
    pub runs: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

/// What only `run` knows, while it runs (run.json): the pawtrail that ran, the machine, the programs the tests ran (hashed
/// right after the tests, before anything could rebuild them)
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct RunFacts {
    /// Where the tests ran (the directory of pawtrail.json): the records name their files by these paths, so they are
    /// judged again only there
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    /// The output directory and the temporary directory of the run: its records name the files there, wherever the
    /// records are moved to (an artifact downloaded elsewhere)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tmp: Option<String>,
    pub pawtrail: Pawtrail,
    pub environment: BTreeMap<String, String>,
    pub programs: Vec<Program>,
    /// The records as the run left them, by their hashes (`run.json` aside): a later verify judges them only while they
    /// are still these (a log cut short, or a file lost, would hide what the tests did)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub records: Option<Files>,
}

/// The programs the tests ran: the test command itself (the first process outside the sandbox's own), and every execve
/// that worked after it
pub fn programs(strace: &StraceResult, vars: &[(String, String)]) -> Vec<Program> {
    let mut by_path: BTreeMap<String, usize> = BTreeMap::new();
    let sandbox = |pid: Option<i64>| pid.and_then(|p| strace.procs.get(&p)).is_none_or(|p| p.sandbox);
    for p in strace.procs.values().filter(|p| !p.sandbox && sandbox(p.parent)) {
        // (the command's start is the sandbox's last step, left out of the events)
        if let Some(exe) = &p.exe {
            *by_path.entry(exe.clone()).or_default() += 1;
        }
    }
    for e in strace.events.iter().filter(|e| e.kind == "exec" && e.ok) {
        *by_path.entry(e.target.clone()).or_default() += 1;
    }
    let mut out: Vec<Program> = by_path
        .into_iter()
        .map(|(path, runs)| {
            let real = util::realpath(&path).unwrap_or_else(|| path.clone());
            Program { path: shorten(vars, &path), sha256: sha256_file(&real), real, runs }
        })
        .collect();
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// A path with the longest variable's value put back
fn shorten(vars: &[(String, String)], t: &str) -> String {
    let mut vars: Vec<&(String, String)> = vars.iter().filter(|(k, v)| k != "cwd" && v.chars().count() > 1).collect();
    vars.sort_by_key(|(_, v)| std::cmp::Reverse(v.len()));
    for (k, v) in vars {
        if t == v || t.starts_with(&format!("{v}/")) {
            return format!("{{{k}}}{}", &t[v.len()..]);
        }
    }
    t.to_string()
}

/// Named files and their digest
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Files {
    pub digest: String,
    pub files: BTreeMap<String, String>,
}

impl Files {
    pub fn of(files: BTreeMap<String, String>) -> Files {
        Files { digest: digest(&files), files }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Inputs {
    /// The test command with its secrets masked, as everywhere in the reports (for people to read)
    pub command: Vec<String>,
    /// The SHA-256 of the command as configured (its JSON array, unmasked): what the comparison uses
    #[serde(default)]
    pub command_sha256: String,
    #[serde(flatten)]
    pub files: Files,
}

/// The result, by what does not vary from run to run
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    pub passed: bool,
    pub failures: usize,
    pub digest: String,
    /// What the digest is made of, one line each, sorted: compared line by line, they say what differs
    pub lines: Vec<String>,
}

/// How far to trust the run
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Trust {
    /// The steps of the recording self-check, and whether the records show each (none: the run had no self-check)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub self_check: Option<Vec<(String, bool)>>,
    /// The JavaScript and TypeScript sources, and how many of them the coverage measured; the Rust sources (not measured)
    pub js_sources: usize,
    pub js_measured: usize,
    pub rust_sources: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<Counts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub functions: Option<Counts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branches: Option<Counts>,
    /// The tool's operations (not the test code's, not ignored): at a function of the tool, at <runtime>, at <command>
    pub at_function: usize,
    pub at_runtime: usize,
    pub at_command: usize,
    /// Operations whose stack strace could not follow to the end
    pub cut_stacks: usize,
    pub processes: usize,
    pub hooked_processes: usize,
    pub entries: usize,
    pub entries_seen: usize,
    pub sinks_without_entry: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Manifest {
    pub format: u32,
    /// The pawtrail that verified (made this manifest)
    pub pawtrail: Pawtrail,
    /// What run.json says: the pawtrail that ran the tests, the machine, the programs (none: records without a run.json)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<RunFacts>,
    pub inputs: Inputs,
    pub records: Files,
    pub result: Outcome,
    pub trust: Trust,
}

/// Every file under a directory, by its path relative to `base` (directories named node_modules or starting with a dot
/// are left out)
fn files_under(dir: &str, base: &str, out: &mut BTreeMap<String, String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        let path = util::join(&[dir, &name]);
        match e.file_type() {
            Ok(t) if t.is_dir() && name != "node_modules" && !name.starts_with('.') => files_under(&path, base, out),
            Ok(t) if t.is_file() => {
                if let Some(h) = sha256_file(&path) {
                    out.insert(util::relative(base, &path), h);
                }
            }
            _ => {}
        }
    }
}

/// The inputs: pawtrail.json, pawtrail.snap, the sources and the test code
pub fn inputs(root: &str, command: &[String], lint: &LintResult, tests: &[String]) -> Inputs {
    let mut files = BTreeMap::new();
    for f in [crate::config::CONFIG_FILE, crate::snapshot::SNAPSHOT_FILE] {
        if let Some(h) = sha256_file(&util::join(&[root, f])) {
            files.insert(f.to_string(), h);
        }
    }
    for f in &lint.files {
        if let Some(h) = sha256_file(f) {
            files.insert(util::relative(root, f), h);
        }
    }
    for t in tests {
        files_under(&util::resolve(&[root, t]), root, &mut files);
    }
    let command_sha256 = sha256_bytes(&serde_json::to_vec(command).unwrap_or_default());
    Inputs { command: util::redact_argv(command), command_sha256, files: Files::of(files) }
}

/// The records of a run in its output directory: what strace, the hook, V8, the self-check and run wrote
pub fn records(out: &str) -> Files {
    let mut files = BTreeMap::new();
    for f in ["strace.log", "exit-code", RUN_FILE] {
        if let Some(h) = sha256_file(&util::join(&[out, f])) {
            files.insert(f.to_string(), h);
        }
    }
    for d in ["hook", "coverage", "probe"] {
        files_under(&util::join(&[out, d]), out, &mut files);
    }
    Files::of(files)
}

/// The records the run made, by their hashes: [`records`] without `run.json`, which keeps them
pub fn records_of_run(out: &str) -> Files {
    let mut files = records(out).files;
    files.remove(RUN_FILE);
    Files::of(files)
}

/// How the records differ from what they were, one `file: what` each (empty when they are the same)
pub fn records_changed(was: &Files, now: &Files) -> Vec<String> {
    diff_files(&was.files, &now.files)
        .into_iter()
        .map(|(f, a, b)| match (a, b) {
            (Some(_), None) => format!("{f}: missing"),
            (None, _) => format!("{f}: added"),
            _ => format!("{f}: changed"),
        })
        .collect()
}

/// One finding, by what does not vary from run to run
fn finding_line(f: &Finding, rules: &Rules) -> String {
    let o = |s: &Option<String>| s.clone().unwrap_or_default();
    let what = match (&f.entry, f.rule) {
        (Some(e), _) => e.target.clone(),
        // (the paths of the records differ from machine to machine)
        (None, "records-missing") => String::new(),
        (None, "sandbox-denied") => f.targets.first().map(|t| generalize(f.kind.as_deref().unwrap_or(""), t, &[], rules)).unwrap_or_default(),
        (None, _) => o(&f.detail),
    };
    let via = f.pkg.as_ref().map(|p| format!("via {p}")).unwrap_or_default();
    [f.rule.to_string(), o(&f.site), o(&f.kind), via, what].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
}

/// The result, by what does not vary from run to run
pub fn outcome(findings: &[Finding], entries: &[SeenEntry], rules: &Rules) -> Outcome {
    let failures = findings.iter().filter(|f| f.fail).count();
    let mut lines: Vec<String> = findings.iter().map(|f| finding_line(f, rules)).collect();
    for e in entries.iter().filter(|e| e.count > 0) {
        let x = &e.entry;
        let via = x.via.as_ref().map(|p| format!(" via {p}")).unwrap_or_default();
        lines.push(format!("seen {} {}{via} {}", x.site, x.kind, x.target));
    }
    lines.push(format!("passed {}", failures == 0));
    lines.sort();
    lines.dedup();
    Outcome { passed: failures == 0, failures, digest: sha256_bytes(lines.join("\n").as_bytes()), lines }
}

/// How far to trust the run, from its result
pub fn trust(
    summary: &Summary,
    findings: &[Finding],
    captures: &[Capture],
    lint: &LintResult,
    coverage: Option<&[FileCoverage]>,
    self_check: Option<Vec<(String, bool)>>,
) -> Trust {
    let tool = captures.iter().filter(|c| c.basis != "allow.tests" && c.basis != "ignore" && c.rule != Some("test-not-allowed"));
    let (mut at_function, mut at_runtime, mut at_command) = (0, 0, 0);
    for c in tool {
        match c.site.as_deref() {
            Some(RUNTIME) => at_runtime += c.count,
            Some(COMMAND) => at_command += c.count,
            _ => at_function += c.count,
        }
    }
    let js: Vec<&String> = lint.files.iter().filter(|f| !f.ends_with(".rs")).collect();
    Trust {
        self_check,
        js_sources: js.len(),
        js_measured: coverage.unwrap_or(&[]).iter().filter(|c| !c.not_loaded).count(),
        rust_sources: lint.files.len() - js.len(),
        lines: summary.lines.clone(),
        functions: summary.functions.clone(),
        branches: summary.branches.clone(),
        at_function,
        at_runtime,
        at_command,
        cut_stacks: summary.cut_stacks,
        processes: summary.processes,
        hooked_processes: summary.hooked_processes,
        entries: summary.entries,
        entries_seen: summary.entries_seen,
        sinks_without_entry: findings.iter().filter(|f| f.rule == "uncovered" || f.rule == "executed-unrecorded").count(),
    }
}

/// How the files of two manifests differ: the name, the hash in the expected manifest and the one now (None: missing)
type FileDiff = (String, Option<String>, Option<String>);

fn diff_files(expected: &BTreeMap<String, String>, now: &BTreeMap<String, String>) -> Vec<FileDiff> {
    let names: std::collections::BTreeSet<&String> = expected.keys().chain(now.keys()).collect();
    names.into_iter().filter(|n| expected.get(*n) != now.get(*n)).map(|n| ((*n).clone(), expected.get(n).cloned(), now.get(n).cloned())).collect()
}

/// A manifest read from a file (`--manifest`)
pub fn read(path: &str) -> anyhow::Result<Manifest> {
    let text = std::fs::read_to_string(path).map_err(|e| anyhow::anyhow!("{path}: {e}"))?;
    let m: Manifest = serde_json::from_str(&text).map_err(|e| anyhow::anyhow!("{path}: not a manifest of pawtrail: {e}"))?;
    if m.format != FORMAT {
        anyhow::bail!("{path}: manifest format {} (this pawtrail reads format {FORMAT}: make the manifest again with it)", m.format);
    }
    Ok(m)
}

/// What a comparison with a manifest compares
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// `verify --manifest` where the records were made: the records, the inputs and the result judged again
    Again,
    /// `run --manifest`: a new run of the same inputs; its result, the machine and the programs
    Rerun,
    /// `verify --manifest` elsewhere (the records name the files of another machine, and a Rust tool's stacks need its
    /// binaries): the inputs here, and the records if they are here; the result is the manifest's, not judged again
    Inputs,
}

/// The comparison of a manifest made now with an expected one. The records (`Again`; `Inputs` when they are here), the
/// inputs and the result (not `Inputs`) must be the same; the pawtrail, the machine and the programs are shown when they
/// differ. Returns the lines to print, and whether they are the same
pub fn compare(expected: &Manifest, now: &Manifest, mode: Mode, lang: crate::lang::Lang) -> (Vec<String>, bool) {
    let rerun = mode == Mode::Rerun;
    use crate::lang::Lang;
    let l = lang;
    let same = l.pick("same", "同じ");
    let differs = l.pick("DIFFERS", "違う");
    let mut out = vec![];
    let mut ok = true;
    // (padded by the width on a terminal: a Japanese character takes two columns)
    let pad = |s: &str, n: usize| {
        let w: usize = s.chars().map(|c| if (c as u32) >= 0x1100 { 2 } else { 1 }).sum();
        format!("{s}{}", " ".repeat(n.saturating_sub(w)))
    };
    let files = |name: &str, e: &Files, n: &Files, must: bool, out: &mut Vec<String>, ok: &mut bool| {
        let diff = diff_files(&e.files, &n.files);
        if diff.is_empty() {
            out.push(format!("  {} {} {} ({} {})", pad(name, 9), pad(same, 9), short(&n.digest), n.files.len(), l.pick("files", "ファイル")));
            return;
        }
        *ok &= !must;
        out.push(format!("  {} {differs}", pad(name, 9)));
        let h = |x: &Option<String>| x.as_deref().map(short).unwrap_or_else(|| l.pick("(none)", "(無い)").into());
        for (f, a, b) in diff.iter().take(20) {
            out.push(format!("            {f}  {} → {}", h(a), h(b)));
        }
        if diff.len() > 20 {
            out.push(format!("            {}", l.pick(&format!("and {} more", diff.len() - 20), &format!("ほか {} 件", diff.len() - 20))));
        }
    };
    if rerun {
        out.push(format!("  {} {}", pad(l.pick("records", "記録"), 9), l.pick("(a new run: not compared)", "(新しい実行なので比べない)")));
    } else if mode == Mode::Inputs && now.records.files.is_empty() {
        out.push(format!("  {} {}", pad(l.pick("records", "記録"), 9), l.pick("(not here: not compared)", "(ここに無いので比べない)")));
    } else {
        files(l.pick("records", "記録"), &expected.records, &now.records, true, &mut out, &mut ok);
    }
    files(l.pick("inputs", "入力"), &expected.inputs.files, &now.inputs.files, true, &mut out, &mut ok);
    if expected.inputs.command_sha256 != now.inputs.command_sha256 || expected.inputs.command != now.inputs.command {
        ok = false;
        // (masked again: a manifest from elsewhere may hold what this pawtrail would mask)
        let (ce, cn) = (util::redact_argv(&expected.inputs.command), util::redact_argv(&now.inputs.command));
        out.push(format!("  {} {differs}  {ce:?} → {cn:?}", pad(l.pick("command", "コマンド"), 9)));
    }
    // (who judged: a reason the result may differ, not a failure by itself)
    let (pe, pn) = (expected.pawtrail.describe(), now.pawtrail.describe());
    out.push(format!("  {} {}", pad("pawtrail", 9), if pe == pn { format!("{} {pn}", pad(same, 9)) } else { format!("{differs}  {pe} → {pn}") }));
    if rerun {
        let (re, rn) = (expected.run.clone().unwrap_or_default(), now.run.clone().unwrap_or_default());
        let env: Vec<String> = re
            .environment
            .iter()
            .filter(|(k, v)| rn.environment.get(*k) != Some(*v))
            .map(|(k, v)| format!("{k} {v} → {}", rn.environment.get(k).map(String::as_str).unwrap_or("?")))
            .collect();
        out.push(format!("  {} {}", pad(l.pick("machine", "マシン"), 9), if env.is_empty() { same.to_string() } else { env.join(", ") }));
        let progs = |r: &RunFacts| r.programs.iter().map(|p| (p.path.clone(), p.sha256.clone().unwrap_or_default())).collect::<BTreeMap<_, _>>();
        let diff = diff_files(&progs(&re), &progs(&rn));
        out.push(format!(
            "  {} {}",
            pad(l.pick("programs", "プログラム"), 9),
            if diff.is_empty() {
                same.to_string()
            } else {
                let h = |x: &Option<String>| x.as_deref().map(short).unwrap_or_else(|| "-".into());
                diff.iter().map(|(p, a, b)| format!("{p} {} → {}", h(a), h(b))).collect::<Vec<_>>().join(", ")
            }
        ));
    }
    if mode == Mode::Inputs {
        let r = &expected.result;
        let at = expected.run.as_ref().and_then(|r| r.root.clone()).unwrap_or_else(|| "?".into());
        out.push(format!(
            "  {} {}",
            pad(l.pick("result", "結果"), 9),
            match l {
                Lang::En => format!(
                    "the manifest's: {}, {} failures, {} (not judged again here: the records were made at {at})",
                    if r.passed { "passed" } else { "failed" },
                    r.failures,
                    short(&r.digest)
                ),
                Lang::Ja => format!(
                    "manifest のもの: {}、失敗 {} 件、{}(ここでは判定し直さない: 記録は {at} で取ったもの)",
                    if r.passed { "合格" } else { "不合格" },
                    r.failures,
                    short(&r.digest)
                ),
            }
        ));
    } else if expected.result.digest == now.result.digest {
        out.push(format!("  {} {} {}", pad(l.pick("result", "結果"), 9), pad(same, 9), short(&now.result.digest)));
    } else {
        ok = false;
        out.push(format!("  {} {differs}", pad(l.pick("result", "結果"), 9)));
        for line in expected.result.lines.iter().filter(|x| !now.result.lines.contains(x)) {
            out.push(format!("            - {line}"));
        }
        for line in now.result.lines.iter().filter(|x| !expected.result.lines.contains(x)) {
            out.push(format!("            + {line}"));
        }
    }
    out.push(match (ok, mode, l) {
        (true, Mode::Inputs, Lang::En) => "The inputs here are the ones the manifest's result was made from.".into(),
        (true, Mode::Inputs, Lang::Ja) => "ここの入力は、manifest の結果を作った入力と同じです。".into(),
        (false, Mode::Inputs, Lang::En) => "The inputs here are not the ones the manifest's result was made from.".into(),
        (false, Mode::Inputs, Lang::Ja) => "ここの入力は、manifest の結果を作った入力と違います。".into(),
        (true, _, Lang::En) => "The result is reproduced.".into(),
        (true, _, Lang::Ja) => "結果は再現しました。".into(),
        (false, Mode::Again, Lang::En) => "The result is not reproduced from these records and inputs.".into(),
        (false, Mode::Again, Lang::Ja) => "この記録と入力からは、結果は再現しませんでした。".into(),
        (false, Mode::Rerun, Lang::En) => "The result is not reproduced by running the tests again.".into(),
        (false, Mode::Rerun, Lang::Ja) => "テストを走らせ直しても、結果は再現しませんでした。".into(),
    });
    (out, ok)
}

/// The first characters of a hash, for people
pub fn short(h: &str) -> String {
    format!("{}…", h.chars().take(8).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::Entry;

    #[test]
    fn hashes_and_digests() {
        assert_eq!(sha256_bytes(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        let files = BTreeMap::from([("b".to_string(), "2".to_string()), ("a".to_string(), "1".to_string())]);
        assert_eq!(digest(&files), sha256_bytes(b"a 1\nb 2\n"));
        assert_eq!(sha256_file("/no/such/file"), None);
        assert_eq!(short("0123456789"), "01234567…");
    }

    #[test]
    fn how_the_records_changed() {
        let files = |l: &[(&str, &str)]| Files::of(l.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect());
        let was = files(&[("strace.log", "1"), ("hook/a.jsonl", "2"), ("probe/strace.log", "3")]);
        assert!(records_changed(&was, &was).is_empty());
        let now = files(&[("strace.log", "9"), ("probe/strace.log", "3"), ("hook/b.jsonl", "4")]);
        assert_eq!(records_changed(&was, &now), ["hook/a.jsonl: missing", "hook/b.jsonl: added", "strace.log: changed"]);
    }

    #[test]
    fn the_outcome_leaves_out_what_varies_from_run_to_run() {
        let entry = Entry { site: "src/a.mts#f".into(), kind: "fs.write".into(), via: None, target: "{tmp}/x-*".into(), reason: None };
        let new = |target: &str, count: usize| Finding {
            rule: "new",
            fail: true,
            site: Some("src/a.mts#f".into()),
            kind: Some("fs.write".into()),
            targets: vec![target.into()],
            count,
            entry: Some(entry.clone()),
            ..Default::default()
        };
        let missing = |path: &str| Finding { rule: "records-missing", fail: true, detail: Some(path.into()), ..Default::default() };
        let seen = |count| vec![SeenEntry { entry: Entry { site: "src/a.mts#g".into(), ..entry.clone() }, count }];
        let a = outcome(&[new("{tmp}/x-Ab12Cd", 1), missing("/a/exit-code")], &seen(3), &vec![]);
        let b = outcome(&[new("{tmp}/x-Zz98Yy", 4), missing("/b/exit-code")], &seen(1), &vec![]);
        assert_eq!(a, b);
        assert_eq!(a.lines, ["new src/a.mts#f fs.write {tmp}/x-*", "passed false", "records-missing", "seen src/a.mts#g fs.write {tmp}/x-*"]);
        // an entry unused this time is another result
        assert_ne!(outcome(&[], &seen(0), &vec![]).digest, outcome(&[], &seen(1), &vec![]).digest);
    }

    #[test]
    fn versions_of_the_recording_programs() {
        use crate::run::version_of;
        assert_eq!(version_of("strace -- version 6.8").as_deref(), Some("6.8"));
        assert_eq!(version_of("bubblewrap 0.9.0").as_deref(), Some("0.9.0"));
        assert_eq!(version_of("v22.23.5").as_deref(), Some("v22.23.5"));
        assert_eq!(version_of("no version here 1.").as_deref(), None);
    }

    #[test]
    fn programs_by_path_with_the_variables_put_back() {
        let log = r#"1  execve("/usr/bin/node", ["node"], 0x0 /* 3 vars */) = 0
1  vfork() = 2
2  execve("/no/such/bin/node", ["node"], 0x0 /* 3 vars */) = -1 ENOENT (No such file or directory)
2  execve("/usr/bin/node", ["node", "x"], 0x0 /* 3 vars */) = 0"#;
        let st = crate::strace::parse_strace(log, "/r");
        let vars = vec![("node".to_string(), "/usr/bin/node".to_string()), ("cwd".to_string(), "/".to_string())];
        let p = programs(&st, &vars);
        assert_eq!(p.iter().map(|p| (p.path.as_str(), p.runs)).collect::<Vec<_>>(), [("{node}", 2)], "a start that failed is no run");
    }

    #[test]
    fn the_pawtrail_by_its_version_commit_and_hash() {
        let p = |commit: Option<&str>, sha256: Option<&str>| Pawtrail {
            version: "0.1.0".into(),
            commit: commit.map(String::from),
            sha256: sha256.map(String::from),
            ..Pawtrail::default()
        };
        assert_eq!(p(Some("88ad61e1"), Some("866941ee0123")).describe(), "0.1.0 (88ad61e1, sha256 866941ee…)");
        assert_eq!(p(None, Some("866941ee0123")).describe(), "0.1.0 (sha256 866941ee…)");
        assert_eq!(p(None, None).describe(), "0.1.0");
        // (the hook it embeds, by its hash)
        assert_eq!(Pawtrail::this().hook, sha256_bytes(include_bytes!("../assets/hook.mjs")));
    }

    #[test]
    fn a_path_is_shortened_by_the_longest_variable_but_not_cwd_or_a_single_character() {
        let vars = |l: &[(&str, &str)]| l.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
        let v = vars(&[("cwd", "/r"), ("slash", "/"), ("root", "/r"), ("target", "/r/target"), ("x", "ab")]);
        assert_eq!(shorten(&v, "/r/target/release/t"), "{target}/release/t");
        assert_eq!(shorten(&v, "/r/src"), "{root}/src");
        assert_eq!(shorten(&v, "/r"), "{root}");
        assert_eq!(shorten(&v, "/rx"), "/rx");
        assert_eq!(shorten(&v, "/"), "/");
        assert_eq!(shorten(&vars(&[("cwd", "/r")]), "/r/src"), "/r/src");
        assert_eq!(shorten(&vars(&[("two", "ab")]), "ab/c"), "{two}/c");
    }

    #[test]
    fn files_under_a_directory_leave_out_node_modules_hidden_directories_and_links() {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("pawtrail-manifest-{}{nanos}", std::process::id()));
        let d = dir.to_string_lossy().into_owned();
        for sub in ["src/deep", "node_modules/m", ".git", "nm/node_modules"] {
            std::fs::create_dir_all(format!("{d}/{sub}")).unwrap();
        }
        for f in ["a.txt", "src/b.mts", "src/deep/c.mts", "node_modules/m/i.js", ".git/HEAD", ".hidden", "nm/node_modules/j.js"] {
            std::fs::write(format!("{d}/{f}"), f).unwrap();
        }
        std::os::unix::fs::symlink(format!("{d}/a.txt"), format!("{d}/link.txt")).unwrap();
        std::os::unix::fs::symlink(format!("{d}/src"), format!("{d}/srclink")).unwrap();
        let mut out = BTreeMap::new();
        files_under(&d, &d, &mut out);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(out.keys().map(String::as_str).collect::<Vec<_>>(), [".hidden", "a.txt", "src/b.mts", "src/deep/c.mts"]);
        assert_eq!(out["a.txt"], sha256_bytes(b"a.txt"));
    }

    #[test]
    fn trust_counts_the_tools_operations_by_site_and_the_sources_by_language() {
        let summary = Summary {
            hook_events: 0,
            strace_events: 0,
            processes: 3,
            hooked_processes: 2,
            sinks: 0,
            entries: 5,
            entries_seen: 4,
            lines: None,
            functions: None,
            branches: None,
            cut_stacks: 1,
        };
        let cap = |site: Option<&str>, basis: &str, rule: Option<&'static str>, count| Capture {
            site: site.map(String::from),
            basis: basis.into(),
            rule,
            count,
            ..Capture::default()
        };
        let captures = [
            cap(Some("src/a.mts#f"), "snapshot", None, 1),
            cap(None, "snapshot", None, 2),
            cap(Some(RUNTIME), "snapshot", None, 10),
            cap(Some(COMMAND), "snapshot", None, 100),
            cap(Some(RUNTIME), "allow.tests", None, 1000),
            cap(Some(RUNTIME), "ignore", None, 1000),
            cap(Some(COMMAND), "new", Some("test-not-allowed"), 1000),
        ];
        let lint = LintResult { files: ["a.mts", "b.rs", "c.rs", "d.js", "e.rs"].map(String::from).to_vec(), ..LintResult::default() };
        let finding = |rule| Finding { rule, ..Finding::default() };
        // (counts that tell each other apart: 1 uncovered, 2 executed-unrecorded, 3 others)
        let findings = ["uncovered", "executed-unrecorded", "executed-unrecorded", "new", "new", "records-missing"].map(finding);
        let file = |not_loaded| FileCoverage {
            file: String::new(),
            lines: 0,
            covered: 0,
            uncovered: vec![],
            executable: vec![],
            not_loaded,
            ignored: vec![],
            problems: vec![],
            functions: crate::coverage::Counts { total: 0, covered: 0 },
            branches: crate::coverage::Counts { total: 0, covered: 0 },
            missed: vec![],
        };
        let coverage = [file(false), file(true), file(false)];
        assert_eq!(trust(&summary, &findings, &captures, &lint, Some(&coverage), None).js_measured, 2);
        let t = trust(&summary, &findings, &captures, &lint, None, None);
        assert_eq!((t.at_function, t.at_runtime, t.at_command), (3, 10, 100));
        assert_eq!((t.js_sources, t.js_measured, t.rust_sources), (2, 0, 3));
        assert_eq!(t.sinks_without_entry, 3);
        assert_eq!((t.cut_stacks, t.processes, t.hooked_processes, t.entries, t.entries_seen), (1, 3, 2, 5, 4));
    }

    #[test]
    fn the_comparison_lists_twenty_differences_and_counts_the_rest() {
        let with = |n: usize, h: &str| {
            let files: BTreeMap<String, String> = (0..n).map(|i| (format!("f{i:02}"), h.to_string())).collect();
            Manifest { inputs: Inputs { files: Files::of(files), ..Inputs::default() }, ..Manifest::default() }
        };
        let more = |n| {
            let (lines, same) = compare(&with(n, "1"), &with(n, "2"), Mode::Again, crate::lang::Lang::En);
            assert!(!same);
            (lines.iter().filter(|l| l.contains(" → ")).count(), lines.iter().find(|l| l.contains("more")).cloned())
        };
        assert_eq!(more(20), (20, None));
        assert_eq!(more(21).0, 20);
        assert_eq!(more(21).1.unwrap().trim(), "and 1 more");
    }

    #[test]
    fn a_rerun_shows_the_machine_by_what_differs() {
        let m = |node: &str| Manifest {
            run: Some(RunFacts {
                environment: BTreeMap::from([("node".to_string(), node.to_string()), ("strace".to_string(), "6.8".to_string())]),
                ..RunFacts::default()
            }),
            ..Manifest::default()
        };
        let machine = |a: &Manifest, b: &Manifest| {
            let (lines, _) = compare(a, b, Mode::Rerun, crate::lang::Lang::En);
            lines.into_iter().find(|l| l.trim_start().starts_with("machine")).unwrap()
        };
        assert_eq!(machine(&m("v20"), &m("v22")).split_whitespace().skip(1).collect::<Vec<_>>().join(" "), "node v20 → v22");
        assert_eq!(machine(&m("v20"), &m("v20")).split_whitespace().skip(1).collect::<Vec<_>>(), ["same"]);
    }
}
