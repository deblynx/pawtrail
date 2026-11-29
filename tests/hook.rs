//! The JS hook's own tests (tests/hook/hook.test.mjs), run by Node under the hook; skipped without Node

mod common;

use common::TempDir;
use std::process::Command;

#[test]
fn the_hook_records_every_wrapped_function() {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("skipped: needs node");
        return;
    }
    let logs = TempDir::new("pawtrail-hooktest-");
    let root = common::root();
    let r = Command::new("node")
        .args([&format!("--import={root}/assets/hook.mjs"), &format!("{root}/tests/hook/hook.test.mjs")])
        .env("PAWTRAIL_LOG_DIR", &logs.0)
        .env("NODE_OPTIONS", "")
        .env_remove("PAWTRAIL_TEST")
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&r.stdout).into_owned() + &String::from_utf8_lossy(&r.stderr);
    assert!(r.status.success(), "{out}");
}
