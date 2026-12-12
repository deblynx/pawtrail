//! The lint and the classification on the JavaScript and TypeScript files of this repository, against tests/golden/. A
//! difference is a change of behavior: fix it, or, if it is intended, read the difference and set
//! PAWTRAIL_UPDATE_GOLDEN=1 to write the golden files.

mod common;

use pawtrail::ast::{build_tree, Tag};
use pawtrail::classify::classify;
use pawtrail::coverage::{Counts, FileCoverage, Ignored, Missed};
use pawtrail::lint::{lint_file, LintResult};
use serde_json::{json, Value};
use std::collections::HashMap;

/// The inputs, relative to the repository: every JavaScript and TypeScript file of assets/ and tests/
fn inputs() -> Vec<String> {
    fn walk(root: &str, dir: &str, out: &mut Vec<String>) {
        for e in std::fs::read_dir(format!("{root}/{dir}")).unwrap() {
            let e = e.unwrap();
            let rel = format!("{dir}/{}", e.file_name().to_string_lossy());
            if e.file_type().unwrap().is_dir() {
                walk(root, &rel, out);
            } else if [".js", ".mjs", ".ts", ".mts"].iter().any(|x| rel.ends_with(x)) {
                out.push(rel);
            }
        }
    }
    let root = common::root();
    let mut out = vec![];
    walk(&root, "assets", &mut out);
    walk(&root, "tests", &mut out);
    out.sort();
    out
}

/// One JSON value per line
fn rows_text(rows: &[Value]) -> String {
    let lines: Vec<String> = rows.iter().map(|r| serde_json::to_string(r).unwrap()).collect();
    format!("[\n{}\n]\n", lines.join(",\n"))
}

#[test]
fn lint_matches_the_golden_file() {
    let root = common::root();
    let files = inputs();
    let rows: Vec<Value> = files
        .iter()
        .map(|rel| {
            let file = format!("{root}/{rel}");
            let sinks = lint_file(&file, &std::fs::read_to_string(&file).unwrap());
            json!({ "file": rel, "sinks": sinks.iter().map(|s| json!([s.line, s.kind, s.api])).collect::<Vec<_>>() })
        })
        .collect();
    common::golden_text("lint.json", &rows_text(&rows));
    let sinks: usize = rows.iter().map(|r| r["sinks"].as_array().unwrap().len()).sum();
    assert!(files.len() >= 10 && sinks >= 40, "the inputs are {} files, {sinks} sinks", files.len());
}

/// UTF-8 offset -> UTF-16 offset (coverage counts in UTF-16)
fn utf16(text: &str, off: usize) -> usize {
    text[..off].encode_utf16().count()
}

/// Every function and every statement of the file reported as not run: a function by its whole range, a statement
/// as a branch
fn missed_everywhere(text: &str, file: &str) -> Vec<Missed> {
    let tree = build_tree(file, text);
    let mut out = vec![];
    for n in &tree.nodes {
        let kind = match n.tag {
            Tag::FunctionLike => "function",
            Tag::Ident => continue,
            _ if n.stmt_or_expr => "branch",
            _ => continue,
        };
        out.push(Missed { line: 0, col: 0, kind, name: None, code: String::new(), start: utf16(text, n.start), end: utf16(text, n.end), risk: None });
    }
    out
}

#[test]
fn classification_matches_the_golden_file() {
    let root = common::root();
    let rels = inputs();
    let files: Vec<String> = rels.iter().map(|r| format!("{root}/{r}")).collect();
    let lint = pawtrail::lint::lint_files(files.clone());
    let texts: HashMap<String, String> = files.iter().map(|f| (f.clone(), std::fs::read_to_string(f).unwrap())).collect();
    let mut coverage: Vec<FileCoverage> = files
        .iter()
        .map(|file| {
            let text = &texts[file];
            let n = text.split('\n').count();
            let mut ignored: Vec<Vec<usize>> = (1..=n).map(|i| vec![i]).collect();
            ignored.extend((1..=n.saturating_sub(2)).map(|i| vec![i, i + 1, i + 2]));
            FileCoverage {
                file: file.clone(),
                lines: 0,
                covered: 0,
                uncovered: vec![],
                executable: vec![],
                not_loaded: false,
                ignored: ignored.into_iter().map(|lines| Ignored { line: 0, lines, reason: String::new(), risk: None }).collect(),
                problems: vec![],
                functions: Counts { total: 0, covered: 0 },
                branches: Counts { total: 0, covered: 0 },
                missed: missed_everywhere(text, file),
            }
        })
        .collect();
    classify(&mut coverage, &LintResult { sinks: lint.sinks, ..Default::default() }, &texts);
    let mut rules = std::collections::BTreeSet::new();
    let rows: Vec<Value> = rels
        .iter()
        .zip(&coverage)
        .map(|(rel, c)| {
            let missed: Vec<Value> = c
                .missed
                .iter()
                .map(|m| {
                    let k = m.risk.as_ref().unwrap();
                    rules.insert((k.level, k.rule));
                    json!([m.start, m.end, m.kind, k.level, k.rule])
                })
                .collect();
            let ignored: Vec<String> = c
                .ignored
                .iter()
                .map(|g| {
                    let k = g.risk.as_ref().unwrap();
                    rules.insert((k.level, k.rule));
                    format!("{} {}", k.level, k.rule)
                })
                .collect();
            json!({ "file": rel, "missed": missed, "ignored": ignored })
        })
        .collect();
    common::golden_text("classify.json", &rows_text(&rows));
    let n: usize = coverage.iter().map(|c| c.missed.len() + c.ignored.len()).sum();
    assert!(n > 5_000, "the inputs give {n} ranges");
    // every rule of the classification is in the inputs
    let all = [
        ("high", "external-op"),
        ("low", "control"),
        ("low", "empty"),
        ("low", "local"),
        ("low", "throw"),
        ("low", "value"),
        ("review", "await"),
        ("review", "call"),
        ("review", "loop"),
        ("review", "new"),
        ("review", "state"),
    ];
    let missing: Vec<_> = all.iter().filter(|r| !rules.contains(r)).collect();
    assert!(missing.is_empty(), "no input gives {missing:?}");
}
