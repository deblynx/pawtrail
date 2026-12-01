//! The commit pawtrail is built from, when it is built from a git checkout: the manifest of a run names it next to the
//! version and the hash of the binary

fn main() {
    let commit = std::process::Command::new("git").args(["rev-parse", "--short=12", "HEAD"]).output();
    if let Some(c) = commit.ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()) {
        println!("cargo:rustc-env=PAWTRAIL_COMMIT={c}");
    }
    // Built again when the commit changes (a path that does not exist would make it run on every build)
    for p in [".git/HEAD", ".git/refs/heads"] {
        if std::path::Path::new(p).exists() {
            println!("cargo:rerun-if-changed={p}");
        }
    }
    println!("cargo:rerun-if-changed=build.rs");
}
