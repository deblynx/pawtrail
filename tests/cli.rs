//! The command line and the preparation of a run, without the sandbox (they also run when pawtrail audits itself, where
//! the sandbox cannot be nested)

mod common;

use common::TempDir;
use pawtrail::run::{prepare_run, run_paths, sandbox_args, OUT_MARK};
use pawtrail::util;
use serde_json::Value;
use std::process::Command;

fn good() -> pawtrail::config::Config {
    pawtrail::config::load_config(&format!("{}/tests/fixtures/good", common::root())).unwrap()
}

#[test]
fn prepare_run_clears_the_earlier_run_and_its_temporary_directory() {
    let out = TempDir::new("pawtrail-out-");
    std::fs::write(out.path(OUT_MARK), "").unwrap();
    std::fs::write(out.path("report.md"), "x").unwrap();
    let first = prepare_run(run_paths(&out.0), &good()).unwrap();
    assert!(!std::path::Path::new(&out.path("report.md")).exists(), "the earlier records are removed");
    assert!(std::path::Path::new(&out.path(OUT_MARK)).is_file(), "the directory is marked as pawtrail's");
    for d in ["hook", "coverage"] {
        assert!(std::path::Path::new(&out.path(d)).is_dir());
    }
    assert!(util::basename(&first.tmp).starts_with("pawtrail-tmp-") && std::path::Path::new(&first.tmp).is_dir());
    assert_eq!(std::fs::read_to_string(out.path("tmpdir")).unwrap(), first.tmp);
    // The next run removes the temporary directory of this one (with rm, which walks deep trees)
    std::fs::create_dir_all(format!("{}/a/b", first.tmp)).unwrap();
    std::fs::write(out.path("extra.txt"), "x").unwrap(); // marked: whatever else is in it goes
    let second = prepare_run(run_paths(&out.0), &good()).unwrap();
    assert!(!std::path::Path::new(&first.tmp).exists());
    assert_ne!(second.tmp, first.tmp);
    std::fs::remove_dir_all(&second.tmp).unwrap();
}

/// run clears --out: never a directory that is not pawtrail's output, nor the audited one or one around it
#[test]
fn prepare_run_refuses_to_clear_a_directory_that_is_not_its_output() {
    let out = TempDir::new("pawtrail-out-");
    std::fs::write(out.path("notes.txt"), "keep").unwrap();
    let e = prepare_run(run_paths(&out.0), &good()).err().expect("refused").to_string();
    assert!(e.contains(OUT_MARK), "{e}");
    assert!(std::path::Path::new(&out.path("notes.txt")).is_file());
    // Names like pawtrail's prove nothing: another tool's coverage directory stays, without the mark
    let other = TempDir::new("pawtrail-out-");
    std::fs::create_dir(other.path("coverage")).unwrap();
    std::fs::write(other.path("coverage/demo.txt"), "keep").unwrap();
    std::fs::write(other.path("report.md"), "keep").unwrap();
    assert!(prepare_run(run_paths(&other.0), &good()).is_err());
    assert!(std::path::Path::new(&other.path("coverage/demo.txt")).is_file() && std::path::Path::new(&other.path("report.md")).is_file());
    // The audited directory and one around it, both marked as pawtrail's output, so that only the check of where they are
    // refuses them. Throwaway copies, not the repository nor `/`: a mutant that drops the checks would remove what it is
    // given (mutation testing runs such mutants; `/` is checked without removing anything, in
    // run_refuses_to_clear_directories_that_are_not_its_output)
    let around = TempDir::new("pawtrail-around-");
    let project = around.path("project");
    std::fs::create_dir(&project).unwrap();
    std::fs::copy(format!("{}/tests/fixtures/good/pawtrail.json", common::root()), format!("{project}/pawtrail.json")).unwrap();
    let config = pawtrail::config::load_config(&project).unwrap();
    for dir in [project.clone(), around.0.clone()] {
        std::fs::write(format!("{dir}/{OUT_MARK}"), "").unwrap();
        assert!(prepare_run(run_paths(&dir), &config).is_err(), "{dir}");
    }
    assert!(std::path::Path::new(&format!("{project}/pawtrail.json")).is_file());
}

/// `--out` without a value is an error, not "" (the current directory, which run would clear)
#[test]
fn an_option_without_its_value_is_refused_before_anything_is_removed() {
    let dir = TempDir::new("pawtrail-cwd-");
    std::fs::copy(format!("{}/tests/fixtures/good/pawtrail.json", common::root()), dir.path("pawtrail.json")).unwrap();
    std::fs::write(dir.path("keep.txt"), "x").unwrap();
    for args in [&["run", ".", "--out"][..], &["run", ".", "--out", ""], &["run", ".", "--report", "--out", "x"]] {
        let r = Command::new(env!("CARGO_BIN_EXE_pawtrail")).env_remove("PAWTRAIL_LANG").args(args).current_dir(&dir.0).output().unwrap();
        assert_eq!(r.status.code(), Some(2), "{args:?}");
        assert!(String::from_utf8_lossy(&r.stderr).contains("needs a directory"), "{args:?}");
    }
    assert!(std::path::Path::new(&dir.path("keep.txt")).is_file() && std::path::Path::new(&dir.path("pawtrail.json")).is_file());
}

/// `--json` is lint's: with another command it is refused (exit 2) before anything is removed, never a pass that audited
/// nothing
#[test]
fn json_is_refused_outside_lint() {
    let root = format!("{}/tests/fixtures/bad", common::root());
    let out = TempDir::new("pawtrail-out-");
    std::fs::write(out.path(OUT_MARK), "").unwrap();
    std::fs::write(out.path("report.md"), "kept").unwrap();
    for cmd in ["run", "verify", "review", "accept", "prune"] {
        let r = Command::new(env!("CARGO_BIN_EXE_pawtrail")).env_remove("PAWTRAIL_LANG").args([cmd, &root, "--out", &out.0, "--json"]).output().unwrap();
        let stderr = String::from_utf8_lossy(&r.stderr);
        assert_eq!(r.status.code(), Some(2), "{cmd}: {stderr}");
        assert!(stderr.contains("unknown option --json"), "{cmd}: {stderr}");
    }
    assert_eq!(std::fs::read_to_string(out.path("report.md")).unwrap(), "kept", "nothing removed");
    let r = Command::new(env!("CARGO_BIN_EXE_pawtrail")).env_remove("PAWTRAIL_LANG").args(["lint", &root, "--json"]).output().unwrap();
    assert_eq!(r.status.code(), Some(0));
    assert!(serde_json::from_slice::<Value>(&r.stdout).unwrap()["sinks"].is_array());
}

/// The path of the earlier run's temporary directory is checked once `..` and links are resolved: only a pawtrail-tmp-*
/// directly in the OS temporary directory is removed
#[test]
fn the_earlier_temporary_directory_must_really_be_one() {
    let victim = TempDir::new("pawtrail-victim-");
    std::fs::create_dir(victim.path("pawtrail-tmp-x")).unwrap();
    // `{tmp}/../<tmp's name>/<victim>/pawtrail-tmp-x`: under the temporary directory by its text and by its name, but
    // in another directory once `..` is resolved. (It exists, at any depth of TMPDIR: otherwise every check would pass.)
    let tmp = util::tmp_dir();
    let real_tmp = util::realpath(&tmp).unwrap();
    let sneaky = format!("{tmp}/../{}/{}/pawtrail-tmp-x", util::basename(&real_tmp), util::basename(&victim.0));
    assert_eq!(util::realpath(&sneaky), Some(victim.path("pawtrail-tmp-x")), "the path exists");
    assert_eq!(pawtrail::run::earlier_tmp(&sneaky), None);
    let out = TempDir::new("pawtrail-out-");
    std::fs::write(out.path(OUT_MARK), "").unwrap();
    std::fs::write(out.path("tmpdir"), &sneaky).unwrap();
    let next = prepare_run(run_paths(&out.0), &good()).unwrap();
    assert!(std::path::Path::new(&victim.path("pawtrail-tmp-x")).is_dir(), "not removed");
    // A link named like one, to a directory elsewhere
    let link = format!("{tmp}/pawtrail-tmp-link{}", std::process::id());
    std::os::unix::fs::symlink(victim.path("pawtrail-tmp-x"), &link).unwrap();
    assert_eq!(pawtrail::run::earlier_tmp(&link), None);
    std::fs::remove_file(&link).unwrap();
    assert_eq!(pawtrail::run::earlier_tmp(&next.tmp), Some(next.tmp.clone()));
    std::fs::remove_dir_all(&next.tmp).unwrap();
}

/// run removes the earlier run's temporary directory, silently when that works (a warning is for a removal that failed).
/// (With a PATH that has rm but not the sandbox tools, run stops right after the preparation: no sandbox needed)
#[test]
fn run_removes_the_earlier_temporary_directory_without_a_warning() {
    let out = TempDir::new("pawtrail-out-");
    let root = format!("{}/tests/fixtures/good", common::root());
    let first = prepare_run(run_paths(&out.0), &good()).unwrap();
    std::fs::write(format!("{}/x", first.tmp), "x").unwrap();
    let bin = TempDir::new("pawtrail-bin-");
    let rm = ["/usr/bin/rm", "/bin/rm"].into_iter().find(|p| std::path::Path::new(p).exists()).expect("rm");
    std::os::unix::fs::symlink(rm, bin.path("rm")).unwrap();
    let r =
        Command::new(env!("CARGO_BIN_EXE_pawtrail")).env_remove("PAWTRAIL_LANG").env("PATH", &bin.0).args(["run", &root, "--out", &out.0]).output().unwrap();
    let stderr = String::from_utf8_lossy(&r.stderr).into_owned();
    assert!(stderr.contains("bwrap is not installed"), "stopped after the preparation: {stderr}");
    let next = std::fs::read_to_string(out.path("tmpdir")).unwrap();
    std::fs::remove_dir_all(next.trim()).unwrap();
    assert!(!std::path::Path::new(&first.tmp).exists(), "the earlier temporary directory is removed");
    assert!(!stderr.contains("not removing") && !stderr.contains("could not remove"), "no warning: {stderr}");
}

