//! The check: joins the hook records, the strace records, the snapshot and the policy, and produces the findings and the
//! list of everything captured.

use crate::config::{Allow, Config};
use crate::coverage::FileCoverage;
use crate::lang::Lang;
use crate::lint::LintResult;
use crate::patterns::{expand, matches_any, Vars};
use crate::sites::{SiteCache, SitesFn};
use crate::snapshot::{generalize, Entry, Snapshot, COMMAND, RUNTIME};
use crate::stack::{is_internal, package_of, parse_stack, Frame};
use crate::strace::{parse_strace, Proc, StackEntry, StraceResult, SysEvent};
use crate::symbolize::{origin, Origin, SourceFrame, Symbolize, Symbolizer};
use crate::util::{self, basename, dirname, js_cmp, relative};
use anyhow::{bail, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

#[derive(Deserialize, Clone, Debug)]
pub struct Via {
    pub op: String,
    pub stack: String,
}

#[derive(Deserialize, Clone, Debug)]
pub struct HookRecord {
    #[serde(default)]
    pub seq: f64,
    pub pid: i64,
    pub kind: String,
    pub op: Option<String>,
    pub target: Option<String>,
    pub from: Option<String>,
    pub test: Option<String>,
    pub stack: Option<String>,
    pub via: Option<Via>,
    pub args: Option<Vec<String>>,
    /// The arguments of the call (the hook leaves out the target, data and secrets)
    pub params: Option<serde_json::Value>,
}

impl HookRecord {
    /// The arguments of the call, for the report
    fn params_text(&self) -> Option<String> {
        // Masked again (the hook masks them already; so do older or hand-made records). (No arguments, `[]`, are left out
        // with the brackets by js_params)
        self.params.as_ref().map(|v| crate::util::redact_value(v).to_string())
    }
}

/// One distinct call behind a row: the target, the test and the arguments, and how often
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Call {
    pub target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<String>,
    pub count: usize,
}

/// The most distinct calls kept per row (the rest are only counted)
pub const CALLS_LIMIT: usize = 1000;

/// The rules, in the order of the report: the id, and the text in English and in Japanese
pub const RULES: [(&str, &str, &str); 11] = [
    ("new", "A new operation: no entry of the snapshot explains it", "新しい操作(スナップショットのどの項目でも説明されない)"),
    ("test-not-allowed", "Test code outside allow.tests", "テストコードからの操作が allow.tests の外"),
    ("sandbox-denied", "An attempt the sandbox denied", "サンドボックスが拒否した試み"),
    ("records-missing", "No or broken records of the run (nothing was audited)", "実行の記録が無い・壊れている(監査できない)"),
    ("tests-failed", "The test command failed", "テストのコマンドが失敗した"),
    ("coverage-missing", "Coverage has floors but could not be measured", "coverage の下限があるのにカバレッジを測れなかった"),
    ("coverage-below", "Coverage below the floor", "カバレッジが coverage の下限未満"),
    ("coverage-ignore-invalid", "A malformed coverage exclusion", "カバレッジの除外の書き方が正しくない"),
    ("not-seen", "An entry of the snapshot no operation matched", "どの操作にも当たらなかったスナップショットの項目"),
    ("uncovered", "A sink in a function with no entry for it, which no test reached", "項目の無い関数の sink で、テストで一度も通らなかったもの"),
    (
        "executed-unrecorded",
        "A sink in a function with no entry for it: the line ran, but no operation was recorded",
        "項目の無い関数の sink で、行は通ったが操作は記録されなかったもの",
    ),
];

pub fn rule_text(rule: &str, lang: Lang) -> &'static str {
    RULES.iter().find(|(k, _, _)| *k == rule).map_or("", |&(_, en, ja)| lang.pick(en, ja))
}

/// The reasons an operation was allowed (`Capture::basis`) other than a setting's name: always in English (report.json),
/// translated by [`basis_text`]
pub const BASIS_SNAPSHOT: &str = "pawtrail.snap";
pub const BASIS_FOLLOW_UP: &str = "follow-up of an earlier operation (rm -r, ...)";
const BASIS_VIA: (&str, &str) = ("a connection inside ", " (judged by that call)");
/// The detail of an operation of a process with the JS hook that the hook did not see
pub const STRACE_ONLY: &str = "seen only by strace: the JS hook was bypassed";

/// The reason an operation was allowed, in the language of the report
pub fn basis_text(basis: &str, lang: Lang) -> String {
    if lang == Lang::En {
        return basis.to_string();
    }
    if basis == BASIS_FOLLOW_UP {
        return "前の操作の続き(rm -r など)".into();
    }
    if let Some(op) = basis.strip_prefix(BASIS_VIA.0).and_then(|r| r.strip_suffix(BASIS_VIA.1)) {
        return format!("{op} の中の接続({op} の呼び出しで判定)");
    }
    basis.to_string()
}

