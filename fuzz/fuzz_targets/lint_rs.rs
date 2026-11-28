//! The Rust lint on any source: never fails, and never reports a sink inside the test code it found. (Line numbers are
//! not checked here: proc-macro2 turns off source locations under cfg(fuzzing), so every line is 0 in this build; the
//! normal tests check them.)
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else { return };
    let l = pawtrail::lint_rs::lint_file("/r/src/a.rs", text);
    if l.sinks.iter().all(|s| s.line > 0) {
        for s in &l.sinks {
            assert!(!l.test_code.iter().any(|(a, b)| s.line >= *a && s.line <= *b), "a sink in test code: {s:?}");
        }
    }
});
