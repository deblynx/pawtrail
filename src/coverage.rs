//! Line, function and branch coverage from V8's coverage output (NODE_V8_COVERAGE). Offsets are
//! UTF-16 code units, as V8 (and JavaScript strings) count them.
//!
//! Lines that tests cannot reach can be excluded, with a reason (all exclusions are listed in the report):
//!   // coverage: ignore next [N] -- reason      the next N lines (default 1)
//!   // coverage: ignore start -- reason  ...  // coverage: ignore stop

use crate::lang::Lang;
use crate::util::{file_url_to_path, is_js_space, js_trim};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Risk {
    pub level: &'static str,
    pub rule: &'static str,
}

#[derive(Serialize, Clone, Debug)]
pub struct Counts {
    pub total: usize,
    pub covered: usize,
}

#[derive(Serialize, Clone, Debug)]
pub struct Ignored {
    pub line: usize,
    pub lines: Vec<usize>,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub risk: Option<Risk>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Problem {
    pub line: usize,
    pub message: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct Missed {
    pub line: usize,
    pub col: usize,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub code: String,
    pub start: usize,
    pub end: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub risk: Option<Risk>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FileCoverage {
    pub file: String,
    pub lines: usize,
    pub covered: usize,
    pub uncovered: Vec<usize>,
    pub executable: Vec<usize>,
    pub not_loaded: bool,
    pub ignored: Vec<Ignored>,
    pub problems: Vec<Problem>,
    pub functions: Counts,
    pub branches: Counts,
    pub missed: Vec<Missed>,
}

/// A source file as UTF-16 code units, with its line starts
pub struct Text {
    pub u: Vec<u16>,
    pub line_starts: Vec<usize>,
}

impl Text {
    pub fn new(s: &str) -> Text {
        let u: Vec<u16> = s.encode_utf16().collect();
        let mut line_starts = vec![0];
        for (i, &c) in u.iter().enumerate() {
            if c == b'\n' as u16 {
                line_starts.push(i + 1);
            }
        }
        Text { u, line_starts }
    }
    fn len(&self) -> usize {
        self.u.len()
    }
    pub fn slice(&self, a: usize, b: usize) -> String {
        String::from_utf16_lossy(&self.u[a.min(self.len())..b.min(self.len())])
    }
    pub fn at(&self, i: usize) -> Option<char> {
        self.u.get(i).map(|&c| char::from_u32(c as u32).unwrap_or('\u{fffd}'))
    }
    fn index_of(&self, pat: &[u16], from: usize) -> Option<usize> {
        (from..self.len().saturating_sub(pat.len() - 1)).find(|&i| self.u[i..].starts_with(pat))
    }
    /// 1-based line of an offset
    pub fn line_of(&self, off: usize) -> usize {
        self.line_starts.partition_point(|&s| s <= off)
    }
}

#[derive(Clone)]
struct Block {
    start: usize,
    end: usize,
    function: bool,
    name: Option<String>,
}

fn is_punct(c: char) -> bool {
    is_js_space(c) || "{}();,".contains(c)
}

/// The offset of the first code in [start, end): past whitespace, braces, semicolons and comments; None if none
fn first_code(t: &Text, start: usize, end: usize) -> Option<usize> {
    let mut i = start;
    let slash = b'/' as u16;
    while i < end {
        let c = t.at(i)?;
        if is_punct(c) {
            i += 1;
        } else if t.u[i] == slash && t.u.get(i + 1) == Some(&slash) {
            // (to the line break: it is skipped as space)
            i = t.index_of(&[b'\n' as u16], i).map_or(end, |nl| nl);
        } else if t.u[i] == slash && t.u.get(i + 1) == Some(&(b'*' as u16)) {
            i = t.index_of(&[b'*' as u16, slash], i + 2).map_or(end, |e| e + 2);
        } else {
            return Some(i);
        }
    }
    None
}

macro_rules! re {
    ($s:expr) => {{
        static RE: OnceLock<Regex> = OnceLock::new();
        RE.get_or_init(|| Regex::new($s).unwrap())
    }};
}

fn exclusions(text: &str) -> (Vec<Ignored>, Vec<Problem>) {
    let re = re!(r"//\s*coverage:\s*ignore\s+(next(?:\s+(\d+))?|start|stop)\b\s*(?:--\s*(.*))?$");
    let mut ignored = vec![];
    let mut problems = vec![];
    let mut open: Option<(usize, String)> = None;
    for (i, l) in text.split('\n').enumerate() {
        let Some(m) = re.captures(l) else { continue };
        let what = m.get(1).unwrap().as_str();
        let reason = m.get(3).map(|r| js_trim(r.as_str()).to_string()).unwrap_or_default();
        if what != "stop" && reason.is_empty() {
            problems.push(Problem { line: i + 1, message: "coverage: ignore needs a reason (after \" -- \")".into() });
            continue;
        }
        if what.starts_with("next") {
            let count: usize = m.get(2).map_or(1, |n| n.as_str().parse().unwrap_or(1));
            ignored.push(Ignored { line: i + 1, lines: (0..count).map(|k| i + 2 + k).collect(), reason, risk: None });
        } else if what == "start" {
            if let Some((l, _)) = &open {
                problems.push(Problem { line: *l, message: "coverage: ignore start without stop".into() });
            }
            open = Some((i + 1, reason));
        } else if let Some((l, r)) = open.take() {
            ignored.push(Ignored { line: l, lines: (l + 1..i + 1).collect(), reason: r, risk: None });
        } else {
            problems.push(Problem { line: i + 1, message: "coverage: ignore stop without start".into() });
        }
    }
    if let Some((l, _)) = open {
        problems.push(Problem { line: l, message: "coverage: ignore start without stop".into() });
    }
    (ignored, problems)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Range {
    start_offset: i64,
    end_offset: i64,
    count: i64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Function {
    #[serde(default)]
    function_name: String,
    ranges: Vec<Range>,
}
struct Script {
    functions: Vec<Function>,
}

/// A script of a coverage file; its functions are parsed only for the files that are wanted
#[derive(Deserialize)]
struct RawScript<'a> {
    url: String,
    #[serde(borrow)]
    functions: &'a serde_json::value::RawValue,
}
#[derive(Deserialize)]
struct CoverageFile<'a> {
    #[serde(default, borrow)]
    result: Vec<RawScript<'a>>,
}

/// The wanted scripts of one coverage file: (index of the wanted file, its functions); None if the file is unreadable
/// (index of the wanted file, the functions of its script)
type Scripts = Vec<(usize, Vec<Function>)>;

fn read_coverage_file(path: &str, index: &HashMap<String, usize>) -> Option<Scripts> {
    let bytes = std::fs::read(path).ok()?;
    // a process killed while writing
    let data = serde_json::from_slice::<CoverageFile>(&bytes).ok()?;
    let mut out = vec![];
    for s in data.result {
        let Some(&i) = path_of(&s.url).and_then(|p| index.get(&p)) else { continue };
        out.push((i, serde_json::from_str(s.functions.get()).ok()?));
    }
    Some(out)
}

fn path_of(url: &str) -> Option<String> {
    if url.starts_with("file://") {
        return file_url_to_path(url);
    }
    url.starts_with('/').then(|| url.to_string())
}

/// Lines that hold code: not blank, not a comment, not only brackets and punctuation. (start, end, line) in UTF-16 units
fn executable_lines(text: &str) -> Vec<(usize, usize, usize)> {
    let mut out = vec![];
    let mut pos = 0;
    let mut in_block = false;
    for (i, l) in text.split('\n').enumerate() {
        let start = pos;
        let len = l.encode_utf16().count();
        pos += len + 1;
        let mut t = js_trim(l);
        if in_block {
            let Some(e) = t.find("*/") else { continue };
            in_block = false;
            t = js_trim(&t[e + 2..]);
        }
        if t.starts_with("/*") && !t.contains("*/") {
            in_block = true;
            continue;
        }
        if t.is_empty() || t.starts_with("//") || (t.starts_with("/*") && t.ends_with("*/")) || t.chars().all(|c| is_js_space(c) || "{}()[];,".contains(c)) {
            continue;
        }
        out.push((start, start + len, i + 1));
    }
    out
}

struct Wanted {
    text: String,
    t: Text,
    covered: Option<Vec<u8>>,
    blocks: Vec<Block>,
    keys: HashSet<(usize, usize)>,
}

pub fn collect_coverage(dir: &str, files: &[String]) -> Vec<FileCoverage> {
    let mut wanted: Vec<Wanted> = vec![];
    let mut index: HashMap<String, usize> = HashMap::new();
    for f in files {
        let text = std::fs::read_to_string(f).unwrap_or_default();
        index.insert(f.clone(), wanted.len());
        wanted.push(Wanted { t: Text::new(&text), text, covered: None, blocks: vec![], keys: HashSet::new() });
    }
    let mut names: Vec<String> =
        std::fs::read_dir(dir).map(|d| d.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    names.retain(|n| n.ends_with(".json"));
    names.sort();
    // Read and parse the files in parallel (most of the time is there), then apply them in order
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(16);
    let chunk = names.len().div_ceil(threads).max(1);
    let parsed: Vec<Option<Scripts>> = std::thread::scope(|sc| {
        let handles: Vec<_> = names
            .chunks(chunk)
            .map(|part| {
                let index = &index;
                sc.spawn(move || part.iter().map(|name| read_coverage_file(&format!("{dir}/{name}"), index)).collect::<Vec<_>>())
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    for scripts in parsed.into_iter().flatten() {
        for (i, functions) in scripts {
            let script = Script { functions };
            let w = &mut wanted[i];
            let len = w.t.len() as i64;
            // Per process: apply the ranges from the outermost to the innermost, then add what ran to the file's union
            let mut counts = vec![-1i64; len as usize];
            let mut ranges: Vec<&Range> = script.functions.iter().flat_map(|f| f.ranges.iter()).collect();
            ranges.sort_by_key(|r| std::cmp::Reverse(r.end_offset - r.start_offset));
            for r in ranges {
                let (s, e) = (r.start_offset.max(0), r.end_offset.min(len));
                if s < e {
                    counts[s as usize..e as usize].fill(r.count);
                }
            }
            let cov = w.covered.get_or_insert_with(|| vec![0u8; len as usize]);
            for (i, &c) in counts.iter().enumerate() {
                if c > 0 {
                    cov[i] = 1;
                }
            }
            // Every function and block V8 knows of (whether it ran is decided on the union below)
            for f in &script.functions {
                for (i, r) in f.ranges.iter().enumerate() {
                    if i == 0 && r.start_offset == 0 && f.function_name.is_empty() {
                        continue; // the module itself
                    }
                    let key = (r.start_offset.max(0) as usize, r.end_offset.max(0) as usize);
                    if w.keys.insert(key) {
                        w.blocks.push(Block {
                            start: key.0,
                            end: key.1,
                            function: i == 0,
                            name: if i == 0 && !f.function_name.is_empty() { Some(f.function_name.clone()) } else { None },
                        });
                    }
                }
            }
        }
    }
    let mut out = vec![];
    for (file, w) in files.iter().zip(wanted) {
        let t = &w.t;
        let (ignored, problems) = exclusions(&w.text);
        let skip: HashSet<usize> = ignored.iter().flat_map(|g| g.lines.iter().copied()).collect();
        let lines: Vec<(usize, usize, usize)> = executable_lines(&w.text).into_iter().filter(|l| !skip.contains(&l.2)).collect();
        let ran_at = |i: usize, space: fn(char) -> bool| w.covered.as_ref().is_some_and(|c| c[i] == 1 && !space(t.at(i).unwrap_or(' ')));
        let uncovered: Vec<usize> = lines.iter().filter(|l| !(l.0..l.1).any(|i| ran_at(i, |c| c == ' '))).map(|l| l.2).collect();
        // Functions and branches: one that ran anywhere has a covered character; ranges with nothing to run, and ranges in
        // excluded lines, are not counted
        let mut fns = Counts { total: 0, covered: 0 };
        let mut brs = Counts { total: 0, covered: 0 };
        let mut missed_blocks: Vec<Block> = vec![];
        for b in &w.blocks {
            // The first code (a range often starts at whitespace, a brace or a comment); none: a range with nothing to
            // run, as V8 adds after return, throw and break
            let Some(first) = first_code(t, b.start, b.end.min(t.len())) else { continue };
            if skip.contains(&t.line_of(first)) {
                continue;
            }
            let ran = (b.start..b.end.min(t.len())).any(|i| ran_at(i, is_js_space));
            let n = if b.function { &mut fns } else { &mut brs };
            n.total += 1;
            if ran {
                n.covered += 1;
            } else {
                missed_blocks.push(b.clone());
            }
        }
        // Report the outermost: a branch inside a function (or branch) that never ran says nothing more
        missed_blocks.sort_by(|a, b| a.start.cmp(&b.start).then(b.end.cmp(&a.end)));
        let mut missed = vec![];
        let mut until: Option<usize> = None;
        for b in missed_blocks {
            if until.is_some_and(|u| b.end <= u) {
                continue;
            }
            until = Some(b.end);
            let mut first = first_code(t, b.start, b.end).unwrap_or(0).max(b.start);
            if b.function && first > 0 && t.u[first - 1] == b'(' as u16 {
                first -= 1; // keep the parameter list's parenthesis
            }
            let line = t.line_of(first);
            let eol = t.index_of(&[b'\n' as u16], first).unwrap_or(t.len());
            let text = t.slice(first, eol);
            let text = js_trim(&text);
            let u: Vec<u16> = text.encode_utf16().collect();
            let code = if u.len() > 100 { String::from_utf16_lossy(&u[..99]) + "…" } else { text.to_string() };
            missed.push(Missed {
                line,
                col: first - t.line_starts[line - 1] + 1,
                kind: if b.function { "function" } else { "branch" },
                name: b.name,
                code,
                start: b.start,
                end: b.end,
                risk: None,
            });
        }
        out.push(FileCoverage {
            file: file.clone(),
            lines: lines.len(),
            covered: lines.len() - uncovered.len(),
            uncovered,
            executable: lines.iter().map(|l| l.2).collect(),
            not_loaded: w.covered.is_none(),
            ignored,
            problems,
            functions: fns,
            branches: brs,
            missed,
        });
    }
    out
}

/// "3-5, 9, 12-20"
pub fn line_ranges(lines: &[usize], max: usize, lang: Lang) -> String {
    // Runs of consecutive lines, one line at a time (no index to advance: a loop that cannot fail to end)
    let mut parts = vec![];
    let mut run: Option<(usize, usize)> = None;
    let part = |(a, b): (usize, usize)| if a == b { a.to_string() } else { format!("{a}-{b}") };
    for &l in lines {
        run = match run {
            Some((a, b)) if l == b + 1 => Some((a, l)),
            Some(r) => {
                parts.push(part(r));
                Some((l, l))
            }
            None => Some((l, l)),
        };
    }
    parts.extend(run.map(part));
    if parts.len() > max {
        match lang {
            Lang::En => format!("{}, … ({} more)", parts[..max].join(", "), parts.len() - max),
            Lang::Ja => format!("{}, …(ほか {} 箇所)", parts[..max].join(", "), parts.len() - max),
        }
    } else {
        parts.join(", ")
    }
}