/// A detail of a finding, in the language of the report
pub fn detail_text(detail: &str, lang: Lang) -> String {
    match (lang, detail) {
        (Lang::Ja, STRACE_ONLY) => "strace にだけ出た: JS フックの迂回".into(),
        _ => detail.to_string(),
    }
}
fn rule_index(rule: &str) -> usize {
    RULES.iter().position(|(k, _, _)| *k == rule).unwrap_or(usize::MAX)
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Finding {
    pub rule: &'static str,
    pub fail: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<&'static str>,
    /// For a new operation and an entry not seen: its number for `pawtrail accept` and `pawtrail prune`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub op: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub process: Option<String>,
    /// Up to 3 example targets (with {tmp}, {root}, ... put back)
    pub targets: Vec<String>,
    /// The function of the tool (`file#function`, relative to the root), `<runtime>` or `<command>`; the file of test
    /// code; file:line for a finding about a line
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site: Option<String>,
    /// Where in the site (file:line), the first time
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// The site's signature, as written
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    /// For a new operation: the entry that would explain it (what `pawtrail accept` adds); for an entry not seen: that entry
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<Entry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pkg: Option<String>,
    /// For operations of a process without the JS hook: the code that started that process (file:line)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    pub tests: Vec<String>,
    pub count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Every distinct call (target, test, arguments), up to CALLS_LIMIT; the report page shows them on demand
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<Call>,
    #[serde(rename = "callsOmitted", skip_serializing_if = "is_zero")]
    pub calls_omitted: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// One row of the list of everything captured: what happened, and why it passed or failed
#[derive(Serialize, Clone, Debug, Default)]
pub struct Capture {
    /// Where it was seen: the JS hook (with the stack) or only strace (a syscall)
    pub source: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<&'static str>,
    /// Why it passed: pawtrail.snap (an entry explained it), allow.tests, ignore, ...
    pub basis: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pkg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub process: Option<String>,
    pub ok: bool,
    pub ops: Vec<String>,
    pub targets: Vec<String>,
    pub tests: Vec<String>,
    pub count: usize,
    /// How many of them strace also saw (the syscall behind the JS call)
    pub confirmed: usize,
    /// Every distinct call (target, test, arguments), up to CALLS_LIMIT
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<Call>,
    #[serde(rename = "callsOmitted", skip_serializing_if = "is_zero")]
    pub calls_omitted: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Counts {
    pub total: usize,
    pub covered: usize,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub hook_events: usize,
    pub strace_events: usize,
    pub processes: usize,
    pub hooked_processes: usize,
    pub sinks: usize,
    /// The entries of the snapshot, and how many of them explained an operation of this run
    pub entries: usize,
    pub entries_seen: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<Counts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub functions: Option<Counts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branches: Option<Counts>,
    /// Operations of processes without the JS hook whose stack strace could not follow to the code that made them (the
    /// unwinder gave up): they are decided as operations of an unhooked process
    #[serde(rename = "cutStacks", skip_serializing_if = "is_zero")]
    pub cut_stacks: usize,
}

/// Maps a stack (strace -k) to its source frames, innermost first
pub type SymbolizeFn = dyn Fn(&[StackEntry]) -> Vec<SourceFrame>;

/// Who made an operation: the site (a function of the tool, `<runtime>`, `<command>`, or the file of test code), the
/// package or program it went through, where (file:line), the function's signature, and whether it is test code
#[derive(Clone, Debug, Default)]
struct Who {
    site: String,
    via: Option<String>,
    at: Option<String>,
    signature: Option<String>,
    test: bool,
}

/// An entry of the snapshot, and how many operations of the run it explained
#[derive(Serialize, Clone, Debug)]
pub struct SeenEntry {
    #[serde(flatten)]
    pub entry: Entry,
    pub count: usize,
}

pub struct VerifyInput<'a> {
    pub config: &'a Config,
    pub lint: &'a LintResult,
    /// The snapshot (empty when the tool has none yet)
    pub snapshot: &'a Snapshot,
    pub hook: Vec<HookRecord>,
    pub strace: Option<StraceResult>,
    pub vars: &'a VarList,
    /// Paths written by the audit itself (logs), not by the tool
    pub own_paths: Vec<String>,
    pub exit_code: Option<i64>,
    pub coverage: Option<&'a [FileCoverage]>,
    /// Records of the run that are missing or broken (the command line checks them): the audit cannot pass without them
    pub missing: Vec<String>,
    /// Maps strace -k stacks to source frames (default: the line tables of the binaries)
    pub symbolize: Option<&'a SymbolizeFn>,
    /// The functions of a source file (default: parsed from the file on disk)
    pub sites: Option<&'a SitesFn>,
}

pub struct Verified {
    pub findings: Vec<Finding>,
    pub captures: Vec<Capture>,
    pub summary: Summary,
    /// The snapshot's entries, with how often each was seen
    pub entries: Vec<SeenEntry>,
}

/// The pattern variables, in their order (the order decides which name is put back into a path)
pub struct VarList {
    pub list: Vec<(String, String)>,
    pub map: Vars,
}

pub const BUILTIN_VARS: [&str; 7] = ["tmp", "cwd", "root", "home", "node", "hosttmp", "coverage"];

/// The Node binary that runs the tests (the first `node` on PATH, links resolved: like Node's process.execPath)
pub fn node_path() -> String {
    let path = std::env::var("PATH").unwrap_or_default();
    for d in path.split(':').filter(|d| !d.is_empty()) {
        let p = format!("{d}/node");
        if let Some(real) = util::realpath(&p) {
            if std::fs::metadata(&real).is_ok_and(|m| m.is_file()) {
                return real;
            }
        }
    }
    "node".into()
}

pub fn default_vars(config: &Config, tmp: &str, coverage: &str) -> Result<VarList> {
    let mut list = vec![
        ("tmp".to_string(), canon(tmp)),
        ("coverage".to_string(), canon(coverage)),
        ("cwd".to_string(), config.root.clone()),
        ("root".to_string(), config.root.clone()),
        ("home".to_string(), util::home_dir()),
        ("node".to_string(), node_path()),
        ("hosttmp".to_string(), canon(&util::tmp_dir())),
    ];
    let mut map: Vars = list.iter().cloned().collect();
    for (k, v) in &config.vars {
        if BUILTIN_VARS.contains(&k.as_str()) {
            bail!("pawtrail.json: vars.{k} is a built-in variable");
        }
        let e = expand(v, &map).map_err(anyhow::Error::msg)?;
        map.insert(k.clone(), e.clone());
        match list.iter_mut().find(|(n, _)| n == k) {
            Some(slot) => slot.1 = e,
            None => list.push((k.clone(), e)),
        }
    }
    Ok(VarList { list, map })
}

/// Resolves symbolic links in the existing part of a path (strace reports kernel paths)
pub fn canon(p: &str) -> String {
    let mut head = p.to_string();
    let mut tail: Vec<String> = vec![];
    while head != "/" && !util::exists(&head) {
        tail.insert(0, basename(&head));
        head = dirname(&head);
    }
    if let Some(r) = util::realpath(&head) {
        head = r;
    }
    let mut parts: Vec<&str> = vec![&head];
    parts.extend(tail.iter().map(|s| s.as_str()));
    util::join(&parts)
}

/// Resolves a path the way the kernel does: links followed in order, `..` after them (realpath(3)); a missing tail is kept
/// (`..` and `.` in it are applied to what is resolved before them: `join` does that)
pub fn real_path(p: &str) -> String {
    if let Some(r) = util::realpath(p) {
        return r;
    }
    let d = dirname(p);
    if d == p {
        return p.to_string();
    }
    util::join(&[&real_path(&d), &basename(p)])
}

/// The directory resolved, the last part as given (operations on the entry itself: create, remove, rename, link). A last
/// part of `..` or `.` is applied to the resolved directory, as the kernel does
pub fn real_dir(p: &str) -> String {
    util::join(&[&real_path(&dirname(p)), &basename(p)])
}

/// Hook operations that open the file (strace reports them by the opened file's real path)
const OPENS: [&str; 5] = ["open", "writeFile", "appendFile", "createWriteStream", "copyFile"];
const DENIED_FS: [&str; 3] = ["EROFS", "EACCES", "EPERM"];
const DENIED_NET: [&str; 4] = ["ENETUNREACH", "EHOSTUNREACH", "EACCES", "EPERM"];

macro_rules! re {
    ($s:expr) => {{
        static RE: OnceLock<Regex> = OnceLock::new();
        RE.get_or_init(|| Regex::new($s).unwrap())
    }};
}

/// `s.slice(0, s.lastIndexOf(':'))` and `s.slice(s.lastIndexOf(':') + 1)`, as JavaScript does them (also without a colon)
fn split_port(s: &str) -> (String, String) {
    match s.rfind(':') {
        Some(i) => (s[..i].to_string(), s[i + 1..].to_string()),
        None => {
            let mut h: Vec<char> = s.chars().collect();
            h.pop();
            (h.into_iter().collect(), s.to_string())
        }
    }
}

/// Whether `covered` of `total` is below `min` percent (nothing to cover is not below)
fn below(covered: usize, total: usize, min: f64) -> bool {
    total > 0 && (covered as f64 / total as f64) * 100.0 < min
}

/// The prefix a mkdtemp call was given, if `target` ends like the directory it makes: six letters or digits after it
fn mkdtemp_prefix(target: &str) -> Option<String> {
    let chars: Vec<char> = target.chars().collect();
    (chars.len() > 6 && chars[chars.len() - 6..].iter().all(|c| c.is_ascii_alphanumeric())).then(|| chars[..chars.len() - 6].iter().collect())
}

/// Moves a list's cursor past the records confirmed already (they stay confirmed). Only a shortcut: a search of the
/// whole list for a record not confirmed finds the same one
fn skip_confirmed(cursor: &mut usize, list: &[usize], confirmed: &HashSet<usize>) {
    while *cursor < list.len() && confirmed.contains(&list[*cursor]) {
        *cursor += 1;
    }
}

/// Of a record found before (`a`) and another (`b`), the one earlier in its process
fn earlier(position: &HashMap<usize, usize>, a: Option<usize>, b: usize) -> Option<usize> {
    if a.is_none_or(|a| position[&b] < position[&a]) {
        Some(b)
    } else {
        a
    }
}

fn unbracket(s: &str) -> String {
    let s = s.strip_prefix('[').unwrap_or(s);
    s.strip_suffix(']').unwrap_or(s).to_string()
}

fn frames_of(r: &HookRecord) -> Vec<Frame> {
    let mut frames = parse_stack(r.stack.as_deref().unwrap_or(""));
    if let Some(v) = &r.via {
        frames.extend(parse_stack(&v.stack));
    }
    frames.into_iter().filter(|f| !is_internal(&f.file)).collect()
}

fn slice_utf16(s: &str, n: usize) -> String {
    let u: Vec<u16> = s.encode_utf16().take(n).collect();
    String::from_utf16_lossy(&u)
}

struct State {
    findings: Vec<Finding>,
    finding_keys: HashMap<String, usize>,
    captures: Vec<Capture>,
    capture_keys: HashMap<String, usize>,
    short_vars: Vec<(String, String)>,
    /// The same with {node} (for the targets of entries: the Node that runs the tests is not named in the reports' targets,
    /// but an entry must not depend on where it is installed)
    entry_vars: Vec<(String, String)>,
    /// Where each distinct call is in its row's list
    finding_calls: HashMap<usize, CallIndex>,
    capture_calls: HashMap<usize, CallIndex>,
}

/// The arguments of a hook record's call: `writeFile("utf8")` (the target and the data are left out by the hook)
fn js_params(r: &HookRecord) -> Option<String> {
    let op = r.op.as_deref().unwrap_or("?");
    Some(match r.params_text() {
        Some(t) => format!("{op}({})", t.strip_prefix('[').and_then(|t| t.strip_suffix(']')).unwrap_or(&t)),
        None => format!("{op}()"),
    })
}

/// The arguments of a syscall as strace printed them: `openat(AT_FDCWD</r>, "a", O_WRONLY|O_CREAT, 0666)`
fn sys_params(e: &SysEvent) -> Option<String> {
    // Masked when parsed, before being cut (again here: a cut string is left out)
    Some(format!("{}({})", e.syscall, crate::util::redact_strace(&e.args)))
}

/// Counts a call on its row: one entry per distinct (target, test, arguments)
fn add_call(calls: &mut Vec<Call>, omitted: &mut usize, index: &mut HashMap<(String, Option<String>, Option<String>), usize>, call: Call) {
    let key = (call.target.clone(), call.test.clone(), call.params.clone());
    if let Some(&j) = index.get(&key) {
        calls[j].count += 1;
    } else if calls.len() < CALLS_LIMIT {
        index.insert(key, calls.len());
        calls.push(call);
    } else {
        *omitted += 1;
    }
}

type CallIndex = HashMap<(String, Option<String>, Option<String>), usize>;

/// A target with the longest variable's value put back as the variable (`{tmp}/a`)
fn shorten(vars: &[(String, String)], t: &str) -> String {
    for (k, v) in vars {
        if v.chars().count() > 1 && (t == v || t.starts_with(&format!("{v}/"))) {
            return format!("{{{k}}}{}", &t[v.len()..]);
        }
    }
    t.to_string()
}

fn add_example(list: &mut Vec<String>, v: Option<String>) {
    if let Some(v) = v {
        if !list.contains(&v) && list.len() < 3 {
            list.push(v);
        }
    }
}

impl State {
    fn short(&self, t: &str) -> String {
        shorten(&self.short_vars, t)
    }

    /// Adds a finding (grouped by where it happened; the targets are examples)
    /// Adds a finding that is not an operation (a missing record, a coverage floor, ...): counted, no calls
    fn report(&mut self, f: Finding) {
        let i = self.finding_row(f, None);
        self.findings[i].count += 1;
    }

    /// Adds an operation's finding: counted, with its call (target, test, arguments) and examples
    fn report_call(&mut self, f: Finding, target: &str, test: Option<&str>, params: Option<String>) {
        let short = self.short(target);
        let i = self.finding_row(f, Some(target));
        let cur = &mut self.findings[i];
        cur.count += 1;
        let call = Call { target: short.clone(), test: test.map(String::from), params, count: 1 };
        add_call(&mut cur.calls, &mut cur.calls_omitted, self.finding_calls.entry(i).or_default(), call);
        add_example(&mut cur.targets, Some(short));
        add_example(&mut cur.tests, test.map(String::from));
    }

    /// The row of a finding: grouped by where it happened (the targets are examples)
    fn finding_row(&mut self, f: Finding, target: Option<&str>) -> usize {
        let o = |s: &Option<String>| s.clone().unwrap_or_default();
        // The detail is part of what a finding is: coverage below two floors, or two missing records, are two findings
        let key = [
            f.rule.to_string(),
            o(&f.detail),
            o(&f.kind),
            o(&f.op),
            o(&f.site),
            o(&f.pkg),
            // (a new operation is one row per entry it would add, wherever its process was started)
            if f.entry.is_some() { String::new() } else { o(&f.origin) },
            f.entry.as_ref().map(|e| e.target.clone()).unwrap_or_default(),
            if f.site.is_some() { String::new() } else { o(&f.process) },
            if f.site.is_some() || f.process.is_some() { String::new() } else { target.unwrap_or("").to_string() },
        ]
        .join("\0");
        *self.finding_keys.entry(key).or_insert_with(|| {
            self.findings.push(f);
            self.findings.len() - 1
        })
    }

    /// Adds the operation to the list of captures (grouped like the findings); returns the row
    fn capture_call(&mut self, mut c: Capture, op: Option<&str>, target: &str, test: Option<&str>, params: Option<String>) -> usize {
        // Test code is grouped by file (what the tests set up is not what is reviewed); the tool's own code by function
        // and operation
        let by_file = c.basis == "allow.tests";
        let o = |s: &Option<String>| s.clone().unwrap_or_default();
        let key = [
            c.source.to_string(),
            c.rule.unwrap_or("").to_string(),
            c.basis.clone(),
            c.kind.clone(),
            if by_file { String::new() } else { op.unwrap_or("").to_string() },
            o(&c.site),
            o(&c.pkg),
            o(&c.origin),
            if c.site.is_some() { String::new() } else { o(&c.process) },
        ]
        .join("\0");
        let short = self.short(target);
        c.ok = c.rule.is_none();
        let i = *self.capture_keys.entry(key).or_insert_with(|| {
            self.captures.push(c);
            self.captures.len() - 1
        });
        let cur = &mut self.captures[i];
        cur.count += 1;
        if let Some(op) = op {
            if !cur.ops.iter().any(|x| x == op) {
                cur.ops.push(op.to_string());
            }
        }
        let call = Call { target: short.clone(), test: test.map(String::from), params, count: 1 };
        add_call(&mut cur.calls, &mut cur.calls_omitted, self.capture_calls.entry(i).or_default(), call);
        add_example(&mut cur.targets, Some(short));
        add_example(&mut cur.tests, test.map(String::from));
        i
    }
}

pub fn verify(input: &VerifyInput) -> Result<Verified> {
    let config = input.config;
    let lint = input.lint;
    let snapshot = input.snapshot;
    let vars = &input.vars.map;
    let root = config.root.as_str();
    let mut short_vars: Vec<(String, String)> = input.vars.list.iter().filter(|(k, _)| k != "cwd" && k != "node").cloned().collect();
    short_vars.sort_by_key(|v| std::cmp::Reverse(v.1.encode_utf16().count()));
    let mut entry_vars: Vec<(String, String)> = input.vars.list.iter().filter(|(k, _)| k != "cwd").cloned().collect();
    entry_vars.sort_by_key(|v| std::cmp::Reverse(v.1.encode_utf16().count()));
    let mut st = State {
        finding_calls: HashMap::new(),
        capture_calls: HashMap::new(),
        findings: vec![],
        finding_keys: HashMap::new(),
        captures: vec![],
        capture_keys: HashMap::new(),
        short_vars,
        entry_vars,
    };

    let rel = |f: &Frame| format!("{}:{}", relative(root, &f.file), f.line);
    let test_dirs: Vec<String> = config.tests.iter().map(|t| format!("{}/", util::resolve(&[root, t]))).collect();
    let is_test = |file: &str| test_dirs.iter().any(|d| file.starts_with(d.as_str()));
    let allowed = |a: &Allow, kind: &str, target: &str| matches_any(kind, a.get(kind), target, vars).map_err(anyhow::Error::msg);
    let own = |target: &str| input.own_paths.iter().any(|p| target == p || target.starts_with(&format!("{p}/")));

    // The functions of the tool's files, each file parsed once
    let sites = RefCell::new(SiteCache::with(input.sites));
    let absolute = |file: &str| if file.starts_with('/') { file.to_string() } else { util::join(&[root, file]) };
    // The tool's code at a frame: its site (`file#function`), where (`file:line`) and the function's signature
    let tool_at = |f: &Frame, via: Option<String>| -> Who {
        let file = absolute(&f.file);
        let line = f.line.max(0) as usize;
        let mut sites = sites.borrow_mut();
        let signature = sites.sites(&file).function_at(line).map(|x| x.signature.clone());
        Who { site: sites.site(&file, &relative(root, &file), line), via, at: Some(rel(f)), signature, test: false }
    };
    // Test code at a frame: by its file (what the tests set up is not what is reviewed)
    let test_at = |f: &Frame| Who { site: relative(root, &absolute(&f.file)), via: None, at: Some(rel(f)), signature: None, test: true };
    // Who made a hook record's operation: the innermost frame outside the packages (the tool's or the tests'), through the
    // package of the innermost frame if it is in one
    let js_who = |r: &HookRecord| -> Who {
        let frames = frames_of(r);
        let pkg = frames.first().and_then(|f| package_of(&f.file));
        match frames.iter().find(|f| package_of(&f.file).is_none()) {
            Some(f) if is_test(&f.file) => test_at(f),
            Some(f) => tool_at(f, pkg),
            None => Who { site: RUNTIME.into(), via: pkg, ..Who::default() },
        }
    };

    // How many operations each entry explained
    let seen = RefCell::new(vec![0usize; snapshot.entries.len()]);
    // The verdict on an operation: the rule it broke (if any) and what it passed by
    let judge = |who: &Who, kind: &str, target: &str| -> Result<(Option<&'static str>, String)> {
        if who.test {
            return Ok(if allowed(&config.allow.tests, kind, target)? { (None, "allow.tests".into()) } else { (Some("test-not-allowed"), String::new()) });
        }
        let explaining = snapshot.explaining(&who.site, kind, who.via.as_deref(), target, vars)?;
        if explaining.is_empty() {
            return Ok((Some("new"), String::new()));
        }
        for i in explaining {
            seen.borrow_mut()[i] += 1;
        }
        Ok((None, BASIS_SNAPSHOT.into()))
    };
    // The prefixes of the run's mkdtemp calls (the hook records the prefix): the directories they made have a random part
    let mkdtemp_prefixes: Vec<String> = input
        .hook
        .iter()
        .filter(|r| r.kind == "fs.write" && r.op.as_deref() == Some("mkdtemp"))
        .filter_map(|r| r.target.as_deref().filter(|t| t.starts_with('/')))
        .map(|t| shorten(&st.entry_vars, &real_dir(t)))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    // The finding of an operation that broke a rule: a new one carries the entry that would explain it
    let finding = |st: &State, who: &Who, rule: &'static str, kind: &str, target: &str, base: Finding| -> Finding {
        let entry = (rule == "new").then(|| Entry {
            site: who.site.clone(),
            kind: kind.into(),
            via: who.via.clone(),
            target: generalize(kind, &shorten(&st.entry_vars, target), &mkdtemp_prefixes, &config.generalize),
            reason: None,
        });
        Finding {
            rule,
            fail: true,
            kind: Some(kind.into()),
            op: if entry.is_some() { None } else { base.op.clone() },
            site: Some(who.site.clone()),
            at: who.at.clone(),
            pkg: who.via.clone(),
            signature: who.signature.clone(),
            entry,
            ..base
        }
    };

    // --- JS hook records ---
    let mut records = input.hook.clone();
    // The hook records the process ids of the sandbox's PID namespace; strace's lines use its own
    if let Some(ns) = input.strace.as_ref().map(|s| &s.ns_pids).filter(|m| !m.is_empty()) {
        for r in records.iter_mut() {
            if let Some(&host) = ns.get(&r.pid) {
                r.pid = host;
            }
        }
    }
    let mut hooked: HashSet<i64> = HashSet::new();
    let mut by_pid: Vec<(i64, Vec<usize>)> = vec![];
    let mut pid_index: HashMap<i64, usize> = HashMap::new();
    for (i, r) in records.iter_mut().enumerate() {
        if r.kind == "start" {
            hooked.insert(r.pid);
            continue;
        }
        // strace shows what the kernel saw: an opened file by its real path (links resolved, from -y), the other operations
        // (create, remove, rename, link) by the path as given with only the directory resolved. Resolve the hook's path alike
        if let Some(t) = &r.target {
            if t.starts_with('/') && r.kind == "fs.write" {
                r.target = Some(if OPENS.contains(&r.op.as_deref().unwrap_or("")) { real_path(t) } else { real_dir(t) });
            }
        }
        if let Some(f) = &r.from {
            if f.starts_with('/') {
                r.from = Some(real_dir(f));
            }
        }
        let j = *pid_index.entry(r.pid).or_insert_with(|| {
            by_pid.push((r.pid, vec![]));
            by_pid.len() - 1
        });
        by_pid[j].1.push(i);
    }
    // The capture row of each hook record (strace marks it confirmed)
    let mut row_of: HashMap<usize, usize> = HashMap::new();
    let mut hook_events = 0;
    for (_, list) in by_pid.iter_mut() {
        list.sort_by(|&a, &b| records[a].seq.partial_cmp(&records[b].seq).unwrap_or(std::cmp::Ordering::Equal));
        for (pos, &ri) in list.iter().enumerate() {
            let r = &records[ri];
            let kind = r.kind.as_str();
            let target = r.target.clone().unwrap_or_default();
            if kind == "fs.write" && own(&target) {
                continue; // the audit's own logs
            }
            // The single removals and copies inside rm -r / cp -r belong to that call (recorded with the directory)
            if kind == "fs.write" && re!(r"node:internal/fs/(rimraf|cp/)").is_match(r.stack.as_deref().unwrap_or("")) {
                continue;
            }
            hook_events += 1;
            let who = js_who(r);
            // Decide: the rule it broke (if any) and what it passed by
            let (rule, basis) = if allowed(&config.ignore, kind, &target)? {
                (None, "ignore".to_string())
            } else if let (Some(via), "net") = (&r.via, kind) {
                (None, format!("{}{}{}", BASIS_VIA.0, via.op, BASIS_VIA.1))
            } else if frames_of(r).is_empty()
                && kind == "fs.write"
                && list[..pos].iter().any(|&pi| {
                    let p = &records[pi];
                    p.kind == "fs.write" && p.target.as_deref().is_some_and(|pt| !pt.is_empty() && (target == pt || target.starts_with(&format!("{pt}/"))))
                })
            {
                // Only runtime frames, below a path written before: a follow-up of an earlier operation (rm -r removing
                // the children)
                (None, BASIS_FOLLOW_UP.to_string())
            } else {
                judge(&who, kind, &target)?
            };
            if let Some(rule) = rule {
                let f = finding(&st, &who, rule, kind, &target, Finding { op: r.op.clone(), ..Default::default() });
                st.report_call(f, &target, r.test.as_deref(), js_params(r));
            }
            let c = Capture { source: "js", rule, basis, kind: kind.into(), site: Some(who.site), at: who.at, pkg: who.via, ..Default::default() };
            let row = st.capture_call(c, r.op.as_deref(), &target, r.test.as_deref(), js_params(r));
            row_of.insert(ri, row);
        }
    }

    // --- strace records ---
    let mut strace_events = 0;
    let mut cut_stacks = 0;
    let by_pid_map: HashMap<i64, &Vec<usize>> = by_pid.iter().map(|(p, l)| (*p, l)).collect();
    let empty: Vec<usize> = vec![];
    let hook_of = |pid: i64| -> &Vec<usize> { by_pid_map.get(&pid).copied().unwrap_or(&empty) };
    if let Some(strace) = &input.strace {
        // The program and its script (not the pid or the varying arguments), so the rows group by what ran
        let describe = |st: &State, p: Option<&Proc>| -> String {
            let Some(p) = p else { return "?".into() };
            let argv = p.argv.clone().unwrap_or_else(|| vec![p.exe.clone().unwrap_or_else(|| "?".into())]);
            let mut script = argv.iter().skip(1).find(|a| !a.starts_with('-')).cloned();
            if let Some(i) = argv.iter().position(|a| a == "-e") {
                script = Some(format!("-e {}", argv.get(i + 1).map_or("undefined", |s| s.as_str())));
            }
            let exe = p.exe.clone().or_else(|| argv.first().cloned()).unwrap_or_default();
            let text = format!("{}{}", basename(&exe), script.map(|s| format!(" {s}")).unwrap_or_default());
            slice_utf16(&st.short(&text), 120)
        };
        // The program that made a syscall, by its name (`git`): the `via` of the operations of a process without the hook
        let program = |e: &SysEvent| basename(e.program.as_deref().unwrap_or("?"));
        let mut start_test: HashMap<i64, Option<String>> = HashMap::new();
        for r in &records {
            if r.kind == "start" {
                start_test.insert(r.pid, r.test.clone());
            }
        }
        let start_test_of = |pid: i64| start_test.get(&pid).cloned().flatten();
        // The hook record of the parent that started process p (matched by program and arguments)
        let origin_of = |p: Option<&Proc>| -> Option<usize> {
            let p = p?;
            let parent = p.parent.filter(|&x| x != 0)?;
            let exe = p.exe.as_ref()?;
            let cands: Vec<usize> = hook_of(parent)
                .iter()
                .copied()
                .filter(|&i| records[i].kind == "exec" && records[i].target.as_deref().is_some_and(|t| !t.is_empty() && basename(t) == basename(exe)))
                .collect();
            cands
                .iter()
                .copied()
                .find(|&i| match (&records[i].args, &p.argv) {
                    // The hook masks secrets in the arguments it records; strace's are masked alike to compare
                    (Some(a), Some(av)) => a.join("\0") == av.iter().skip(1).map(|x| crate::util::redact(x)).collect::<Vec<_>>().join("\0"),
                    _ => false,
                })
                .or(cands.first().copied())
        };
        // The hook records a syscall may stand for, in lists by process and key, so that a syscall is compared with a few
        // lists, not with every record of its process. What a call may touch: the path itself (exact); mkdtemp the directory
        // it creates (the path less the 6 random characters); rm/cp -r what is below (an ancestor of the path); mkdir -p the
        // parents (the record listed under each of its ancestors). Each list keeps the order of the process's records (by seq)
        #[derive(Hash, PartialEq, Eq, Clone)]
        enum Key {
            Exact(i64, String),
            Mkdtemp(i64, String),
            Below(i64, String),
            Parent(i64, String),
            Net(i64, String),
            Exec(i64, String),
        }
        let ancestors = |p: &str| -> Vec<String> {
            let mut out = vec![];
            let mut cur = p.trim_end_matches('/');
            while let Some(i) = cur.rfind('/') {
                cur = &cur[..i];
                if cur.is_empty() {
                    break;
                }
                out.push(cur.to_string());
            }
            out
        };
        let mut lists: HashMap<Key, Vec<usize>> = HashMap::new();
        for (pid, list) in &by_pid {
            for &i in list {
                let r = &records[i];
                let Some(t) = r.target.as_deref().filter(|t| !t.is_empty()) else { continue };
                match r.kind.as_str() {
                    "fs.write" => {
                        lists.entry(Key::Exact(*pid, t.into())).or_default().push(i);
                        match r.op.as_deref() {
                            Some("mkdtemp") => lists.entry(Key::Mkdtemp(*pid, t.into())).or_default().push(i),
                            Some("rm" | "rmdir" | "cp") => lists.entry(Key::Below(*pid, t.into())).or_default().push(i),
                            Some("mkdir") => {
                                for a in ancestors(t) {
                                    lists.entry(Key::Parent(*pid, a)).or_default().push(i);
                                }
                            }
                            _ => {}
                        }
                    }
                    "net" => {
                        let port = if t.starts_with("unix:") { t.to_string() } else { split_port(t).1 };
                        lists.entry(Key::Net(*pid, port)).or_default().push(i);
                    }
                    "exec" => lists.entry(Key::Exec(*pid, basename(t))).or_default().push(i),
                    _ => {}
                }
            }
        }
        let position: HashMap<usize, usize> = by_pid.iter().flat_map(|(_, l)| l.iter().enumerate().map(|(pos, &i)| (i, pos))).collect();
        // The lists for a syscall, and for net the condition on each record (the host)
        let keys_of = |e: &SysEvent, owner: i64| -> Vec<Key> {
            match e.kind {
                "fs.write" => {
                    let mut keys = vec![Key::Exact(owner, e.target.clone())];
                    if e.syscall.starts_with("mkdir") {
                        if let Some(prefix) = mkdtemp_prefix(&e.target) {
                            keys.push(Key::Mkdtemp(owner, prefix));
                        }
                        keys.push(Key::Parent(owner, e.target.clone()));
                    }
                    keys.extend(ancestors(&e.target).into_iter().map(|a| Key::Below(owner, a)));
                    keys
                }
                "net" => vec![Key::Net(owner, if e.target.starts_with("unix:") { e.target.clone() } else { split_port(&e.target).1 })],
                _ => vec![Key::Exec(owner, basename(&e.target))],
            }
        };
        let net_matches = |e: &SysEvent, i: usize| -> bool {
            if e.kind != "net" {
                return true;
            }
            let Some(t) = records[i].target.as_deref() else { return false };
            // (a unix socket is listed by its whole path, so a record in its list is that socket)
            let ip = re!(r"(?i)^(\d+\.\d+\.\d+\.\d+|\[?[0-9a-f:]+\]?)$");
            let (host, _) = split_port(t);
            let (e_host, _) = split_port(&e.target);
            !ip.is_match(&host) || unbracket(&host) == unbracket(&e_host) || host == "localhost"
        };
        // Where each list's records stop being confirmed already: confirmed records stay confirmed, so the lists are read from
        // there on and a run of repeated writes to one path costs one step each
        let mut cursors: HashMap<Key, usize> = HashMap::new();
        // The hook record behind a syscall: the first one not matched yet (repeated writes to the same path), else the first
        let mut pick = |e: &SysEvent, owner: i64, confirmed: &HashSet<usize>| -> Option<usize> {
            let mut fresh: Option<usize> = None;
            let mut first: Option<usize> = None;
            for key in keys_of(e, owner) {
                let Some(list) = lists.get(&key) else { continue };
                let c = cursors.entry(key).or_insert(0);
                skip_confirmed(c, list, confirmed);
                if let Some(&i) = list[*c..].iter().find(|&&i| !confirmed.contains(&i) && net_matches(e, i)) {
                    fresh = earlier(&position, fresh, i);
                }
                if let Some(&i) = list.iter().find(|&&i| net_matches(e, i)) {
                    first = earlier(&position, first, i);
                }
            }
            fresh.or(first)
        };
        let mut confirmed_recs: HashSet<usize> = HashSet::new();
        let mut symbolizer = Symbolizer::default();
        // The source frames of each physical frame of a stack (an address, and the functions inlined there, innermost first)
        let mut source_frames = |stack: &[StackEntry]| -> Vec<Vec<SourceFrame>> {
            stack
                .iter()
                .enumerate()
                .map(|(i, e)| match input.symbolize {
                    Some(f) => f(std::slice::from_ref(e)),
                    None => symbolizer.frames(e, i > 0),
                })
                .collect()
        };
        // Line tables of other programs (Node's libuv, a C library built with debug info): not the tool's code, nor a crate
        let root_prefix = format!("{}/", root.trim_end_matches('/'));
        let foreign = |f: &SourceFrame| origin(&f.file) == Origin::Own && !f.file.starts_with(&root_prefix);
        let in_test_code =
            |f: &SourceFrame| is_test(&f.file) || lint.test_code.iter().any(|(file, a, b)| *file == f.file && f.line >= *a as i64 && f.line <= *b as i64);
        let frame = |f: &SourceFrame| Frame { file: f.file.clone(), line: f.line };
        for e0 in &strace.events {
            let mut e = e0.clone();
            // Paths as the kernel resolved them: an opened file was decoded by -y (already real); the rest is resolved here
            if e.kind == "fs.write" && !(e.syscall.starts_with("open") && e.ok) {
                e.target = real_dir(&e.target);
            }
            if e.kind == "fs.write" && own(&e.target) {
                continue;
            }
            // exec belongs to the parent (the process that started the program)
            let owner = if e.kind == "exec" { strace.procs.get(&e.pid).and_then(|p| p.parent).unwrap_or(e.pid) } else { e.pid };
            let errno = e.errno.as_deref().unwrap_or("");
            let denied = !e.ok && if e.kind == "fs.write" { DENIED_FS.contains(&errno) } else { DENIED_NET.contains(&errno) };
            if !e.ok && !denied {
                continue; // failed without effect (ENOENT, EEXIST, ...)
            }
            strace_events += 1;
            let p = strace.procs.get(&owner);
            let process = describe(&st, p);
            // A process without the JS hook, but with stacks (strace -k): the frames outside the standard library, innermost
            // first. An exec: where the child was started (its own stack after a fork, else the parent's at the spawn)
            //
            // With the frames, the test code at the first physical frame outside the standard library, if there is some: in
            // an optimized build the line tables may put the call inside a dependency's code inlined into a test (a
            // `json!(..).to_string()` next to it), but test code is never inlined into a dependency, so the call is the test's
            let rust: Option<(Vec<SourceFrame>, Option<SourceFrame>)> = if hooked.contains(&owner) || (e.stack.is_empty() && e.kind != "exec") {
                None
            } else {
                let mut stacks = vec![&e.stack];
                if e.kind == "exec" {
                    stacks.extend(strace.procs.get(&e.pid).map(|c| c.spawn_stacks.iter().collect::<Vec<_>>()).unwrap_or_default());
                }
                stacks.into_iter().find_map(|s| {
                    let keep = |f: &SourceFrame| origin(&f.file) != Origin::Std && !foreign(f);
                    let groups: Vec<Vec<SourceFrame>> = source_frames(s).into_iter().map(|g| g.into_iter().filter(keep).collect::<Vec<_>>()).collect();
                    let test =
                        groups.iter().find(|g| !g.is_empty()).and_then(|g| g.iter().find(|f| origin(&f.file) == Origin::Own && in_test_code(f)).cloned());
                    let frames: Vec<SourceFrame> = groups.into_iter().flatten().collect();
                    (!frames.is_empty()).then_some((frames, test))
                })
            };
            // Who made it, by those frames like for the JS hook's: the innermost frame of the tool's code (or of the tests'),
            // through the crate of the innermost frame if it is in one
            let rust_who = rust.as_ref().map(|(frames, test)| {
                let via = match origin(&frames[0].file) {
                    Origin::Crate(c) => Some(c),
                    _ => None,
                };
                let inner = frames.iter().find(|f| origin(&f.file) == Origin::Own);
                match (test, inner) {
                    (Some(t), _) => test_at(&frame(t)),
                    (None, Some(f)) if in_test_code(f) => test_at(&frame(f)),
                    (None, Some(f)) => tool_at(&frame(f), via),
                    (None, None) => Who { site: RUNTIME.into(), via, ..Who::default() },
                }
            });
            // The hook record behind a syscall: one not matched yet if there is one (repeated writes to the same path)
            let matched = if hooked.contains(&owner) { pick(&e, owner, &confirmed_recs) } else { None };
            if rust.is_none() && !hooked.contains(&owner) && e.stack_cut {
                cut_stacks += 1;
            }
            // Where a process without the hook was started: the hook record of its start, else the stacks of the spawn (a
            // Rust process started it); else where the process that started it was started, up the tree (bwrap started by
            // a test, then the process bwrap starts)
            let (mut origin, mut origin_frame): (Option<usize>, Option<Frame>) = (None, None);
            let mut cur = owner;
            for _ in 0..64 {
                if hooked.contains(&cur) {
                    break;
                }
                let q = strace.procs.get(&cur);
                if let Some(o) = origin_of(q) {
                    origin = Some(o);
                    origin_frame = frames_of(&records[o]).into_iter().find(|f| package_of(&f.file).is_none());
                    break;
                }
                origin_frame = q.and_then(|q| {
                    q.spawn_stacks.iter().find_map(|s| {
                        source_frames(s).into_iter().flatten().find(|f| crate::symbolize::origin(&f.file) == Origin::Own && !foreign(f)).map(|f| frame(&f))
                    })
                });
                match q.and_then(|q| q.parent).filter(|&x| x != 0) {
                    Some(parent) if origin_frame.is_none() => cur = parent,
                    _ => break,
                }
            }
            let origin_site = origin_frame.as_ref().map(rel);
            // Who made it: by its own frames, by the hook record behind it, by the code that started its process (with the
            // program in `via`), or by none of the tool's code
            let who = if let Some(w) = &rust_who {
                w.clone()
            } else if let Some(m) = matched {
                js_who(&records[m])
            } else if hooked.contains(&owner) {
                Who { site: RUNTIME.into(), ..Who::default() }
            } else {
                match &origin_frame {
                    Some(f) if is_test(&f.file) || in_test_code(&SourceFrame { file: f.file.clone(), line: f.line }) => test_at(f),
                    Some(f) => tool_at(f, Some(program(&e))),
                    None => Who { site: COMMAND.into(), via: Some(program(&e)), ..Who::default() },
                }
            };
            let test = matched
                .and_then(|m| records[m].test.clone())
                .or_else(|| start_test_of(owner))
                .or_else(|| origin.and_then(|o| records[o].test.clone()))
                .or_else(|| p.and_then(|p| p.parent).and_then(start_test_of));
            let test = test.as_deref();
            let base_f = Finding {
                source: Some("strace"),
                op: Some(e.syscall.clone()),
                process: Some(process.clone()),
                origin: origin_site.clone(),
                ..Default::default()
            };
            let base_c = Capture { source: "strace", kind: e.kind.into(), process: Some(process.clone()), origin: origin_site.clone(), ..Default::default() };
            let op = Some(e.syscall.as_str());
            let ignored = allowed(&config.ignore, e.kind, &e.target)?;
            if denied && !ignored {
                let f = Finding {
                    rule: "sandbox-denied",
                    fail: true,
                    kind: Some(e.kind.into()),
                    detail: e.errno.clone(),
                    site: Some(who.site.clone()),
                    at: who.at.clone(),
                    pkg: who.via.clone(),
                    ..base_f
                };
                st.report_call(f, &e.target, test, sys_params(&e));
                let c = Capture { rule: Some("sandbox-denied"), site: Some(who.site), at: who.at, pkg: who.via, ..base_c };
                st.capture_call(c, op, &e.target, test, sys_params(&e));
                continue;
            }
            if ignored {
                st.capture_call(Capture { basis: "ignore".into(), ..base_c }, op, &e.target, test, sys_params(&e));
                continue;
            }
            if rust_who.is_none() {
                if let Some(m) = matched {
                    // Seen by the JS hook too: counted on that row
                    if let Some(&row) = row_of.get(&m) {
                        if !confirmed_recs.contains(&m) {
                            st.captures[row].confirmed += 1;
                        }
                    }
                    confirmed_recs.insert(m);
                    continue;
                }
            }
            // A Rust process, an operation the JS hook did not see, or a process without the hook
            let (rule, basis) = judge(&who, e.kind, &e.target)?;
            let detail = (rust_who.is_none() && hooked.contains(&owner)).then(|| STRACE_ONLY.to_string());
            if let Some(rule) = rule {
                let f = finding(&st, &who, rule, e.kind, &e.target, Finding { detail: detail.clone(), ..base_f });
                st.report_call(f, &e.target, test, sys_params(&e));
            }
            let c = Capture { rule, basis, site: Some(who.site), at: who.at, pkg: who.via, ..base_c };
            st.capture_call(c, op, &e.target, test, sys_params(&e));
        }
    }

    for m in &input.missing {
        st.report(Finding { rule: "records-missing", fail: true, detail: Some(m.clone()), ..Default::default() });
    }
    if let Some(code) = input.exit_code.filter(|&c| c != 0) {
        st.report(Finding { rule: "tests-failed", fail: true, detail: Some(format!("exit code {code}")), ..Default::default() });
    }

    let pct = |c: usize, t: usize| util::to_fixed1(c as f64 / t as f64 * 100.0);
    let fmt_num = |n: f64| format!("{n}");
    let (mut lines, mut functions, mut branches) = (None, None, None);
    let min = &config.coverage;
    // Measured: V8 reported at least one of the sources (no coverage files, broken ones, or ones about other scripts only
    // measure nothing)
    let measured = input.coverage.is_some_and(|c| c.iter().any(|f| !f.not_loaded));
    if !measured && (min.lines.is_some() || min.functions.is_some() || min.branches.is_some()) {
        let detail = match input.coverage {
            None => "no coverage was recorded (it is measured for JavaScript and TypeScript sources run by Node)".to_string(),
            Some(_) => "the coverage files measured none of the sources (unreadable, or about other scripts only)".to_string(),
        };
        st.report(Finding { rule: "coverage-missing", fail: true, detail: Some(detail), ..Default::default() });
    }
    if let Some(cov) = input.coverage {
        let total: usize = cov.iter().map(|c| c.lines).sum();
        let hit: usize = cov.iter().map(|c| c.covered).sum();
        lines = Some(Counts { total, covered: hit });
        let f = Counts { total: cov.iter().map(|c| c.functions.total).sum(), covered: cov.iter().map(|c| c.functions.covered).sum() };
        let b = Counts { total: cov.iter().map(|c| c.branches.total).sum(), covered: cov.iter().map(|c| c.branches.covered).sum() };
        for (name, got, want) in [("functions", &f, config.coverage.functions), ("branches", &b, config.coverage.branches)] {
            if let Some(want) = want {
                if below(got.covered, got.total, want) {
                    let detail = format!("{name} {}% < {}%", pct(got.covered, got.total), fmt_num(want));
                    st.report(Finding { rule: "coverage-below", fail: true, detail: Some(detail), ..Default::default() });
                }
            }
        }
        for c in cov {
            for pr in &c.problems {
                let site = format!("{}:{}", relative(root, &c.file), pr.line);
                st.report(Finding { rule: "coverage-ignore-invalid", fail: true, site: Some(site), detail: Some(pr.message.clone()), ..Default::default() });
            }
        }
        if let Some(min) = config.coverage.lines {
            if below(hit, total, min) {
                let detail = format!("lines {}% < {}%", pct(hit, total), fmt_num(min));
                st.report(Finding { rule: "coverage-below", fail: true, detail: Some(detail), ..Default::default() });
            }
        }
        functions = Some(f);
        branches = Some(b);
    }

    // Entries of the snapshot no operation matched (the tests may not have reached them)
    let seen = seen.into_inner();
    for (e, _) in snapshot.entries.iter().zip(&seen).filter(|(_, n)| **n == 0) {
        let f = Finding {
            rule: "not-seen",
            kind: Some(e.kind.clone()),
            site: Some(e.site.clone()),
            pkg: e.via.clone(),
            targets: vec![e.target.clone()],
            detail: e.reason.clone(),
            entry: Some(e.clone()),
            ..Default::default()
        };
        st.report(f);
    }
    // Sinks in functions with no entry of their kind: code that may make an operation the tests never made. With line
    // coverage: were their lines run at all? (dynamic: only coverage can tell)
    let by_file: HashMap<&str, &FileCoverage> = input.coverage.unwrap_or(&[]).iter().map(|c| (c.file.as_str(), c)).collect();
    for k in &lint.sinks {
        let site = sites.borrow_mut().site(&k.file, &relative(root, &k.file), k.line);
        // (an entry, or a new operation that will be one)
        let new = |f: &Finding| f.rule == "new" && f.site.as_deref() == Some(&site) && f.kind.as_deref() == Some(k.kind);
        if snapshot.entries.iter().any(|e| e.site == site && e.kind == k.kind) || st.findings.iter().any(new) {
            continue;
        }
        let run = by_file.get(k.file.as_str()).map(|c| !c.not_loaded && !c.uncovered.contains(&k.line));
        if k.kind == "dynamic" && run != Some(false) {
            continue; // not recorded at run time; without coverage, unknown
        }
        let f = Finding {
            rule: if run == Some(true) { "executed-unrecorded" } else { "uncovered" },
            kind: Some(k.kind.to_string()),
            site: Some(site),
            at: Some(format!("{}:{}", relative(root, &k.file), k.line)),
            detail: Some(k.api.clone()),
            ..Default::default()
        };
        st.report(f);
    }

    let mut findings = st.findings;
    findings.sort_by(|a, b| {
        rule_index(a.rule)
            .cmp(&rule_index(b.rule))
            .then_with(|| js_cmp(a.site.as_deref().unwrap_or(""), b.site.as_deref().unwrap_or("")))
            .then_with(|| a.entry.as_ref().map(Entry::key).cmp(&b.entry.as_ref().map(Entry::key)))
    });
    // The numbers `pawtrail accept` and `prune` take: the new operations, then the entries not seen
    for (n, f) in findings.iter_mut().filter(|f| f.entry.is_some()).enumerate() {
        f.number = Some(n + 1);
    }
    // Failures first, then by what allowed them (the snapshot, tests, ...)
    let basis_order = |c: &Capture| {
        if c.rule.is_some() {
            0
        } else if c.basis == BASIS_SNAPSHOT {
            1
        } else if c.basis == "allow.tests" {
            3
        } else {
            4
        }
    };
    let mut captures = st.captures;
    let place = |c: &Capture| c.site.clone().or_else(|| c.process.clone()).unwrap_or_default();
    captures.sort_by(|a, b| {
        basis_order(a)
            .cmp(&basis_order(b))
            .then_with(|| js_cmp(&a.basis, &b.basis))
            .then_with(|| js_cmp(&place(a), &place(b)))
            .then_with(|| js_cmp(&a.kind, &b.kind))
    });
    let entries: Vec<SeenEntry> = snapshot.entries.iter().zip(&seen).map(|(e, &count)| SeenEntry { entry: e.clone(), count }).collect();
    Ok(Verified {
        findings,
        captures,
        summary: Summary {
            hook_events,
            strace_events,
            processes: input.strace.as_ref().map_or(0, |s| s.procs.values().filter(|p| !p.sandbox).count()),
            hooked_processes: hooked.len(),
            sinks: lint.sinks.len(),
            entries: entries.len(),
            entries_seen: entries.iter().filter(|e| e.count > 0).count(),
            lines,
            functions,
            branches,
            cut_stacks,
        },
        entries,
    })
}

pub fn read_hook_logs(dir: &str) -> Result<Vec<HookRecord>> {
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir(dir) else { return Ok(out) };
    let mut names: Vec<String> = rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort_by(|a, b| js_cmp(a, b));
    for f in names {
        if !f.ends_with(".jsonl") {
            continue;
        }
        let text = std::fs::read_to_string(format!("{dir}/{f}"))?;
        for line in text.split('\n') {
            if !util::js_trim(line).is_empty() {
                out.push(serde_json::from_str(line).map_err(|e| anyhow::anyhow!("{dir}/{f}: {e}"))?);
            }
        }
    }
    Ok(out)
}

pub fn read_strace(file: &str, cwd: &str) -> Option<StraceResult> {
    let bytes = std::fs::read(file).ok()?;
    Some(parse_strace(&String::from_utf8_lossy(&bytes), cwd))
}
