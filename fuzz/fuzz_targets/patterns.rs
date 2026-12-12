//! Patterns from pawtrail.json and the snapshot, against any target: never fails (any pattern is a valid one), and a
//! literal path pattern matches itself
#![no_main]
use libfuzzer_sys::fuzz_target;
use pawtrail::patterns::{matches, Vars};

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let (pattern, target) = text.split_once('\n').unwrap_or((&text, ""));
    let vars = Vars::from([("tmp".to_string(), "/t".to_string()), ("repo".to_string(), "/t/*".to_string())]);
    for kind in ["fs.write", "net", "exec"] {
        let _ = matches(kind, pattern, target, &vars);
    }
    let literal = pattern.trim();
    if literal.starts_with('/') && !literal.contains(['*', '?', '{']) {
        assert!(matches("fs.write", literal, literal, &vars).unwrap(), "{literal:?}");
    }
});
