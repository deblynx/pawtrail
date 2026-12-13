//! Helpers shared by the tests

#![allow(dead_code)]

use std::path::PathBuf;
use std::process::Command;

/// A fresh directory under the temporary directory, removed when dropped
pub struct TempDir(pub String);

impl TempDir {
    pub fn new(prefix: &str) -> TempDir {
        let base = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        for i in 0..1000 {
            // (one run of digits after the prefix: the snapshot of pawtrail's own audit makes it `*`, see pawtrail.json)
            let p: PathBuf = base.join(format!("{prefix}{}{nanos}{i:03}", std::process::id()));
            if std::fs::create_dir(&p).is_ok() {
                return TempDir(p.to_string_lossy().into_owned());
            }
        }
        panic!("no temporary directory");
    }
    pub fn path(&self, rel: &str) -> String {
        format!("{}/{rel}", self.0)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The root of the crate (where pawtrail.json is)
pub fn root() -> String {
    env!("CARGO_MANIFEST_DIR").to_string()
}

/// A text against the golden file tests/golden/<rel>: a difference is a change of behavior. Fix it, or, if it is
/// intended, read the new file and set PAWTRAIL_UPDATE_GOLDEN=1 to write it
pub fn golden_text(rel: &str, text: &str) {
    let path = format!("{}/tests/golden/{rel}", root());
    if std::env::var("PAWTRAIL_UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
        std::fs::create_dir_all(std::path::Path::new(&path).parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e} (PAWTRAIL_UPDATE_GOLDEN=1 writes it)"));
    if want != text {
        let diff: Vec<String> = want
            .lines()
            .zip(text.lines())
            .enumerate()
            .filter(|(_, (w, g))| w != g)
            .take(10)
            .map(|(i, (w, g))| format!("line {}:\n  want {w}\n  got  {g}", i + 1))
            .collect();
        panic!("{path} differs ({} lines, {} wanted):\n{}", text.lines().count(), want.lines().count(), diff.join("\n"));
    }
}

/// Whether the tests run inside pawtrail's own sandbox (the self-audit: PAWTRAIL_LOG_DIR is set there)
pub fn inside_pawtrail() -> bool {
    std::env::var_os("PAWTRAIL_LOG_DIR").is_some()
}

/// Whether a missing sandbox fails the test instead of skipping it: PAWTRAIL_REQUIRE_SANDBOX (CI sets it), except inside
/// pawtrail's own sandbox, where the sandbox cannot nest whatever the variable says, since a process has one tracer only
pub fn sandbox_required() -> bool {
    std::env::var_os("PAWTRAIL_REQUIRE_SANDBOX").is_some() && !inside_pawtrail()
}

/// Whether the tests that run the whole sandbox can run here. Inside pawtrail's own sandbox they skip before starting
/// anything (bwrap would only make its mount points, under strace, to find that strace cannot nest); elsewhere a missing
/// bwrap (with user namespaces) or strace is a skip, or a failure where the sandbox is required
pub fn sandbox_usable() -> bool {
    if inside_pawtrail() {
        eprintln!("skipped: inside pawtrail's sandbox (strace cannot run under strace)");
        return false;
    }
    let ok = Command::new("bwrap").args(["--ro-bind", "/", "/", "--unshare-net", "true"]).output().is_ok_and(|o| o.status.success())
        && Command::new("strace").args(["-o", "/dev/null", "true"]).output().is_ok_and(|o| o.status.success());
    if !ok {
        // CI sets PAWTRAIL_REQUIRE_SANDBOX: there, a missing sandbox is a failure, not a skip
        assert!(!sandbox_required(), "bwrap (with user namespaces) and strace are required");
        eprintln!("skipped: needs bwrap (with user namespaces) and strace");
    }
    ok
}

/// Writes in run.json the hashes of the records in `out`, as a run leaves them (records made by hand, or changed by a
/// test on purpose): call it once they are written
#[allow(dead_code)]
pub fn seal(out: &str) {
    let file = format!("{out}/{}", pawtrail::manifest::RUN_FILE);
    let mut facts: pawtrail::manifest::RunFacts = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    facts.records = Some(pawtrail::manifest::records_of_run(out));
    std::fs::write(&file, serde_json::to_string_pretty(&facts).unwrap()).unwrap();
}
