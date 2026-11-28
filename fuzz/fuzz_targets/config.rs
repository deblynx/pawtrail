//! pawtrail.json: any text is either a configuration or an error, never a failure of pawtrail
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let dir = std::env::temp_dir().join(format!("pawtrail-fuzz-config-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    std::fs::write(dir.join("pawtrail.json"), data).unwrap();
    if let Ok(c) = pawtrail::config::load_config(&dir.to_string_lossy()) {
        assert!(!c.command.is_empty());
    }
});
