//! Runs the audited command inside the sandbox (bubblewrap: read-only file system except its own temporary directory, no
//! network except loopback, its own PID namespace) under strace, with the JS hook in every Node process that inherits the
//! environment. The hook (assets/hook.mjs, JavaScript: it runs inside the audited Node processes) is embedded, and written
//! to a temporary directory that the sandbox can only read.
//!
//! strace runs outside the sandbox and traces it: the audited processes cannot see it (another PID namespace) nor write
//! its log, the exit code or the path of the temporary directory (the output directory is read-only inside; only the hook's
//! logs and the V8 coverage, written from inside by design, are writable).

use crate::config::Config;
use crate::patterns::{expand, Vars};
use crate::strace::STRACE_SYSCALLS;
use crate::util;
use anyhow::{anyhow, bail, Result};
use std::process::{Command, Stdio};

const HOOK_SOURCE: &str = include_str!("../assets/hook.mjs");

/// The file that marks a directory as pawtrail's output, so that run clears only such a directory
pub const OUT_MARK: &str = ".pawtrail-out";

/// What an output directory of earlier versions (without the mark) may hold
const OUT_FILES: [&str; 9] = ["hook", "coverage", "strace.log", "tmpdir", "exit-code", "report.md", "report.json", "report.html", "comment.md"];

pub struct RunPaths {
    pub out: String,
    pub tmp: String,
    pub hook: String,
    pub strace: String,
    /// V8 coverage of every process (NODE_V8_COVERAGE)
    pub coverage: String,
}

/// The sandbox's temporary directory (TMPDIR) is a fresh directory under the OS temp directory, not under --out: --out is
/// usually inside the audited repository, and tests that create "repositories" in TMPDIR would find the real one around it.
/// Its path is kept in <out>/tmpdir for verify.
pub fn run_paths(out: &str) -> RunPaths {
    let f = util::join(&[out, "tmpdir"]);
    let tmp = std::fs::read_to_string(&f).map(|s| util::js_trim(&s).to_string()).unwrap_or_else(|_| util::join(&[&util::tmp_dir(), "pawtrail-tmp"]));
    RunPaths { out: out.into(), tmp, hook: util::join(&[out, "hook"]), strace: util::join(&[out, "strace.log"]), coverage: util::join(&[out, "coverage"]) }
}

/// The temporary directory of an earlier run, if `dir` is one: a directory (not a link) directly in the OS temporary
/// directory, named pawtrail-tmp-*, once `..` and links are resolved
pub fn earlier_tmp(dir: &str) -> Option<String> {
    let base = util::realpath(&util::tmp_dir())?;
    let meta = std::fs::symlink_metadata(dir).ok()?;
    let real = util::realpath(dir)?;
    (meta.is_dir() && util::dirname(&real) == base && util::basename(&real).starts_with("pawtrail-tmp-") && util::normalize(dir) == real).then_some(real)
}

/// Removes the temporary directory of an earlier run with rm(1) (it walks trees deeper than PATH_MAX). A failure is only a
/// warning.
fn remove_tree(dir: &str) {
    let Some(dir) = earlier_tmp(dir) else {
        eprintln!("pawtrail: not removing {dir}: not a temporary directory of pawtrail");
        return;
    };
    let dir = dir.as_str();
    // pawtrail: exec rm -- removes the temporary directory of the earlier run (see above)
    let ok = Command::new("rm").args(["-rf", "--", dir]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    if !ok {
        eprintln!("pawtrail: could not remove {dir}");
    }
}

fn mkdtemp(prefix: &str) -> Result<String> {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut seed =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1) ^ ((std::process::id() as u64) << 32);
    for _ in 0..100 {
        let mut s = String::from(prefix);
        for _ in 0..6 {
            // xorshift
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            s.push(CHARS[(seed % CHARS.len() as u64) as usize] as char);
        }
        // pawtrail: fs.write {tmp}/pawtrail-tmp-*, {tmp}/pawtrail-hook-* -- the sandbox's temporary directory, the hook's directory (in the OS temporary directory: {tmp} when audited)
        match std::fs::create_dir(&s) {
            Ok(()) => return Ok(s),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => bail!("{s}: {e}"),
        }
    }
    bail!("could not create a temporary directory {prefix}XXXXXX")
}

