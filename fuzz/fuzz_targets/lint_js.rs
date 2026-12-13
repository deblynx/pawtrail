//! The JavaScript and TypeScript lint on any source: never fails, and every sink is on a line of the file
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else { return };
    let lines = text.split('\n').count();
    for name in ["/r/src/a.mts", "/r/src/a.ts", "/r/src/a.js", "/r/src/a.tsx"] {
        let sinks = pawtrail::lint::lint_file(name, text);
        assert!(sinks.iter().all(|s| s.line >= 1 && s.line <= lines), "{sinks:?}");
    }
});
