//! Helpers shared by the tests

#![allow(dead_code)]

use std::path::PathBuf;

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