/// Whether run may clear `out`: not the audited directory nor one around it nor the OS's, and pawtrail's output (marked,
/// or holding only what pawtrail writes) or empty
pub fn check_out_dir(out: &str, config: &Config) -> Result<()> {
    let real = util::realpath(out).unwrap_or_else(|| util::normalize(out));
    let root = util::realpath(&config.root).unwrap_or_else(|| config.root.clone());
    let within = |a: &str, b: &str| a == b || a.starts_with(&format!("{}/", b.trim_end_matches('/')));
    if within(&root, &real) || within(&util::home_dir(), &real) || within(&util::tmp_dir(), &real) || real == "/" {
        bail!(
            "--out {out}: run clears the output directory; it must not be {real} (or a directory around the audited one, the home or the temporary directory)"
        );
    }
    let Ok(rd) = std::fs::read_dir(out) else { bail!("--out {out}: not a directory") };
    let names: Vec<String> = rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    if !names.is_empty() && !names.iter().any(|n| n == OUT_MARK) && !names.iter().all(|n| OUT_FILES.contains(&n.as_str())) {
        bail!("--out {out}: not pawtrail's output directory (no {OUT_MARK}); run clears it, so give an empty or new directory");
    }
    Ok(())
}

/// Clears the output of an earlier run and creates the directories of a new one
pub fn prepare_run(p: RunPaths, config: &Config) -> Result<RunPaths> {
    if util::exists(&p.out) {
        check_out_dir(&p.out, config)?;
    }
    let f = util::join(&[&p.out, "tmpdir"]);
    if let Ok(old) = std::fs::read_to_string(&f) {
        remove_tree(util::js_trim(&old));
    }
    if util::exists(&p.out) {
        // pawtrail: fs.write ** -- the output directory given with --out (the records of the earlier run)
        std::fs::remove_dir_all(&p.out).map_err(|e| anyhow!("{}: {e}", p.out))?;
    }
    // pawtrail: fs.write ** -- the output directory given with --out
    std::fs::create_dir_all(&p.hook)?;
    // pawtrail: fs.write ** -- the output directory given with --out
    std::fs::create_dir_all(&p.coverage)?;
    // pawtrail: fs.write ** -- the output directory given with --out
    std::fs::write(util::join(&[&p.out, OUT_MARK]), "pawtrail clears this directory on every run\n")?;
    let tmp = mkdtemp(&util::join(&[&util::tmp_dir(), "pawtrail-tmp-"]))?;
    let tmp = util::realpath(&tmp).unwrap_or(tmp);
    // pawtrail: fs.write ** -- the output directory given with --out
    std::fs::write(&f, &tmp)?;
    Ok(RunPaths { tmp, ..p })
}

/// Writes the hook to a directory of its own outside --out and TMPDIR, so the sandbox can read it but not change it
fn hook_dir() -> Result<String> {
    let dir = mkdtemp(&util::join(&[&util::tmp_dir(), "pawtrail-hook-"]))?;
    // pawtrail: fs.write {tmp}/pawtrail-hook-*/hook.mjs -- the hook, for the sandbox to load
    std::fs::write(util::join(&[&dir, "hook.mjs"]), HOOK_SOURCE)?;
    Ok(util::realpath(&dir).unwrap_or(dir))
}