/// The temporary directories are new each time (the names do not repeat, even in a row), and a directory that cannot be
/// made is an error saying why (not a retry: only a name taken already is retried)
#[test]
fn temporary_directories_are_new_each_time_and_their_errors_say_why() {
    let outs: Vec<TempDir> = (0..3).map(|_| TempDir::new("pawtrail-out-")).collect();
    let tmps: Vec<String> = outs.iter().map(|o| prepare_run(run_paths(&o.0), &good()).unwrap().tmp).collect();
    for t in &tmps {
        assert!(std::path::Path::new(t).is_dir() && util::basename(t).starts_with("pawtrail-tmp-"), "{t}");
        std::fs::remove_dir_all(t).unwrap();
    }
    assert!(tmps[0] != tmps[1] && tmps[1] != tmps[2] && tmps[0] != tmps[2], "{tmps:?}");
    let out = TempDir::new("pawtrail-out-");
    let root = format!("{}/tests/fixtures/good", common::root());
    let r = Command::new(env!("CARGO_BIN_EXE_pawtrail"))
        .env_remove("PAWTRAIL_LANG")
        .env("TMPDIR", "/no-such-dir-pawtrail")
        .args(["run", &root, "--out", &out.0])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&r.stderr);
    assert_eq!(r.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("/no-such-dir-pawtrail/pawtrail-tmp-") && stderr.contains("No such file or directory"), "{stderr}");
}

/// Without bwrap or strace, run says which is missing and how to install it (here: a PATH without either)
#[test]
fn run_without_the_sandbox_tools_says_what_to_install() {
    let out = TempDir::new("pawtrail-out-");
    let root = format!("{}/tests/fixtures/good", common::root());
    let r = Command::new(env!("CARGO_BIN_EXE_pawtrail"))
        .env_remove("PAWTRAIL_LANG")
        .env("PATH", "/no-such-dir-pawtrail")
        .args(["run", &root, "--out", &out.0])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&r.stderr);
    if let Ok(t) = std::fs::read_to_string(out.path("tmpdir")) {
        if t.contains("pawtrail-tmp-") {
            let _ = std::fs::remove_dir_all(t.trim());
        }
    }
    assert_eq!(r.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("bwrap is not installed (on Debian/Ubuntu: sudo apt-get install bubblewrap strace)"), "{stderr}");
}

#[test]
fn sandbox_args_record_stacks_for_tools_without_the_js_hook() {
    let root = format!("{}/tests/fixtures/good", common::root());
    let config = pawtrail::config::load_config(&root).unwrap();
    let p = run_paths("/o");
    let vars = pawtrail::patterns::Vars::new();
    let plain = sandbox_args(&config, &p, &vars, "/h/hook.mjs", false).unwrap();
    let stacks = sandbox_args(&config, &p, &vars, "/h/hook.mjs", true).unwrap();
    assert!(!plain.contains(&"-k".to_string()) && stacks.contains(&"-k".to_string()));
    let trace = |a: &[String]| a.iter().find(|x| x.starts_with("trace=")).cloned().unwrap();
    assert!(!trace(&plain).contains("rt_sigprocmask") && trace(&stacks).contains("rt_sigprocmask"));
    // every write syscall, each skipped where the architecture does not have it; io_uring made to fail
    for name in ["?fchmodat2", "?chown", "?utimensat", "?mknodat", "?fsetxattr", "?sendmmsg"] {
        assert!(trace(&plain).split(&['=', ','][..]).any(|n| n == name), "{name}");
    }
    assert!(plain.windows(2).any(|w| w[0] == "-e" && w[1] == "inject=io_uring_setup:error=ENOSYS"));
    assert!(plain.iter().any(|a| a == "NODE_OPTIONS") && plain.iter().any(|a| a.contains("--import=\"/h/hook.mjs\"")));
    // strace traces the sandbox from outside, in another PID namespace; inside, only the hook's logs, the coverage and
    // the temporary directory are writable, not the records
    let bwrap = plain.iter().position(|a| a == "bwrap").unwrap();
    assert!(plain[..bwrap].contains(&"--pidns-translation".to_string()) && plain[..bwrap].contains(&"/o/strace.log".to_string()));
    assert!(plain[bwrap..].contains(&"--unshare-pid".to_string()));
    let binds: Vec<&String> = plain.windows(2).filter(|w| w[0] == "--bind").map(|w| &w[1]).collect();
    assert!(binds.contains(&&"/o/hook".to_string()) && binds.contains(&&"/o/coverage".to_string()));
    assert!(!binds.iter().any(|b| *b == "/o"), "{binds:?}");
}

/// `verify` on records made by hand: the reports are written where --report says
#[test]
fn verify_writes_the_reports() {
    let root = format!("{}/tests/fixtures/good", common::root());
    let out = TempDir::new("pawtrail-out-");
    std::fs::create_dir(out.path("hook")).unwrap();
    std::fs::write(out.path(OUT_MARK), "").unwrap();
    std::fs::write(out.path("exit-code"), "0").unwrap();
    std::fs::write(out.path("strace.log"), "1  execve(\"/usr/bin/node\", [\"node\", \"t.mts\"], 0x0 /* 3 vars */) = 0\n").unwrap();
    common::seal(&out.0);
    let reports = out.path("reports");
    let r = Command::new(env!("CARGO_BIN_EXE_pawtrail"))
        .env_remove("PAWTRAIL_LANG")
        .args(["verify", &root, "--out", &out.0, "--report", &reports])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&r.stdout).into_owned() + &String::from_utf8_lossy(&r.stderr);
    assert_eq!(r.status.code(), Some(0), "{text}");
    for f in ["report.md", "report.json", "report.html", "comment.md", "manifest.json"] {
        assert!(std::path::Path::new(&format!("{reports}/{f}")).is_file(), "{f}");
    }
    assert!(text.contains("No failures"), "{text}");
}

/// The manifest of a verify: the inputs and the records by their SHA-256, the result by what does not vary, and how far
/// to trust the run; the same twice from the same records; records made by hand have no run.json and no self-check
#[test]
fn verify_writes_the_manifest_of_the_run() {
    use pawtrail::manifest::{sha256_file, Manifest};
    let root = format!("{}/tests/fixtures/good", common::root());
    let out = TempDir::new("pawtrail-out-");
    std::fs::create_dir(out.path("hook")).unwrap();
    std::fs::write(out.path(OUT_MARK), "").unwrap();
    std::fs::write(out.path("exit-code"), "0").unwrap();
    std::fs::write(out.path("strace.log"), "1  execve(\"/usr/bin/node\", [\"node\", \"t.mts\"], 0x0 /* 3 vars */) = 0\n").unwrap();
    common::seal(&out.0);
    let verify = || {
        let (code, text) = pawtrail(&["verify", &root, "--out", &out.0]);
        assert_eq!(code, Some(0), "{text}");
        let m: Manifest = serde_json::from_str(&std::fs::read_to_string(out.path("manifest.json")).unwrap()).unwrap();
        m
    };
    let m = verify();
    assert_eq!(m.format, 1);
    assert_eq!(m.pawtrail.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(m.pawtrail.sha256, sha256_file(env!("CARGO_BIN_EXE_pawtrail")));
    assert_eq!(m.records.files.get("strace.log"), sha256_file(&out.path("strace.log")).as_ref());
    assert_eq!(m.records.files.keys().collect::<Vec<_>>(), ["exit-code", "run.json", "strace.log"]);
    let inputs: Vec<&String> = m.inputs.files.files.keys().collect();
    assert_eq!(inputs, ["pawtrail.json", "pawtrail.snap", "src/app.mts", "test/check.mts"]);
    assert_eq!(m.inputs.files.files["src/app.mts"], sha256_file(&format!("{root}/src/app.mts")).unwrap());
    assert_eq!(m.inputs.command, ["node", "--test", "test/check.mts"]);
    assert!(m.run.as_ref().is_some_and(|r| r.root.is_none() && r.records.is_some()) && m.trust.self_check.is_none(), "records made by hand");
    assert!(m.result.passed && m.result.lines.contains(&"passed true".to_string()), "{:?}", m.result);
    // the same from the same records; in report.json too
    let again = verify();
    assert_eq!(
        (again.records.digest, again.inputs.files.digest, again.result.digest),
        (m.records.digest.clone(), m.inputs.files.digest.clone(), m.result.digest.clone())
    );
    let report: Value = serde_json::from_str(&std::fs::read_to_string(out.path("report.json")).unwrap()).unwrap();
    assert_eq!(report["manifest"]["result"]["digest"], m.result.digest.as_str());
    let md = std::fs::read_to_string(out.path("report.md")).unwrap();
    assert!(md.contains("## How far to trust this run") && md.contains("| Recording self-check | none in the records |"), "{md}");
    // checked against itself: reproduced, exit code 0 whatever the verdict
    let saved = out.path("expected.json");
    std::fs::copy(out.path("manifest.json"), &saved).unwrap();
    let (code, text) = pawtrail(&["verify", &root, "--out", &out.0, "--manifest", &saved]);
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("records   same") && text.contains("inputs    same") && text.contains("The result is reproduced."), "{text}");
    // a result that is not what the records give: the lines that differ
    let mut tampered: Value = serde_json::from_str(&std::fs::read_to_string(&saved).unwrap()).unwrap();
    tampered["result"]["digest"] = "0".repeat(64).into();
    tampered["result"]["lines"] = serde_json::json!(["passed false"]);
    std::fs::write(out.path("tampered.json"), tampered.to_string()).unwrap();
    let (code, text) = pawtrail(&["verify", &root, "--out", &out.0, "--manifest", &out.path("tampered.json")]);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("result    DIFFERS") && text.contains("- passed false") && text.contains("+ passed true"), "{text}");
    assert!(text.contains("The result is not reproduced from these records and inputs."), "{text}");
    // not a manifest, another format
    std::fs::write(out.path("other.json"), r#"{"format": 1}"#).unwrap();
    let (code, text) = pawtrail(&["verify", &root, "--out", &out.0, "--manifest", &out.path("other.json")]);
    assert_eq!(code, Some(2), "{text}");
    assert!(text.contains("not a manifest of pawtrail"), "{text}");
    let (code, text) = pawtrail(&["verify", &root, "--manifest"]);
    assert!(code == Some(2) && text.contains("--manifest needs a file"), "{text}");
    // another record, another digest of the records (the result is the same)
    std::fs::write(out.path("hook/x.jsonl"), "").unwrap();
    common::seal(&out.0);
    let other = verify();
    assert_ne!(other.records.digest, m.records.digest);
    assert_eq!(other.result.digest, m.result.digest);
    // a record that is not the manifest's: the file that differs
    let (code, text) = pawtrail(&["verify", &root, "--out", &out.0, "--manifest", &saved]);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("records   DIFFERS") && text.contains("hook/x.jsonl  (none) → e3b0c442…"), "{text}");
}

