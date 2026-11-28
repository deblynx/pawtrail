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
            let p: PathBuf = base.join(format!("{prefix}{}-{nanos}-{i}", std::process::id()));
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
