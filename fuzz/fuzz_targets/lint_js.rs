//! The JavaScript and TypeScript lint on any source: never fails; every sink, annotation and problem is on a line of the
//! file
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else { return };
    let lines = text.split('\n').count();
    for name in ["/r/src/a.mts", "/r/src/a.ts", "/r/src/a.js", "/r/src/a.tsx"] {
        let (sinks, annotations, issues) = pawtrail::lint::lint_file(name, text);
        assert!(sinks.iter().all(|s| s.line >= 1 && s.line <= lines), "{sinks:?}");
        assert!(annotations.iter().all(|a| a.line >= 1 && a.line <= lines && a.start <= a.end), "{annotations:?}");
        assert!(issues.iter().all(|i| i.line <= lines), "{issues:?}");
    }
    let _ = pawtrail::lint::parse_annotation_text(text);
});