/// A manifest whose records were made on another machine (run.json names another root), or are not here at all: the
/// records cannot be judged again here (they name that machine's files); the inputs here are checked against the
/// manifest's, the records' hashes when they are here, and the result shown is the manifest's
#[test]
fn a_manifest_from_elsewhere_checks_the_inputs_here() {
    let root = format!("{}/tests/fixtures/good", common::root());
    let out = TempDir::new("pawtrail-out-");
    std::fs::write(out.path(OUT_MARK), "").unwrap();
    std::fs::write(out.path("exit-code"), "0").unwrap();
    std::fs::write(out.path("strace.log"), "1  execve(\"/usr/bin/node\", [\"node\", \"t.mts\"], 0x0 /* 3 vars */) = 0\n").unwrap();
    common::seal(&out.0);
    // the manifest of these records, as the machine that made them wrote it (with its run.json)
    assert_eq!(pawtrail(&["verify", &root, "--out", &out.0]).0, Some(0));
    std::fs::write(
        out.path("run.json"),
        r#"{"root": "/home/runner/work/x/x", "pawtrail": {"version": "0.1.0", "hook": "h"}, "environment": {}, "programs": []}"#,
    )
    .unwrap();
    let saved = out.path("expected.json");
    let mut m: Value = serde_json::from_str(&std::fs::read_to_string(out.path("manifest.json")).unwrap()).unwrap();
    m["records"]["files"]["run.json"] = pawtrail::manifest::sha256_file(&out.path("run.json")).unwrap().into();
    m["run"] = serde_json::from_str(&std::fs::read_to_string(out.path("run.json")).unwrap()).unwrap();
    std::fs::write(&saved, m.to_string()).unwrap();
    // judged again here, they would name the files of the other machine: refused, saying why and what to do instead
    let (code, text) = pawtrail(&["verify", &root, "--out", &out.0]);
    assert_eq!(code, Some(2), "{text}");
    assert!(text.contains("the records were made in /home/runner/work/x/x") && text.contains("verify --manifest"), "{text}");
    let (code, text) = pawtrail(&["verify", &root, "--out", &out.0, "--manifest", &saved]);
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("records   same") && text.contains("inputs    same"), "{text}");
    assert!(text.contains("the manifest's: passed, 0 failures") && text.contains("the records were made at /home/runner/work/x/x"), "{text}");
    assert!(text.contains("The inputs here are the ones the manifest's result was made from."), "{text}");
    assert!(!text.contains("# pawtrail results"), "not judged again: {text}");
    // no records here at all: the inputs only
    let empty = TempDir::new("pawtrail-out-");
    let (code, text) = pawtrail(&["verify", &root, "--out", &empty.0, "--manifest", &saved]);
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("records   (not here: not compared)"), "{text}");
    // a checkout of other inputs
    let mut other: Value = serde_json::from_str(&std::fs::read_to_string(&saved).unwrap()).unwrap();
    other["inputs"]["files"]["src/app.mts"] = "0".repeat(64).into();
    std::fs::write(out.path("other.json"), other.to_string()).unwrap();
    let (code, text) = pawtrail(&["verify", &root, "--out", &empty.0, "--manifest", &out.path("other.json")]);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("src/app.mts  00000000… → cda5fbd5…") && text.contains("are not the ones"), "{text}");
}

/// Inputs that are not the manifest's (a source changed since): the result is not reproduced, and the file is named
#[test]
fn a_manifest_of_other_inputs_is_not_reproduced() {
    let project = TempDir::new("pawtrail-proj-");
    for d in ["src", "test"] {
        std::fs::create_dir(project.path(d)).unwrap();
    }
    let fixture = format!("{}/tests/fixtures/good", common::root());
    for f in ["pawtrail.json", "pawtrail.snap", "src/app.mts", "test/check.mts"] {
        std::fs::copy(format!("{fixture}/{f}"), project.path(f)).unwrap();
    }
    let out = TempDir::new("pawtrail-out-");
    std::fs::write(out.path(OUT_MARK), "").unwrap();
    std::fs::write(out.path("exit-code"), "0").unwrap();
    std::fs::write(out.path("strace.log"), "1  execve(\"/usr/bin/node\", [\"node\", \"t.mts\"], 0x0 /* 3 vars */) = 0\n").unwrap();
    common::seal(&out.0);
    assert_eq!(pawtrail(&["verify", &project.0, "--out", &out.0]).0, Some(0));
    let saved = out.path("expected.json");
    std::fs::copy(out.path("manifest.json"), &saved).unwrap();
    std::fs::write(project.path("src/app.mts"), "export {};\n").unwrap();
    let (code, text) = pawtrail(&["verify", &project.0, "--out", &out.0, "--manifest", &saved, "--lang", "ja"]);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("入力      違う") && text.contains("src/app.mts  cda5fbd5…"), "{text}");
    assert!(text.contains("この記録と入力からは、結果は再現しませんでした。"), "{text}");
}