fn have(cmd: &str) -> bool {
    // pawtrail: exec sh -- checks that bwrap and strace are installed
    Command::new("sh").args(["-c", &format!("command -v {cmd}")]).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// The arguments of strace, which runs bwrap, which runs the command. With `stacks`, strace records the stack of every
/// syscall (-k) for the processes without the JS hook (Rust tools); and rt_sigprocmask, whose stack in the parent says
/// where a process started with posix_spawn was started
pub fn sandbox_args(config: &Config, p: &RunPaths, vars: &Vars, hook: &str, stacks: bool) -> Result<Vec<String>> {
    let mut args: Vec<String> = ["-f", "-qq", "-y", "-s", "4096", "-e", "signal=none", "--pidns-translation"].map(String::from).to_vec();
    if stacks {
        args.push("-k".into());
    }
    let extra: &[&str] = if stacks { &["rt_sigprocmask"] } else { &[] };
    args.extend(["-e".into(), format!("trace={}", [&STRACE_SYSCALLS[..], extra].concat().join(","))]);
    args.extend(["-o".into(), p.strace.clone(), "--".into(), "bwrap".into()]);
    let node_options = format!("{} --import=\"{hook}\"", std::env::var("NODE_OPTIONS").unwrap_or_default()).trim().to_string();
    args.extend(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"].map(String::from));
    // Of the output directory only what the audited processes write themselves: the hook's logs and the coverage
    args.extend(["--bind", &p.hook, &p.hook, "--bind", &p.coverage, &p.coverage, "--bind", &p.tmp, &p.tmp].map(String::from));
    for w in &config.writable {
        let d = expand(w, vars).map_err(anyhow::Error::msg)?;
        args.extend(["--bind".into(), d.clone(), d]);
    }
    args.extend(["--unshare-net", "--unshare-pid", "--die-with-parent", "--chdir", &config.root].map(String::from));
    // A node:test runner around the audit would turn the audited `node --test` into a silent child
    args.extend(["--unsetenv", "NODE_TEST_CONTEXT"].map(String::from));
    args.extend(["--setenv", "NODE_V8_COVERAGE", &p.coverage].map(String::from));
    args.extend(["--setenv", "TMPDIR", &p.tmp, "--setenv", "PAWTRAIL_LOG_DIR", &p.hook, "--setenv", "NODE_OPTIONS", &node_options].map(String::from));
    for (k, v) in &config.env {
        args.extend(["--setenv".into(), k.clone(), expand(v, vars).map_err(anyhow::Error::msg)?]);
    }
    args.push("--".into());
    args.extend(config.command.iter().cloned());
    Ok(args)
}

/// Runs the tests in the sandbox; returns the exit code of the command
pub fn run_sandboxed(config: &Config, p: &RunPaths, vars: &Vars, stacks: bool) -> Result<i64> {
    for cmd in ["bwrap", "strace"] {
        if !have(cmd) {
            bail!("{cmd} is not installed (on Debian/Ubuntu: sudo apt-get install bubblewrap strace)");
        }
    }
    // The writable directories must exist to be bound (e.g. an output directory the tests create, ignored by git); the
    // records must not be in one, where the tests could change them
    let out = util::realpath(&p.out).unwrap_or_else(|| p.out.clone());
    for w in &config.writable {
        let d = expand(w, vars).map_err(anyhow::Error::msg)?;
        if !util::exists(&d) {
            // pawtrail: fs.write ** -- the writable directories of pawtrail.json that do not exist yet
            std::fs::create_dir_all(&d).map_err(|e| anyhow!("writable {d}: {e}"))?;
        }
        let d = util::realpath(&d).unwrap_or(d);
        if out == d || out.starts_with(&format!("{}/", d.trim_end_matches('/'))) {
            bail!("the output directory {} is inside the writable directory {w}, where the tests could change the records", p.out);
        }
    }
    let dir = hook_dir()?;
    // pawtrail: exec strace -- strace, which runs the sandbox (bwrap) that runs the audited tests
    let status = Command::new("strace").args(sandbox_args(config, p, vars, &util::join(&[&dir, "hook.mjs"]), stacks)?).status();
    // pawtrail: fs.write {tmp}/pawtrail-hook-* -- the hook's directory, after the run
    let _ = std::fs::remove_dir_all(&dir);
    Ok(status?.code().map_or(1, |c| c as i64))
}
