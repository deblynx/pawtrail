//! The lint and the classification against the results of the TypeScript implementation, frozen in tests/golden/ (see
//! tests/corpus/README.md). A difference is a change of behavior: fix it, or, if it is intended, explain it and set
//! PAWTRAIL_UPDATE_GOLDEN=1 to write the golden files from the Rust implementation.

mod common;

use pawtrail::classify::classify;
use pawtrail::coverage::{Counts, FileCoverage, Ignored, Missed};
use pawtrail::lint::{lint_file, LintResult};
use serde_json::{json, Value};
use std::collections::HashMap;

fn golden(name: &str) -> (String, Vec<Value>) {
    let path = format!("{}/tests/golden/{name}", common::root());
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    (path, v.as_array().unwrap().clone())
}

/// One JSON value per line, like the files written by tests/corpus/gen-golden.mts
fn write_golden(path: &str, rows: &[Value]) {
    let lines: Vec<String> = rows.iter().map(|r| serde_json::to_string(r).unwrap()).collect();
    std::fs::write(path, format!("[\n{}\n]\n", lines.join(",\n"))).unwrap();
}

fn update() -> bool {
    std::env::var("PAWTRAIL_UPDATE_GOLDEN").is_ok_and(|v| v == "1")
}

fn lint_row(rel: &str) -> Value {
    let file = format!("{}/tests/{rel}", common::root());
    let (sinks, annotations, issues) = lint_file(&file, &std::fs::read_to_string(&file).unwrap());
    // (the TypeScript lint also listed sinks without an annotation as problems; the snapshot replaced that check, and the
    // golden file no longer has them)
    assert!(issues.is_empty(), "{rel}: {issues:?}");
    json!({
        "file": rel,
        "sinks": sinks.iter().map(|s| json!([s.line, s.kind, s.api])).collect::<Vec<_>>(),
        "annotations": annotations.iter().map(|a| json!([a.line, a.kind, a.patterns, a.reason, a.start, a.end])).collect::<Vec<_>>(),
    })
}

#[test]
fn lint_matches_the_golden_file() {
    let (path, rows) = golden("lint.json");
    let got: Vec<Value> = rows.iter().map(|r| lint_row(r["file"].as_str().unwrap())).collect();
    if update() {
        write_golden(&path, &got);
        return;
    }
    let mut diffs = vec![];
    for (want, got) in rows.iter().zip(&got) {
        if want != got {
            diffs.push(format!("{}\n  want {want}\n  got  {got}", want["file"]));
        }
    }
    assert!(diffs.is_empty(), "{} file(s) differ:\n{}", diffs.len(), diffs.join("\n"));
    let sinks: usize = rows.iter().map(|r| r["sinks"].as_array().unwrap().len()).sum();
    assert!(rows.len() >= 20 && sinks >= 40, "the golden file covers {} files, {sinks} sinks", rows.len());
}

#[test]
fn classification_matches_the_golden_file() {
    let (path, rows) = golden("classify.json");
    let root = common::root();
    let files: Vec<String> = rows.iter().map(|r| format!("{root}/tests/{}", r["file"].as_str().unwrap())).collect();
    let lint = pawtrail::lint::lint_files(files.clone());
    let texts: HashMap<String, String> = files.iter().map(|f| (f.clone(), std::fs::read_to_string(f).unwrap())).collect();
    let mut coverage: Vec<FileCoverage> = rows
        .iter()
        .zip(&files)
        .map(|(r, file)| {
            let n = texts[file].split('\n').count();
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
                missed: r["missed"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|m| Missed {
                        line: 0,
                        col: 0,
                        kind: if m[2] == "function" { "function" } else { "branch" },
                        name: None,
                        code: String::new(),
                        start: m[0].as_u64().unwrap() as usize,
                        end: m[1].as_u64().unwrap() as usize,
                        risk: None,
                    })
                    .collect(),
            }
        })
        .collect();
    classify(&mut coverage, &LintResult { sinks: lint.sinks, ..Default::default() }, &texts);
    let got: Vec<Value> = rows
        .iter()
        .zip(&coverage)
        .map(|(r, c)| {
            json!({
                "file": r["file"],
                "missed": c.missed.iter().map(|m| { let k = m.risk.as_ref().unwrap(); json!([m.start, m.end, m.kind, k.level, k.rule]) }).collect::<Vec<_>>(),
                "ignored": c.ignored.iter().map(|g| { let k = g.risk.as_ref().unwrap(); format!("{} {}", k.level, k.rule) }).collect::<Vec<_>>(),
            })
        })
        .collect();
    if update() {
        write_golden(&path, &got);
        return;
    }
    let mut diffs = vec![];
    let mut n = 0;
    for (want, got) in rows.iter().zip(&got) {
        for key in ["missed", "ignored"] {
            let (w, g) = (want[key].as_array().unwrap(), got[key].as_array().unwrap());
            n += w.len();
            for (i, (a, b)) in w.iter().zip(g).enumerate() {
                if a != b {
                    diffs.push(format!("{} {key}[{i}]: want {a} got {b}", want["file"]));
                }
            }
            if w.len() != g.len() {
                diffs.push(format!("{} {key}: {} rows, want {}", want["file"], g.len(), w.len()));
            }
        }
    }
    assert!(diffs.is_empty(), "{} difference(s):\n{}", diffs.len(), diffs.iter().take(30).cloned().collect::<Vec<_>>().join("\n"));
    assert!(n > 5_000, "the golden file covers {n} ranges");
}