/// The language of the reports and of the output: English by default, Japanese with --lang ja or PAWTRAIL_LANG=ja
/// (--lang wins); anything else is an error
#[test]
fn the_language_is_chosen_with_lang_or_pawtrail_lang() {
    let root = format!("{}/tests/fixtures/good", common::root());
    let out = TempDir::new("pawtrail-out-");
    std::fs::create_dir(out.path("hook")).unwrap();
    std::fs::write(out.path(OUT_MARK), "").unwrap();
    std::fs::write(out.path("exit-code"), "0").unwrap();
    std::fs::write(out.path("strace.log"), "1  execve(\"/usr/bin/node\", [\"node\", \"t.mts\"], 0x0 /* 3 vars */) = 0\n").unwrap();
    common::seal(&out.0);
    let verify = |args: &[&str], env: Option<&str>| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pawtrail"));
        c.env_remove("PAWTRAIL_LANG").args(["verify", &root, "--out", &out.0]).args(args);
        if let Some(v) = env {
            c.env("PAWTRAIL_LANG", v);
        }
        let r = c.output().unwrap();
        (r.status.code(), String::from_utf8_lossy(&r.stdout).into_owned() + &String::from_utf8_lossy(&r.stderr))
    };
    let report = || std::fs::read_to_string(out.path("report.md")).unwrap();
    let (code, text) = verify(&["--lang", "ja"], None);
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("失敗はありません") && report().starts_with("# pawtrail の結果"), "{text}");
    assert!(std::fs::read_to_string(out.path("report.html")).unwrap().contains(r#"<html lang="ja">"#));
    let (_, text) = verify(&[], Some("ja"));
    assert!(text.contains("失敗はありません"), "{text}");
    let (_, text) = verify(&["--lang", "en"], Some("ja"));
    assert!(text.contains("No failures") && report().starts_with("# pawtrail results"), "{text}");
    for (args, env) in [(&["--lang", "fr"][..], None), (&[][..], Some("fr")), (&["--lang"][..], None)] {
        let (code, text) = verify(args, env);
        assert_eq!(code, Some(2), "{args:?} {env:?}: {text}");
    }
}

/// A coverage minimum with coverage files that measured none of the sources (broken, or about other scripts) fails; with
/// a measurement of a source it is checked as usual
#[test]
fn coverage_files_that_measure_no_source_are_missing_coverage() {
    let project = TempDir::new("pawtrail-cov-");
    std::fs::create_dir(project.path("src")).unwrap();
    let src = "export function f(a: number) {\n  return a + 1;\n}\n";
    std::fs::write(project.path("src/a.mts"), src).unwrap();
    std::fs::write(
        project.path("pawtrail.json"),
        r#"{ "sources": ["src"], "tests": ["test"], "command": ["true"], "coverage": { "functions": 100, "branches": 100 } }"#,
    )
    .unwrap();
    let measured = format!(
        r#"{{"result":[{{"scriptId":"1","url":"file://{}","functions":[{{"functionName":"","ranges":[{{"startOffset":0,"endOffset":{},"count":1}}],"isBlockCoverage":true}},{{"functionName":"f","ranges":[{{"startOffset":0,"endOffset":{},"count":1}}],"isBlockCoverage":true}}]}}]}}"#,
        project.path("src/a.mts"),
        src.len(),
        src.len() - 1
    );
    for (files, missing) in [
        (vec![r#"{"result":[]}"#.to_string()], true),
        (vec!["{ broken".to_string()], true),
        (vec![r#"{"result":[{"scriptId":"1","url":"file:///elsewhere/x.mjs","functions":[]}]}"#.to_string()], true),
        (vec!["{ broken".to_string(), measured.clone()], false),
    ] {
        let out = TempDir::new("pawtrail-out-");
        std::fs::create_dir(out.path("coverage")).unwrap();
        for (i, f) in files.iter().enumerate() {
            std::fs::write(out.path(&format!("coverage/coverage-{i}.json")), f).unwrap();
        }
        std::fs::write(out.path(OUT_MARK), "").unwrap();
        std::fs::write(out.path("exit-code"), "0").unwrap();
        std::fs::write(out.path("strace.log"), "1  execve(\"/usr/bin/true\", [\"true\"], 0x0 /* 3 vars */) = 0\n").unwrap();
        common::seal(&out.0);
        let r = Command::new(env!("CARGO_BIN_EXE_pawtrail")).env_remove("PAWTRAIL_LANG").args(["verify", &project.0, "--out", &out.0]).output().unwrap();
        let text = String::from_utf8_lossy(&r.stdout).into_owned();
        assert_eq!(text.contains("Coverage has floors but could not be measured"), missing, "{files:?}: {text}");
        assert_eq!(r.status.code(), Some(if missing { 1 } else { 0 }), "{files:?}: {text}");
    }
}

/// verify before any run: no records to verify, so nothing is written (a directory pawtrail made without its mark would
/// be refused by the next run), and the next run goes ahead
#[test]
fn verify_before_any_run_writes_nothing() {
    let root = format!("{}/tests/fixtures/good", common::root());
    let base = TempDir::new("pawtrail-out-");
    let out = base.path("fresh");
    for lang in ["en", "ja"] {
        let r = Command::new(env!("CARGO_BIN_EXE_pawtrail")).args(["verify", &root, "--out", &out, "--lang", lang]).output().unwrap();
        let text = String::from_utf8_lossy(&r.stderr).into_owned();
        assert_eq!(r.status.code(), Some(2), "{text}");
        assert!(text.contains(if lang == "en" { "no records of a run" } else { "実行の記録がありません" }), "{text}");
        assert!(text.contains("pawtrail run"), "{text}");
        assert!(!util::exists(&out), "{lang}: verify made {out}");
    }
    // an empty directory stays empty, and run may still use it
    std::fs::create_dir(&out).unwrap();
    let r = Command::new(env!("CARGO_BIN_EXE_pawtrail")).args(["verify", &root, "--out", &out]).output().unwrap();
    assert_eq!(r.status.code(), Some(2));
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);
    prepare_run(run_paths(&out), &good()).unwrap();
}

/// No records, no pass: verify without the strace log or the exit code fails
#[test]
fn verify_fails_without_the_records() {
    let root = format!("{}/tests/fixtures/good", common::root());
    for (exit, strace) in
        [(None, None), (Some("0"), None), (None, Some("1  execve(\"/usr/bin/node\", [\"node\"], 0x0 /* 3 vars */) = 0\n")), (Some("0"), Some(""))]
    {
        let out = TempDir::new("pawtrail-out-");
        std::fs::write(out.path(OUT_MARK), "").unwrap();
        if let Some(c) = exit {
            std::fs::write(out.path("exit-code"), c).unwrap();
        }
        if let Some(s) = strace {
            std::fs::write(out.path("strace.log"), s).unwrap();
        }
        let r = Command::new(env!("CARGO_BIN_EXE_pawtrail")).env_remove("PAWTRAIL_LANG").args(["verify", &root, "--out", &out.0]).output().unwrap();
        let text = String::from_utf8_lossy(&r.stdout).into_owned();
        assert_eq!(r.status.code(), Some(1), "{exit:?} {strace:?}: {text}");
        assert!(text.contains("No or broken records of the run"), "{text}");
    }
}

#[test]
fn lint_json_lists_the_sinks() {
    let root = format!("{}/tests/fixtures/bad", common::root());
    let r = Command::new(env!("CARGO_BIN_EXE_pawtrail")).env_remove("PAWTRAIL_LANG").args(["lint", &root, "--json"]).output().unwrap();
    assert_eq!(r.status.code(), Some(0), "sinks are listed, not failures");
    let v: serde_json::Value = serde_json::from_slice(&r.stdout).unwrap();
    let lines: Vec<&Value> = v["sinks"].as_array().unwrap().iter().map(|s| &s["line"]).collect();
    assert_eq!(lines, [6, 11]);
    assert_eq!(v["issues"], serde_json::json!([]));
}

/// Mistakes in pawtrail.json are errors that name the field, not silently ignored settings
#[test]
fn mistakes_in_pawtrail_json_are_reported() {
    let cases = [
        ("[]", "must be an object"),
        (r#"{"command": ["true"], "colour": 1}"#, "unknown field \"colour\""),
        (r#"{"sources": ["src"]}"#, "command is required"),
        (r#"{"command": "true"}"#, "command must be an array of strings"),
        (r#"{"command": ["true"], "sources": [1]}"#, "sources must be an array of strings"),
        (r#"{"command": ["true"], "allow": []}"#, "allow must be an object"),
        (r#"{"command": ["true"], "allow": {"other": {}}}"#, "unknown field \"allow.other\""),
        (r#"{"command": ["true"], "allow": {"tests": {"fs.read": []}}}"#, "allow.tests: unknown kind \"fs.read\""),
        (r#"{"command": ["true"], "allow": {"runtime": {}}}"#, "unknown field \"allow.runtime\""),
        (r#"{"command": ["true"], "snapshot": []}"#, "snapshot must be an object"),
        (r#"{"command": ["true"], "snapshot": {"rules": []}}"#, "unknown field \"snapshot.rules\""),
        (r#"{"command": ["true"], "snapshot": {"generalize": [["a"]]}}"#, "snapshot.generalize must be a list of [regex, replacement]"),
        (r#"{"command": ["true"], "snapshot": {"generalize": "a"}}"#, "snapshot.generalize must be a list of [regex, replacement]"),
        (r#"{"command": ["true"], "snapshot": {"generalize": [["(", "x"]]}}"#, "snapshot.generalize: regex parse error"),
        (r#"{"command": ["true"], "env": {"A": 1}}"#, "env.A must be a string"),
        (r#"{"command": ["true"], "coverage": {"lines": 101}}"#, "coverage must be"),
        (r#"{"command": ["true"], "coverage": {"statements": 50}}"#, "coverage must be"),
        (r#"{"command": ["true"], "coverage": 90}"#, "coverage must be"),
        ("{ broken", "pawtrail.json: "),
    ];
    for (text, want) in cases {
        let dir = TempDir::new("pawtrail-config-");
        std::fs::write(dir.path("pawtrail.json"), text).unwrap();
        let err = pawtrail::config::load_config(&dir.0).map(|_| ()).unwrap_err().to_string();
        assert!(err.contains(want), "{text}: {err}");
    }
    let dir = TempDir::new("pawtrail-config-");
    assert!(pawtrail::config::load_config(&dir.0).is_err(), "no pawtrail.json");
    std::fs::write(dir.path("pawtrail.json"), r#"{"command": ["true"], "coverage": {"lines": 90, "functions": 80, "branches": 70}}"#).unwrap();
    let c = pawtrail::config::load_config(&dir.0).unwrap();
    assert_eq!((c.coverage.lines, c.coverage.functions, c.coverage.branches), (Some(90.0), Some(80.0), Some(70.0)));
    std::fs::write(dir.path("pawtrail.json"), r#"{"command": ["true"], "snapshot": {"generalize": [["/cache/[^/]+$", "/cache/*"]]}}"#).unwrap();
    let c = pawtrail::config::load_config(&dir.0).unwrap();
    assert_eq!(c.generalize.iter().map(|(r, to)| (r.as_str(), to.as_str())).collect::<Vec<_>>(), [("/cache/[^/]+$", "/cache/*")]);
}

/// The records must not be inside a directory the tests can write: run refuses before starting anything (the writable
/// directory is created first, as it would be for the run)
#[test]
fn the_output_directory_must_not_be_inside_a_writable_directory() {
    let dir = TempDir::new("pawtrail-writable-");
    let writable = dir.path("w");
    std::fs::write(dir.path("pawtrail.json"), format!(r#"{{"command": ["true"], "writable": ["{writable}"]}}"#)).unwrap();
    let config = pawtrail::config::load_config(&dir.0).unwrap();
    let p = run_paths(&format!("{writable}/out"));
    let vars = pawtrail::verify::default_vars(&config, &p.tmp, &p.coverage).unwrap();
    let err = pawtrail::run::run_sandboxed(&config, &p, &vars.map, false).unwrap_err().to_string();
    if err.contains("is not installed") {
        assert!(!common::sandbox_required(), "{err}");
        eprintln!("skipped: needs bwrap and strace");
        return;
    }
    assert!(err.contains("is inside the writable directory"), "{err}");
    assert!(std::path::Path::new(&writable).is_dir(), "the writable directory is created");
}

fn pawtrail(args: &[&str]) -> (Option<i32>, String) {
    let r = Command::new(env!("CARGO_BIN_EXE_pawtrail")).env_remove("PAWTRAIL_LANG").args(args).output().unwrap();
    (r.status.code(), String::from_utf8_lossy(&r.stdout).into_owned() + &String::from_utf8_lossy(&r.stderr))
}

/// The command line: help, the version, a missing or unknown command, an unknown option, and lint's exit code
#[test]
fn the_command_line_and_its_exit_codes() {
    let (code, text) = pawtrail(&["--help"]);
    assert_eq!(code, Some(0));
    assert!(text.starts_with("usage: pawtrail"), "{text}");
    assert_eq!(pawtrail(&["-h"]).0, Some(0));
    for v in ["--version", "-V"] {
        assert_eq!(pawtrail(&[v]), (Some(0), format!("pawtrail {}\n", env!("CARGO_PKG_VERSION"))));
    }
    let (code, text) = pawtrail(&[]);
    assert_eq!(code, Some(2));
    assert!(text.starts_with("usage: pawtrail"), "{text}");
    let (code, text) = pawtrail(&["audit", "."]);
    assert_eq!(code, Some(2));
    assert!(text.contains("unknown command audit"), "{text}");
    let (code, text) = pawtrail(&["lint", ".", "--verbose"]);
    assert_eq!(code, Some(2));
    assert!(text.contains("unknown option --verbose"), "{text}");
    let fixtures = format!("{}/tests/fixtures", common::root());
    let (code, text) = pawtrail(&["lint", &format!("{fixtures}/bad")]);
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("lint: 1 file(s), 2 external operation call(s), 0 problem(s)"), "{text}");
    // the options of accept and prune are theirs
    for (args, want) in [
        (&["verify", ".", "--all"][..], "unknown option --all"),
        (&["prune", ".", "--as", "x"], "unknown option --as"),
        (&["accept", ".", "--reason"], "--reason needs a value"),
        (&["accept", ".", "--all", "1"], "--all or numbers, not both"),
    ] {
        let (code, text) = pawtrail(args);
        assert_eq!(code, Some(2), "{args:?}: {text}");
        assert!(text.contains(want), "{args:?}: {text}");
    }
}

/// The loop of a snapshot, on records made by hand: verify finds a new operation and numbers it; review lists it; accept
/// adds it (checking --as against the targets seen) and verifies again; numbers from before a change of the snapshot are
/// refused; prune removes an unused entry
/// accept and prune change pawtrail.snap only when the records of the run are there and whole, so that the verify after
/// the change can be made: a report downloaded without its records, a missing or broken strace log or exit code, or a
/// wrong argument leaves the snapshot as it was (and the same report can be used again)
#[test]
fn accept_and_prune_change_nothing_without_whole_records() {
    let project = TempDir::new("pawtrail-snap-");
    std::fs::create_dir(project.path("src")).unwrap();
    std::fs::write(
        project.path("src/a.mts"),
        "import fs from 'node:fs';\n\nexport function save(dir: string): void {\n  fs.writeFileSync(dir + '/a.txt', 'x');\n}\n",
    )
    .unwrap();
    std::fs::write(project.path("pawtrail.json"), r#"{ "sources": ["src"], "tests": ["test"], "command": ["true"] }"#).unwrap();
    let out = TempDir::new("pawtrail-out-");
    let rep = TempDir::new("pawtrail-out-");
    let tmp = pawtrail::verify::canon(&run_paths(&out.0).tmp);
    let record = serde_json::json!({
        "seq": 1, "pid": 1, "kind": "fs.write", "op": "writeFile", "target": format!("{tmp}/out/a.txt"), "test": "saves",
        "stack": format!("    at save (file://{}:4:6)", project.path("src/a.mts")),
    });
    let records = |exit: Option<&str>, strace: bool, mark: bool| {
        for f in [OUT_MARK, "exit-code", "strace.log"] {
            let _ = std::fs::remove_file(out.path(f));
        }
        std::fs::create_dir_all(out.path("hook")).unwrap();
        std::fs::write(out.path("hook/1.jsonl"), format!("{}\n{record}\n", serde_json::json!({ "seq": 0, "pid": 1, "kind": "start" }))).unwrap();
        if mark {
            std::fs::write(out.path(OUT_MARK), "").unwrap();
        }
        if let Some(c) = exit {
            std::fs::write(out.path("exit-code"), c).unwrap();
        }
        if strace {
            std::fs::write(out.path("strace.log"), "1  execve(\"/usr/bin/node\", [\"node\", \"t.mts\"], 0x0 /* 3 vars */) = 0\n").unwrap();
        }
        common::seal(&out.0);
    };
    let cmd = |args: &[&str]| {
        let mut all = args.to_vec();
        all.extend([project.0.as_str(), "--out", out.0.as_str(), "--report", rep.0.as_str()]);
        pawtrail(&all)
    };
    let snap = || std::fs::read_to_string(project.path("pawtrail.snap")).unwrap_or_default();
    records(Some("0"), true, true);
    assert_eq!(cmd(&["verify"]).0, Some(1));
    let report = std::fs::read_to_string(rep.path("report.json")).unwrap();
    for (what, exit, strace, mark, args) in [
        ("only the reports (downloaded)", None, false, false, vec!["accept", "--all"]),
        ("no strace log", Some("0"), false, true, vec!["accept", "--all"]),
        ("no exit code", None, true, true, vec!["accept", "1"]),
        ("an exit code that is not a number", Some("x"), true, true, vec!["accept", "1"]),
        ("a number that is not a new operation", Some("0"), true, true, vec!["accept", "2"]),
        ("numbers and --all", Some("0"), true, true, vec!["accept", "1", "--all"]),
    ] {
        records(exit, strace, mark);
        let (code, text) = cmd(&args);
        assert_eq!(code, Some(2), "{what}: {text}");
        assert!(!text.contains("added to pawtrail.snap"), "{what}: {text}");
        assert_eq!(snap(), "", "{what}: pawtrail.snap changed");
        assert_eq!(std::fs::read_to_string(rep.path("report.json")).unwrap(), report, "{what}: the report changed");
    }
    // records that are there but broken: the JS hook's log cut short, or the recording self-check's strace log empty
    let broken_hook = || {
        let log = out.path("hook/1.jsonl");
        std::fs::write(&log, std::fs::read_to_string(&log).unwrap() + "{\"seq\": 2, \"pid\":").unwrap();
    };
    let empty_probe = || {
        std::fs::create_dir_all(out.path("probe")).unwrap();
        std::fs::write(out.path("probe/strace.log"), "").unwrap();
    };
    // (after the last verify, the records are not those it judged; verified again, they are judged broken)
    for (what, broken, changed, judged) in [
        ("a JS hook log cut short", &broken_hook as &dyn Fn(), "hook/1.jsonl: changed", "hook/1.jsonl: EOF while parsing"),
        ("an empty self-check log", &empty_probe, "probe/strace.log: added", "self-check did not see"),
    ] {
        records(Some("0"), true, true);
        broken();
        let (code, text) = cmd(&["accept", "--all"]);
        assert_eq!(code, Some(2), "{what}: {text}");
        assert!(text.contains("pawtrail.snap not changed: the records changed since the last verify") && text.contains(changed), "{what}: {text}");
        assert_eq!(snap(), "", "{what}: pawtrail.snap changed");
        assert_eq!(std::fs::read_to_string(rep.path("report.json")).unwrap(), report, "{what}: the report changed");
        let (_, text) = cmd(&["verify"]);
        assert!(text.contains(judged), "{what}: {text}");
        let judged_report = std::fs::read_to_string(rep.path("report.json")).unwrap();
        let (code, text) = cmd(&["accept", "--all"]);
        assert_eq!(code, Some(2), "{what}: {text}");
        // (a hook log that cannot be read stops verify before it writes a report: the last one is of other records)
        assert!(text.contains("pawtrail.snap not changed: the records") && (text.contains(judged) || text.contains(changed)), "{what}: {text}");
        assert_eq!(snap(), "", "{what}: pawtrail.snap changed");
        assert_eq!(std::fs::read_to_string(rep.path("report.json")).unwrap(), judged_report, "{what}: the report changed");
        let _ = std::fs::remove_dir_all(out.path("probe"));
        records(Some("0"), true, true);
        assert_eq!(cmd(&["verify"]).0, Some(1));
    }
    // a JS hook log that cannot be read though the records' hashes are those verify judged (an empty directory has none):
    // accept says the snapshot was not changed; verify, which changes nothing, gives the error alone
    records(Some("0"), true, true);
    assert_eq!(cmd(&["verify"]).0, Some(1));
    let report = std::fs::read_to_string(rep.path("report.json")).unwrap();
    std::fs::create_dir(out.path("hook/2.jsonl")).unwrap();
    let (code, text) = cmd(&["accept", "--all"]);
    assert_eq!(code, Some(2), "{text}");
    assert!(text.contains("pawtrail.snap not changed: the records of the run are missing or broken") && text.contains("hook/2.jsonl"), "{text}");
    assert_eq!((snap(), std::fs::read_to_string(rep.path("report.json")).unwrap()), (String::new(), report));
    let (code, text) = cmd(&["verify"]);
    assert_eq!(code, Some(2), "{text}");
    assert!(text.contains("hook/2.jsonl") && !text.contains("not changed"), "{text}");
    std::fs::remove_dir(out.path("hook/2.jsonl")).unwrap();
    // the tests' command that never started; run.json that cannot be read (not missing: its error says why)
    records(Some("0"), false, true);
    std::fs::write(out.path("strace.log"), "1  execve(\"/usr/bin/nope\", [\"nope\"], 0x0 /* 3 vars */) = -1 ENOENT (No such file or directory)\n").unwrap();
    common::seal(&out.0);
    let (code, text) = cmd(&["verify"]);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("strace.log: the tests' command never started"), "{text}");
    records(Some("0"), true, true);
    std::fs::remove_file(out.path("run.json")).unwrap();
    std::fs::create_dir(out.path("run.json")).unwrap();
    let (code, text) = cmd(&["verify"]);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("run.json: Is a directory") && !text.contains("run.json: missing"), "{text}");
    std::fs::remove_dir(out.path("run.json")).unwrap();
    // a snapshot file that cannot be read: accept says why, and changes nothing (not read as an empty one, which is
    // not the snapshot verify judged with)
    records(Some("0"), true, true);
    std::fs::write(project.path("pawtrail.snap"), "{\"site\":\"src/a.mts#other\",\"kind\":\"fs.write\",\"target\":\"/x\"}\n").unwrap();
    assert_eq!(cmd(&["verify"]).0, Some(1));
    std::fs::remove_file(project.path("pawtrail.snap")).unwrap();
    std::fs::create_dir(project.path("pawtrail.snap")).unwrap();
    let (code, text) = cmd(&["accept", "--all"]);
    assert_eq!(code, Some(2), "{text}");
    assert!(text.contains("pawtrail.snap: Is a directory"), "{text}");
    std::fs::remove_dir(project.path("pawtrail.snap")).unwrap();
    records(Some("0"), true, true);
    assert_eq!(cmd(&["verify"]).0, Some(1));
    records(Some("0"), false, true);
    let (_, text) = cmd(&["accept", "1"]);
    assert!(text.contains("pawtrail.snap not changed: the records changed since the last verify") && text.contains("strace.log: missing"), "{text}");
    // with whole records, verified; a failure that remains (the tests failed) gives 1
    records(Some("1"), true, true);
    assert_eq!(cmd(&["verify"]).0, Some(1));
    let (code, text) = cmd(&["accept", "1"]);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("accept: 1 entry added to pawtrail.snap") && text.contains("The test command failed (exit code 1)"), "{text}");
    assert!(snap().contains("src/a.mts#save"), "{}", snap());
    // prune: the same, for an entry no operation uses
    let with_unused = snap() + "{\"site\":\"src/a.mts#save\",\"kind\":\"exec\",\"target\":\"git\"}\n";
    std::fs::write(project.path("pawtrail.snap"), &with_unused).unwrap();
    records(Some("0"), true, true);
    assert_eq!(cmd(&["verify"]).0, Some(0));
    for (exit, strace, mark) in [(None, false, false), (Some("0"), false, true), (None, true, true)] {
        records(exit, strace, mark);
        assert_eq!(cmd(&["prune", "--all"]).0, Some(2));
        assert_eq!(snap(), with_unused);
    }
    for broken in [&broken_hook as &dyn Fn(), &empty_probe] {
        records(Some("0"), true, true);
        broken();
        assert_eq!(cmd(&["prune", "--all"]).0, Some(2));
        assert_eq!(snap(), with_unused);
        let _ = std::fs::remove_dir_all(out.path("probe"));
    }
    records(Some("0"), true, true);
    let (code, text) = cmd(&["prune", "--all"]);
    assert_eq!(code, Some(0), "{text}");
    assert!(!snap().contains("git"), "{}", snap());
}

#[test]
fn the_snapshot_is_reviewed_and_changed_on_the_command_line() {
    let project = TempDir::new("pawtrail-snap-");
    std::fs::create_dir(project.path("src")).unwrap();
    let src = "import fs from 'node:fs';\n\nexport function save(dir: string): void {\n  fs.writeFileSync(dir + '/a.txt', 'x');\n}\n\nexport function load(): void {\n  require('node:child_process').spawnSync('git');\n}\n";
    std::fs::write(project.path("src/a.mts"), src).unwrap();
    std::fs::write(project.path("pawtrail.json"), r#"{ "sources": ["src"], "tests": ["test"], "command": ["true"] }"#).unwrap();
    let out = TempDir::new("pawtrail-out-");
    std::fs::create_dir(out.path("hook")).unwrap();
    std::fs::write(out.path(OUT_MARK), "").unwrap();
    std::fs::write(out.path("exit-code"), "0").unwrap();
    std::fs::write(out.path("strace.log"), "1  execve(\"/usr/bin/node\", [\"node\", \"t.mts\"], 0x0 /* 3 vars */) = 0\n").unwrap();
    let tmp = pawtrail::verify::canon(&run_paths(&out.0).tmp);
    let record = serde_json::json!({
        "seq": 1, "pid": 1, "kind": "fs.write", "op": "writeFile", "target": format!("{tmp}/out/a.txt"), "test": "saves",
        "stack": format!("    at save (file://{}:4:6)", project.path("src/a.mts")),
    });
    std::fs::write(out.path("hook/1.jsonl"), format!("{}\n{record}\n", serde_json::json!({ "seq": 0, "pid": 1, "kind": "start" }))).unwrap();
    common::seal(&out.0);
    let cmd = |args: &[&str]| {
        let mut all = args.to_vec();
        all.extend([project.0.as_str(), "--out", out.0.as_str()]);
        pawtrail(&all)
    };
    let snap = || std::fs::read_to_string(project.path("pawtrail.snap")).unwrap_or_default();

    let (code, text) = cmd(&["verify"]);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("| 1 | `src/a.mts#save` (src/a.mts:4) | fs.write |  | `{tmp}/out/a.txt` |"), "{text}");
    let (code, text) = cmd(&["review"]);
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("  src/a.mts#save    function save(dir: string): void\n    [1] fs.write {tmp}/out/a.txt  (1 time)"), "{text}");
    assert!(text.contains("tests: saves"), "{text}");
    assert!(text.contains("Accept: pawtrail accept <n>") && !text.contains("No differences"), "{text}");
    let (code, text) = cmd(&["accept", "2"]);
    assert_eq!((code, text.contains("2 is not a new operation of the last verify")), (Some(2), true), "{text}");
    let (code, text) = cmd(&["accept", "1", "--as", "{tmp}/elsewhere/**"]);
    assert_eq!((code, text.contains("does not match {tmp}/out/a.txt")), (Some(2), true), "{text}");
    assert_eq!(snap(), "", "nothing written");
    let (code, text) = cmd(&["accept", "1", "--as", "{tmp}/**", "--reason", "the output"]);
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("accept: 1 entry added to pawtrail.snap") && text.contains("No failures"), "{text}");
    assert_eq!(snap(), "{\"pawtrail-snapshot\":1}\n{\"site\":\"src/a.mts#save\",\"kind\":\"fs.write\",\"target\":\"{tmp}/**\",\"reason\":\"the output\"}\n");
    // the numbers of a verify before the snapshot changed
    std::fs::write(project.path("pawtrail.snap"), snap() + "{\"site\":\"src/a.mts#load\",\"kind\":\"exec\",\"target\":\"git\"}\n").unwrap();
    let (code, text) = cmd(&["review"]);
    assert_eq!((code, text.contains("pawtrail.snap changed since the last verify")), (Some(2), true), "{text}");
    let (code, text) = cmd(&["verify"]);
    assert_eq!(code, Some(0), "an unused entry is reported only: {text}");
    let (_, text) = cmd(&["review"]);
    assert!(
        text.contains("Unused entries (reported only: the tests did not reach them, or the tool no longer does this): 1") && text.contains("[1] exec git"),
        "{text}"
    );
    assert!(text.contains("remove unused entries: pawtrail prune <n>") && !text.contains("No differences"), "{text}");
    let (code, text) = cmd(&["accept", "1"]);
    assert_eq!((code, text.contains("1 is not a new operation")), (Some(2), true), "{text}");
    let (code, text) = cmd(&["prune", "--all"]);
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("prune: 1 entry removed from pawtrail.snap"), "{text}");
    assert!(!snap().contains("load"), "{}", snap());
    let (code, text) = cmd(&["review"]);
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("No differences from the snapshot.") && !text.contains("Accept:"), "{text}");
}

/// Coverage below its floor: the failure, and where (the CI log is often all one has), in either language
#[test]
fn coverage_below_the_floor_says_where() {
    let project = TempDir::new("pawtrail-cov-");
    std::fs::create_dir(project.path("src")).unwrap();
    let src = "export function f(a: number) {\n  if (a > 0) {\n    return a + 1;\n  }\n  return 0;\n}\n";
    std::fs::write(project.path("src/a.mts"), src).unwrap();
    std::fs::write(project.path("pawtrail.json"), r#"{ "sources": ["src"], "command": ["true"], "coverage": { "lines": 100 } }"#).unwrap();
    // f ran, its if never did
    let start = src.find("if").unwrap();
    let end = src.find("  return 0").unwrap();
    let measured = format!(
        r#"{{"result":[{{"scriptId":"1","url":"file://{}","functions":[{{"functionName":"","ranges":[{{"startOffset":0,"endOffset":{},"count":1}}],"isBlockCoverage":true}},{{"functionName":"f","ranges":[{{"startOffset":0,"endOffset":{},"count":1}},{{"startOffset":{start},"endOffset":{end},"count":0}}],"isBlockCoverage":true}}]}}]}}"#,
        project.path("src/a.mts"),
        src.len(),
        src.len() - 1
    );
    let out = TempDir::new("pawtrail-out-");
    std::fs::create_dir(out.path("coverage")).unwrap();
    std::fs::write(out.path("coverage/coverage-0.json"), measured).unwrap();
    std::fs::write(out.path(OUT_MARK), "").unwrap();
    std::fs::write(out.path("exit-code"), "0").unwrap();
    std::fs::write(out.path("strace.log"), "1  execve(\"/usr/bin/true\", [\"true\"], 0x0 /* 3 vars */) = 0\n").unwrap();
    common::seal(&out.0);
    let (code, text) = pawtrail(&["verify", &project.0, "--out", &out.0]);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("Coverage below the floor (lines "), "{text}");
    assert!(text.contains("Not covered:\n  src/a.mts: lines 2-3\n  src/a.mts:2:3: branch: if (a > 0) {"), "{text}");
    let (_, text) = pawtrail(&["verify", &project.0, "--out", &out.0, "--lang", "ja"]);
    assert!(text.contains("通らなかったところ:"), "{text}");
}

/// run refuses to clear what is not its own output: the audited directory, one around it, the home, the temporary
/// directory, the root, or something that is not a directory
#[test]
fn run_refuses_to_clear_directories_that_are_not_its_output() {
    let config = good();
    let file = TempDir::new("pawtrail-notdir-");
    std::fs::write(file.path("f"), "x").unwrap();
    for out in [config.root.clone(), util::dirname(&config.root), util::home_dir(), util::tmp_dir(), "/".into(), file.path("f")] {
        let err = pawtrail::run::check_out_dir(&out, &config).unwrap_err().to_string();
        assert!(err.contains("run clears the output directory") || err.contains("not a directory"), "{out}: {err}");
    }
}

/// The records must not be the writable directory itself either
#[test]
fn the_output_directory_must_not_be_a_writable_directory() {
    let dir = TempDir::new("pawtrail-writable-");
    let writable = dir.path("w");
    std::fs::create_dir(&writable).unwrap();
    std::fs::write(dir.path("pawtrail.json"), format!(r#"{{"command": ["true"], "writable": ["{writable}"]}}"#)).unwrap();
    let config = pawtrail::config::load_config(&dir.0).unwrap();
    let p = run_paths(&writable);
    let vars = pawtrail::verify::default_vars(&config, &p.tmp, &p.coverage).unwrap();
    let err = pawtrail::run::run_sandboxed(&config, &p, &vars.map, false).unwrap_err().to_string();
    if err.contains("is not installed") {
        assert!(!common::sandbox_required(), "{err}");
        return;
    }
    assert!(err.contains("is inside the writable directory"), "{err}");
}

/// The recording self-check: every step of the probe must be in its records; what is not is named
#[test]
fn the_recording_self_check_names_what_the_records_lack() {
    let out = TempDir::new("pawtrail-probe-");
    let p = run_paths(&out.0);
    let pp = pawtrail::run::probe_paths(&p);
    std::fs::create_dir_all(&pp.hook).unwrap();
    let all = [
        r#"1  execve("/usr/bin/pawtrail", ["pawtrail", "__probe"], 0x0 /* 3 vars */) = 0"#,
        r#"1  openat(AT_FDCWD</r>, "/t/pawtrail-probe-file", O_WRONLY|O_CREAT|O_TRUNC|O_CLOEXEC, 0666) = 3</t/pawtrail-probe-file>"#,
        r#"1  chmod("/t/pawtrail-probe-file", 0600) = 0"#,
        r#"1  fchmod(3</t/pawtrail-probe-file>, 0644) = 0"#,
        r#"1  rename("/t/pawtrail-probe-file", "/t/pawtrail-probe-moved") = 0"#,
        r#"1  unlink("/t/pawtrail-probe-moved") = 0"#,
        r#"1  openat(AT_FDCWD</r>, "/pawtrail-probe-denied", O_WRONLY|O_CREAT|O_TRUNC|O_CLOEXEC, 0666) = -1 EROFS (Read-only file system)"#,
        r#"1  connect(3<socket:[1]>, {sa_family=AF_INET, sin_port=htons(9), sin_addr=inet_addr("127.0.0.1")}, 16) = -1 ECONNREFUSED (Connection refused)"#,
        r#"1  sendto(3<socket:[2]>, "x", 1, MSG_NOSIGNAL, {sa_family=AF_INET, sin_port=htons(9), sin_addr=inet_addr("127.0.0.1")}, 16) = 1"#,
        r#"1  vfork() = 2"#,
        r#"2  execve("/usr/bin/true", ["true"], 0x0 /* 3 vars */) = 0"#,
    ];
    std::fs::write(&pp.strace, all.join("\n")).unwrap();
    assert_eq!(pawtrail::run::check_probe(&p, "/r", false), Vec::<String>::new());
    // A strace that no longer shows what pawtrail reads: the steps it missed are named
    let lacking: Vec<&str> = all.iter().copied().filter(|l| !l.contains("fchmod(") && !l.contains("sendto(") && !l.contains("EROFS")).collect();
    std::fs::write(&pp.strace, lacking.join("\n")).unwrap();
    assert_eq!(pawtrail::run::check_probe(&p, "/r", false), ["a mode through a descriptor", "a write the sandbox denied", "a datagram"]);
    // Each step by its own syscall and target: a datagram is not a connection, the probe's own start is not the program it
    // starts, a write elsewhere is not the probe's
    let without = |cut: &[&str]| -> Vec<String> {
        let kept: Vec<&str> = all.iter().copied().filter(|l| !cut.iter().any(|c| l.contains(c))).collect();
        std::fs::write(&pp.strace, kept.join("\n")).unwrap();
        pawtrail::run::check_probe(&p, "/r", false)
    };
    assert_eq!(without(&["connect("]), ["a connection"]);
    assert_eq!(without(&["/usr/bin/true"]), ["a started process"]);
    // For a JavaScript tool: Node's write, in strace's records and in the hook's (a record of another write is not it); and
    // the program started is node
    let js = check_probe_js(&p, &pp, &all);
    assert_eq!(js, ["a started process", "Node's write", "the JS hook's record of Node's write"]);
    let mut with_node: Vec<&str> = all.to_vec();
    with_node.extend([
        r#"2  execve("/usr/bin/node", ["node", "-e", "x"], 0x0 /* 3 vars */) = 0"#,
        r#"2  openat(AT_FDCWD</r>, "/t/pawtrail-probe-js", O_WRONLY|O_CREAT|O_TRUNC|O_CLOEXEC, 0666) = 3</t/pawtrail-probe-js>"#,
    ]);
    let hook = |target: &str| {
        let rec = serde_json::json!({ "seq": 1, "pid": 2, "kind": "fs.write", "op": "writeFile", "target": target });
        std::fs::write(format!("{}/hook-2-1.jsonl", pp.hook), format!("{rec}\n")).unwrap();
    };
    hook("/t/other");
    assert_eq!(check_probe_js(&p, &pp, &with_node), ["the JS hook's record of Node's write"]);
    hook("/t/pawtrail-probe-js");
    assert_eq!(check_probe_js(&p, &pp, &with_node), Vec::<String>::new());
    std::fs::remove_file(&pp.strace).unwrap();
    assert_eq!(pawtrail::run::check_probe(&p, "/r", false), [format!("{}: missing", pp.strace)]);
}

fn check_probe_js(p: &pawtrail::run::RunPaths, pp: &pawtrail::run::RunPaths, all: &[&str]) -> Vec<String> {
    std::fs::write(&pp.strace, all.join("\n")).unwrap();
    pawtrail::run::check_probe(p, "/r", true)
}

/// A run whose recording is broken fails, saying so: here strace's records of the probe lose its datagram
#[test]
fn a_broken_recording_fails_the_run() {
    if !common::sandbox_usable() {
        return;
    }
    let root = format!("{}/tests/fixtures/good", common::root());
    let out = TempDir::new("pawtrail-broken-");
    let (code, text) = pawtrail(&["run", &root, "--out", &out.0]);
    assert_eq!(code, Some(0), "{text}");
    let log = out.path("probe/strace.log");
    let kept: Vec<String> = std::fs::read_to_string(&log).unwrap().lines().filter(|l| !l.contains("sendto(")).map(String::from).collect();
    std::fs::write(&log, kept.join("\n")).unwrap();
    let (code, text) = pawtrail(&["verify", &root, "--out", &out.0]);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("the recording self-check did not see: a datagram"), "{text}");
    if let Ok(t) = std::fs::read_to_string(out.path("tmpdir")) {
        if t.contains("pawtrail-tmp-") {
            let _ = std::fs::remove_dir_all(t.trim());
        }
    }
}

/// For a JavaScript tool the probe runs Node with the JS hook (its record is in the probe's hook logs); without V8
/// coverage (no Node process wrote any), the report has no coverage rather than every file "not loaded"
#[test]
fn a_javascript_tool_probes_node_and_coverage_needs_node_coverage() {
    if !common::sandbox_usable() {
        return;
    }
    let root = format!("{}/tests/fixtures/good", common::root());
    let out = TempDir::new("pawtrail-probe-node-");
    let (code, text) = pawtrail(&["run", &root, "--out", &out.0]);
    if let Ok(t) = std::fs::read_to_string(out.path("tmpdir")) {
        if t.contains("pawtrail-tmp-") {
            let _ = std::fs::remove_dir_all(t.trim());
        }
    }
    assert_eq!(code, Some(0), "{text}");
    let logs: String = std::fs::read_dir(out.path("probe/hook")).unwrap().map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap()).collect();
    assert!(logs.contains(pawtrail::run::PROBE_JS), "the probe's Node wrote through the hook: {logs}");
    let report = |out: &TempDir| -> Value { serde_json::from_str(&std::fs::read_to_string(out.path("report.json")).unwrap()).unwrap() };
    assert!(report(&out)["coverage"].is_array());
    for e in std::fs::read_dir(out.path("coverage")).unwrap() {
        std::fs::remove_file(e.unwrap().path()).unwrap();
    }
    // (as records of a run that wrote no coverage)
    common::seal(&out.0);
    let (code, text) = pawtrail(&["verify", &root, "--out", &out.0]);
    assert_eq!(code, Some(0), "{text}");
    assert!(report(&out).get("coverage").is_none_or(|c| c.is_null()), "{}", report(&out)["coverage"]);
}

/// The records of a run moved elsewhere, as CI's artifact has them (no mark, no tmpdir): verify judges them by the paths
/// of the run (run.json), so the run's own writes (V8 coverage, the hook's records) stay pawtrail's and the result is the
/// same; run does not take the directory for its own
#[test]
fn records_moved_elsewhere_are_judged_as_where_they_were_made() {
    if !common::sandbox_usable() {
        return;
    }
    fn copy(from: &std::path::Path, to: &std::path::Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            let name = e.file_name();
            if name == OUT_MARK || name == "tmpdir" {
                continue;
            }
            if e.file_type().unwrap().is_dir() {
                copy(&e.path(), &to.join(&name));
            } else {
                std::fs::copy(e.path(), to.join(&name)).unwrap();
            }
        }
    }
    let root = format!("{}/tests/fixtures/good", common::root());
    let out = TempDir::new("pawtrail-made-");
    let (code, text) = pawtrail(&["run", &root, "--out", &out.0]);
    if let Ok(t) = std::fs::read_to_string(out.path("tmpdir")) {
        if t.contains("pawtrail-tmp-") {
            let _ = std::fs::remove_dir_all(t.trim());
        }
    }
    assert_eq!(code, Some(0), "{text}");
    let moved = TempDir::new("pawtrail-moved-");
    copy(std::path::Path::new(&out.0), std::path::Path::new(&moved.path("artifact")));
    let artifact = moved.path("artifact");
    let (code, text) = pawtrail(&["verify", &root, "--out", &artifact]);
    assert_eq!(code, Some(0), "{text}");
    let digest = |dir: &str| -> Value {
        let m: Value = serde_json::from_str(&std::fs::read_to_string(format!("{dir}/manifest.json")).unwrap()).unwrap();
        m["result"].clone()
    };
    assert_eq!(digest(&artifact), digest(&out.0));
    let (code, text) = pawtrail(&["verify", &root, "--out", &artifact, "--manifest", &out.path("manifest.json")]);
    assert_eq!(code, Some(0), "{text}");
    // not run's directory: run refuses to clear it
    let (code, text) = pawtrail(&["run", &root, "--out", &artifact]);
    assert_eq!(code, Some(2), "{text}");
    assert!(text.contains("not pawtrail's output directory") && util::exists(&format!("{artifact}/strace.log")), "{text}");
}

/// Records that are no longer those the run left (a strace log cut short, a JS hook log or the self-check's records
/// lost) are judged broken: what they lost is not judged, and could hide what the tests did (here, the denied writes and
/// connection of the bad fixture). accept and prune change nothing then. And verify --manifest on the directory of the
/// manifest it compares with leaves that manifest as it was, so a second comparison does not compare the result with itself
#[test]
fn records_changed_after_the_run_are_judged_broken() {
    if !common::sandbox_usable() {
        return;
    }
    fn copy(from: &std::path::Path, to: &std::path::Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            if e.file_type().unwrap().is_dir() {
                copy(&e.path(), &to.join(e.file_name()));
            } else {
                std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
        }
    }
    let project = TempDir::new("pawtrail-bad-");
    copy(std::path::Path::new(&format!("{}/tests/fixtures/bad", common::root())), std::path::Path::new(&project.0));
    let snap = || std::fs::read_to_string(project.path("pawtrail.snap")).unwrap();
    let before = snap();
    let out = TempDir::new("pawtrail-out-");
    let (code, text) = pawtrail(&["run", &project.0, "--out", &out.0]);
    if let Ok(t) = std::fs::read_to_string(out.path("tmpdir")) {
        if t.contains("pawtrail-tmp-") {
            let _ = std::fs::remove_dir_all(t.trim());
        }
    }
    assert_eq!(code, Some(1), "{text}");
    let whole = TempDir::new("pawtrail-whole-");
    for d in ["hook", "probe"] {
        copy(std::path::Path::new(&out.path(d)), std::path::Path::new(&whole.path(d)));
    }
    for f in ["strace.log", "run.json"] {
        std::fs::copy(out.path(f), whole.path(f)).unwrap();
    }
    let restore = || {
        let _ = std::fs::remove_dir_all(out.path("probe"));
        copy(std::path::Path::new(&whole.0), std::path::Path::new(&out.0));
    };
    let hook_log = std::fs::read_dir(out.path("hook")).unwrap().map(|e| e.unwrap().path()).find(|f| f.extension().is_some_and(|x| x == "jsonl")).unwrap();
    let cut_strace = || {
        let log = std::fs::read_to_string(out.path("strace.log")).unwrap();
        let lines: Vec<&str> = log.lines().collect();
        std::fs::write(out.path("strace.log"), lines[..lines.len() / 2].join("\n") + "\n").unwrap();
    };
    let lose_hook_log = || std::fs::remove_file(&hook_log).unwrap();
    let lose_probe = || std::fs::remove_dir_all(out.path("probe")).unwrap();
    // (run.json lost or cut short too: nothing then says what the run left, which is broken as well)
    let lose_run_json = || {
        cut_strace();
        std::fs::remove_file(out.path("run.json")).unwrap();
    };
    let cut_run_json = || {
        cut_strace();
        let t = std::fs::read_to_string(out.path("run.json")).unwrap();
        std::fs::write(out.path("run.json"), &t[..t.len() / 2]).unwrap();
    };
    for (what, broken, wanted) in [
        ("a strace log cut short", &cut_strace as &dyn Fn(), "strace.log: changed"),
        ("a JS hook log lost", &lose_hook_log, ": missing"),
        ("the self-check's records lost", &lose_probe, "probe/strace.log: missing"),
        ("a strace log cut short and run.json lost", &lose_run_json, "run.json: missing"),
        ("a strace log cut short and run.json cut short", &cut_run_json, "run.json: broken"),
    ] {
        restore();
        broken();
        let (code, text) = pawtrail(&["verify", &project.0, "--out", &out.0]);
        assert_eq!(code, Some(1), "{what}: {text}");
        assert!(text.contains("No or broken records of the run") && text.contains(wanted), "{what}: {text}");
        for args in [["accept", "--all"], ["prune", "--all"]] {
            let (code, text) = pawtrail(&[args[0], args[1], &project.0, "--out", &out.0]);
            assert_eq!(code, Some(2), "{what}, {args:?}: {text}");
            assert_eq!(snap(), before, "{what}, {args:?}: pawtrail.snap changed");
        }
    }
    restore();
    let (code, text) = pawtrail(&["verify", &project.0, "--out", &out.0]);
    assert_eq!(code, Some(1), "{text}");
    assert!(!text.contains("records-missing") && !text.contains("not those the run left"), "{text}");
    // verify --manifest on the manifest's own directory: compared, the manifest and the reports left as they are
    let manifest = out.path("manifest.json");
    let signed = std::fs::read_to_string(&manifest).unwrap();
    let report = std::fs::read_to_string(out.path("report.json")).unwrap();
    let (code, text) = pawtrail(&["verify", &project.0, "--out", &out.0, "--manifest", &manifest]);
    assert_eq!(code, Some(0), "{text}");
    cut_strace();
    for _ in 0..2 {
        let (code, text) = pawtrail(&["verify", &project.0, "--out", &out.0, "--manifest", &manifest]);
        assert_eq!(code, Some(1), "{text}");
        assert!(text.contains("reports not written") && text.contains("result    DIFFERS"), "{text}");
        assert_eq!(std::fs::read_to_string(&manifest).unwrap(), signed);
        assert_eq!(std::fs::read_to_string(out.path("report.json")).unwrap(), report);
    }
    // the same through a hard link or a symbolic link to it from elsewhere
    let links = TempDir::new("pawtrail-out-");
    std::fs::hard_link(&manifest, links.path("hard.json")).unwrap();
    std::os::unix::fs::symlink(&manifest, links.path("soft.json")).unwrap();
    for link in [links.path("hard.json"), links.path("soft.json")] {
        for _ in 0..2 {
            let (code, text) = pawtrail(&["verify", &project.0, "--out", &out.0, "--manifest", &link]);
            assert_eq!(code, Some(1), "{link}: {text}");
            assert!(text.contains("reports not written") && text.contains("result    DIFFERS"), "{link}: {text}");
            assert_eq!(std::fs::read_to_string(&manifest).unwrap(), signed, "{link}");
            assert_eq!(std::fs::read_to_string(out.path("report.json")).unwrap(), report, "{link}");
        }
    }
    // with --report elsewhere, the reports are written there
    let rep = TempDir::new("pawtrail-out-");
    let (code, text) = pawtrail(&["verify", &project.0, "--out", &out.0, "--manifest", &manifest, "--report", &rep.0]);
    assert_eq!(code, Some(1), "{text}");
    assert!(util::exists(&rep.path("manifest.json")) && std::fs::read_to_string(&manifest).unwrap() == signed, "{text}");
    // run would write its own manifest over it, or clear the directory that holds it (with the reports elsewhere): refused
    // before anything is cleared
    let hard = links.path("hard.json");
    for (given, args) in [(&manifest, vec![]), (&manifest, vec!["--report", rep.0.as_str()]), (&hard, vec![])] {
        let mut all = vec!["run", project.0.as_str(), "--out", out.0.as_str(), "--manifest", given.as_str()];
        all.extend(args.iter().copied());
        let (code, text) = pawtrail(&all);
        assert_eq!(code, Some(2), "{args:?}: {text}");
        assert!(text.contains("the run would delete it or write its own over it: move it out of"), "{args:?}: {text}");
        assert!(util::exists(&out.path("strace.log")) && std::fs::read_to_string(&manifest).unwrap() == signed, "{args:?}: {text}");
    }
}

/// The home and the temporary directory come from HOME and TMPDIR (a trailing slash aside): run refuses to clear them
#[test]
fn run_takes_home_and_tmpdir_from_the_environment() {
    let root = format!("{}/tests/fixtures/good", common::root());
    let dir = TempDir::new("pawtrail-env-");
    for (var, value) in [("HOME", dir.0.clone()), ("TMPDIR", dir.0.clone()), ("TMPDIR", format!("{}/", dir.0))] {
        let r =
            Command::new(env!("CARGO_BIN_EXE_pawtrail")).env_remove("PAWTRAIL_LANG").env(var, &value).args(["run", &root, "--out", &dir.0]).output().unwrap();
        let text = String::from_utf8_lossy(&r.stderr).into_owned();
        assert_eq!(r.status.code(), Some(2), "{var}={value}: {text}");
        assert!(text.contains("run clears the output directory"), "{var}={value}: {text}");
    }
}
