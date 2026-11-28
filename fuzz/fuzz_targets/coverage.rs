//! V8 coverage files, which the code under audit can write, over any source: never fails; the counts stay consistent;
//! classifying what never ran never fails
#![no_main]
use libfuzzer_sys::fuzz_target;
use std::collections::HashMap;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let (source, coverage) = text.split_once('\u{0}').unwrap_or((&text, ""));
    let dir = std::env::temp_dir().join(format!("pawtrail-fuzz-cov-{}", std::process::id()));
    let _ = std::fs::create_dir_all(dir.join("cov"));
    let file = dir.join("a.mts").to_string_lossy().into_owned();
    std::fs::write(&file, source).unwrap();
    // The coverage as given, and with the source's URL in it (so that it applies)
    let url = format!("file://{file}");
    std::fs::write(dir.join("cov/1.json"), coverage).unwrap();
    std::fs::write(dir.join("cov/2.json"), coverage.replace("FILE", &url)).unwrap();
    let mut cov = pawtrail::coverage::collect_coverage(&dir.join("cov").to_string_lossy(), &[file.clone()]);
    for c in &cov {
        assert!(c.covered <= c.lines, "{c:?}");
        assert!(c.functions.covered <= c.functions.total && c.branches.covered <= c.branches.total, "{c:?}");
    }
    let (sinks, annotations, issues) = pawtrail::lint::lint_file(&file, source);
    let lint = pawtrail::lint::LintResult { files: vec![file.clone()], sinks, annotations, issues, ..Default::default() };
    let texts = HashMap::from([(file, source.to_string())]);
    pawtrail::classify::classify(&mut cov, &lint, &texts);
});
