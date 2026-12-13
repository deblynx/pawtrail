//! strace's output, which the code under audit shapes (paths, arguments, socket addresses): the parser never fails, and
//! an argument masked once is not masked differently a second time
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let r = pawtrail::strace::parse_strace(&text, "/w");
    for e in &r.events {
        assert!(!e.target.is_empty() || e.kind == "exec", "{e:?}");
    }
    let _ = pawtrail::strace::cstring(&text);
    let once = pawtrail::util::redact_strace(&text);
    assert_eq!(pawtrail::util::redact_strace(&once), once);
});
