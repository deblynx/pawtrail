//! Masking secrets in command lines and arguments: never fails, idempotent, and the value after a secret option in an
//! argument list never survives
#![no_main]
use libfuzzer_sys::fuzz_target;
use pawtrail::util::{redact, redact_argv, redact_value};

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let once = redact(&text);
    assert_eq!(redact(&once), once, "masking twice");
    let argv: Vec<String> = text.split('\u{0}').map(String::from).collect();
    let masked = redact_argv(&argv);
    assert_eq!(masked.len(), argv.len());
    // An option whose name ends with a secret's name (`--db-password`, `-api-key`, `--tokens`): its value is masked
    // (an option that is itself the value of the one before is that value, not an option)
    let mut consumed = false;
    for (i, a) in argv.iter().enumerate() {
        if consumed {
            consumed = false;
            continue;
        }
        let lower = a.to_lowercase();
        let is_option = a.starts_with('-') && a.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
        let secret = ["token", "secret", "password", "passwd", "pass", "apikey", "api_key", "api-key", "key", "auth", "credential"]
            .iter()
            .any(|n| lower.ends_with(n) || lower.ends_with(&format!("{n}s")));
        if is_option && secret && i + 1 < argv.len() {
            assert_eq!(masked[i + 1], "<secret>", "{a:?} {:?}", argv[i + 1]);
            consumed = true;
        }
    }
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(data) {
        let _ = redact_value(&v);
    }
});
