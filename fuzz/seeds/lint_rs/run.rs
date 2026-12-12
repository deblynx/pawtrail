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

/// The paths a run had, for judging its records: its output directory and temporary directory as run.json keeps them (the
/// records name their files by these), else those of `p`. The records are read from `p`, wherever they are now
pub fn judged_paths(p: &RunPaths, out: Option<&str>, tmp: Option<&str>) -> RunPaths {
    let out = out.unwrap_or(&p.out);
    RunPaths {
        out: out.into(),
        tmp: tmp.unwrap_or(&p.tmp).into(),
        hook: util::join(&[out, "hook"]),
        strace: util::join(&[out, "strace.log"]),
        coverage: util::join(&[out, "coverage"]),
    }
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
    // Removes the temporary directory of the earlier run (see above)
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
        // The sandbox's temporary directory, the hook's directory (in the OS temporary directory: {tmp} when audited)
        match std::fs::create_dir(&s) {
            Ok(()) => return Ok(s),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => bail!("{s}: {e}"),
        }
    }
    bail!("could not create a temporary directory {prefix}XXXXXX")
}

/// Whether run may clear `out`: not the audited directory nor one around it nor the OS's, and pawtrail's output (marked)
/// or empty. Names alone prove nothing: another tool's `coverage/` looks like pawtrail's, and run would remove it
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
    if !names.is_empty() && !names.iter().any(|n| n == OUT_MARK) {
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
        // The records of the earlier run
        std::fs::remove_dir_all(&p.out).map_err(|e| anyhow!("{}: {e}", p.out))?;
    }
    std::fs::create_dir_all(&p.hook)?;
    std::fs::create_dir_all(&p.coverage)?;
    std::fs::write(util::join(&[&p.out, OUT_MARK]), "pawtrail clears this directory on every run\n")?;
    let tmp = mkdtemp(&util::join(&[&util::tmp_dir(), "pawtrail-tmp-"]))?;
    let tmp = util::realpath(&tmp).unwrap_or(tmp);
    std::fs::write(&f, &tmp)?;
    Ok(RunPaths { tmp, ..p })
}

/// Writes the hook to a directory of its own outside --out and TMPDIR, so the sandbox can read it but not change it
fn hook_dir() -> Result<String> {
    let dir = mkdtemp(&util::join(&[&util::tmp_dir(), "pawtrail-hook-"]))?;
    // The hook, for the sandbox to load
    std::fs::write(util::join(&[&dir, "hook.mjs"]), HOOK_SOURCE)?;
    Ok(util::realpath(&dir).unwrap_or(dir))
}

fn have(cmd: &str) -> bool {
    // Checks that bwrap and strace are installed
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
    // "?": a syscall the architecture does not have (open, chown, ... on arm64) is skipped, not an error
    let names: Vec<String> = [&STRACE_SYSCALLS[..], extra].concat().iter().map(|n| format!("?{n}")).collect();
    args.extend(["-e".into(), format!("trace={}", names.join(","))]);
    // io_uring does file and network operations without a syscall of their own, so strace could not see them: every
    // io_uring_setup fails (as on a kernel without io_uring), and programs fall back to plain syscalls (libuv does)
    args.extend(["-e", "inject=io_uring_setup:error=ENOSYS"].map(String::from));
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

// --- The recording self-check ---
//
// Before the tests, a probe runs in the same sandbox under the same strace: `pawtrail __probe` writes, changes a mode
// (by path and through a descriptor), renames, removes, tries to write where the sandbox denies it, connects, sends a
// datagram and starts a process (Node with the JS hook, for a tool with JavaScript sources, which writes a file too).
// Each must show up in its records; what does not is a finding (records-missing). So a strace whose output pawtrail no
// longer reads, a sandbox that does not deny, or a hook that does not load is a failure on any machine, not a quiet pass.

/// Where the probe's records go, in the output directory
pub const PROBE_DIR: &str = "probe";
/// The files the probe writes in the sandbox's temporary directory, and where the sandbox denies it
pub const PROBE_FILE: &str = "pawtrail-probe-file";
pub const PROBE_MOVED: &str = "pawtrail-probe-moved";
pub const PROBE_JS: &str = "pawtrail-probe-js";
pub const PROBE_DENIED: &str = "/pawtrail-probe-denied";
/// A port nothing listens on, on the loopback (the connection is refused, the datagram dropped: both are syscalls)
pub const PROBE_TARGET: &str = "127.0.0.1:9";

pub fn probe_paths(p: &RunPaths) -> RunPaths {
    let out = util::join(&[&p.out, PROBE_DIR]);
    RunPaths {
        tmp: p.tmp.clone(),
        hook: util::join(&[&out, "hook"]),
        strace: util::join(&[&out, "strace.log"]),
        coverage: util::join(&[&out, "coverage"]),
        out,
    }
}

/// Runs the probe in the sandbox, as the tests will run (`with_node`: for a tool with JavaScript sources)
pub fn run_probe(config: &Config, p: &RunPaths, vars: &Vars, with_node: bool) -> Result<()> {
    let pp = probe_paths(p);
    // The probe's records, in the output directory given with --out
    std::fs::create_dir_all(&pp.hook)?;
    std::fs::create_dir_all(&pp.coverage)?;
    let exe = std::env::current_exe()?.to_string_lossy().into_owned();
    let mut command = vec![exe, "__probe".to_string()];
    if with_node {
        command.push("node".into());
    }
    // The project's environment and writable directories too: the probe checks the recording as the tests will have it
    // (an environment that breaks the JS hook, a NODE_OPTIONS without its --import, breaks the probe's too)
    let probe = Config { command, ..config.clone() };
    run_sandboxed(&probe, &pp, vars, false)?;
    Ok(())
}

/// What the probe's records lack: the steps that did not show up (empty when the recording works)
pub fn check_probe(p: &RunPaths, root: &str, with_node: bool) -> Vec<String> {
    probe_steps(p, root, with_node).into_iter().filter(|(_, seen)| !seen).map(|(what, _)| what).collect()
}

/// Every step of the recording self-check, and whether the probe's records show it
pub fn probe_steps(p: &RunPaths, root: &str, with_node: bool) -> Vec<(String, bool)> {
    let pp = probe_paths(p);
    let Some(st) = crate::verify::read_strace(&pp.strace, root) else { return vec![(format!("{}: missing", pp.strace), false)] };
    let seen = |kind: &str, syscalls: &[&str], target: &dyn Fn(&str) -> bool, denied: bool| {
        st.events.iter().any(|e| e.kind == kind && syscalls.iter().any(|s| e.syscall == *s) && target(&e.target) && (!e.ok) == denied)
    };
    let ends = |name: &'static str| move |t: &str| t.ends_with(&format!("/{name}"));
    let net = |t: &str| t == PROBE_TARGET;
    let mut steps = vec![];
    let mut want = |what: &str, ok: bool| steps.push((what.to_string(), ok));
    want("a write", seen("fs.write", &["open", "openat", "openat2", "creat"], &ends(PROBE_FILE), false));
    want("a mode", seen("fs.write", &["chmod", "fchmodat", "fchmodat2"], &ends(PROBE_FILE), false));
    want("a mode through a descriptor", seen("fs.write", &["fchmod"], &ends(PROBE_FILE), false));
    want("a rename", seen("fs.write", &["rename", "renameat", "renameat2"], &ends(PROBE_MOVED), false));
    want("a removal", seen("fs.write", &["unlink", "unlinkat"], &ends(PROBE_MOVED), false));
    want("a write the sandbox denied", seen("fs.write", &["open", "openat", "openat2", "creat"], &|t: &str| t == PROBE_DENIED, true));
    want("a connection", st.events.iter().any(|e| e.kind == "net" && e.syscall == "connect" && net(&e.target)));
    want("a datagram", st.events.iter().any(|e| e.kind == "net" && ["sendto", "sendmsg", "sendmmsg"].contains(&e.syscall.as_str()) && net(&e.target)));
    // The program the probe starts (not the probe itself, which strace always sees started)
    let started = if with_node { "node" } else { "true" };
    want("a started process", st.events.iter().any(|e| e.kind == "exec" && util::basename(&e.target) == started));
    if with_node {
        want("Node's write", seen("fs.write", &["open", "openat", "openat2", "creat"], &ends(PROBE_JS), false));
        let hooked = crate::verify::read_hook_logs(&pp.hook)
            .unwrap_or_default()
            .iter()
            .any(|r| r.kind == "fs.write" && r.target.as_deref().is_some_and(|t| t.ends_with(&format!("/{PROBE_JS}"))));
        want("the JS hook's record of Node's write", hooked);
    }
    steps
}

/// The machine a run ran on: the system, and the versions of the programs that record it (for the manifest)
pub fn environment(with_node: bool) -> std::collections::BTreeMap<String, String> {
    let mut env = std::collections::BTreeMap::new();
    let os = std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|t| t.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|v| v.trim_matches('"').to_string())));
    env.extend(os.map(|v| ("os".to_string(), v)));
    env.extend(std::fs::read_to_string("/proc/sys/kernel/osrelease").ok().map(|v| ("kernel".to_string(), v.trim().to_string())));
    let mut tools = vec![("strace", "-V"), ("bwrap", "--version")];
    if with_node {
        tools.push(("node", "--version"));
    }
    for (tool, arg) in tools {
        // The versions of the programs that record the run
        let out = Command::new(tool).arg(arg).stderr(Stdio::null()).output();
        let first = out.ok().filter(|o| o.status.success()).and_then(|o| String::from_utf8_lossy(&o.stdout).lines().next().map(String::from));
        // (the version alone: `strace -- version 6.8` is 6.8, `bubblewrap 0.9.0` 0.9.0, `v22.23.5` itself)
        if let Some(v) = first.as_deref().and_then(version_of) {
            env.insert(tool.to_string(), v);
        }
    }
    env
}

/// The version in a program's line of `--version`: the first word that is a version number (`6.8`, `v22.23.5`)
pub fn version_of(line: &str) -> Option<String> {
    line.split_whitespace()
        .find(|w| {
            w.trim_start_matches('v').split('.').count() >= 2
                && w.trim_start_matches('v').split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        })
        .map(String::from)
}

/// The recording hook, as embedded (its hash goes into the manifest)
pub fn hook_source() -> &'static str {
    HOOK_SOURCE
}

/// The probe itself (`pawtrail __probe [node]`, run in the sandbox by run_probe): every step is expected to work or to be
/// denied; its errors do not matter, its syscalls do
pub fn probe(with_node: bool) -> i32 {
    use std::os::unix::fs::PermissionsExt;
    let tmp = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".into());
    let (file, moved) = (util::join(&[&tmp, PROBE_FILE]), util::join(&[&tmp, PROBE_MOVED]));
    // A write
    let _ = std::fs::write(&file, "x");
    // A mode
    let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600));
    if let Ok(f) = std::fs::File::open(&file) {
        let _ = f.set_permissions(std::fs::Permissions::from_mode(0o644));
    }
    // A rename
    let _ = std::fs::rename(&file, &moved);
    // A removal
    let _ = std::fs::remove_file(&moved);
    // A write the sandbox denies
    let _ = std::fs::write(PROBE_DENIED, "x");
    // A connection (refused, nothing listens)
    let _ = std::net::TcpStream::connect(PROBE_TARGET);
    // A datagram
    if let Ok(s) = std::net::UdpSocket::bind("127.0.0.1:0") {
        let _ = s.send_to(b"x", PROBE_TARGET);
    }
    let status = if with_node {
        let script = format!("require('fs').writeFileSync(process.env.TMPDIR + '/{PROBE_JS}', 'x')");
        // Node with the JS hook, which writes a file
        Command::new("node").args(["-e", &script]).status()
    } else {
        // A started process
        Command::new("true").status()
    };
    i32::from(status.is_err())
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
            // The writable directories of pawtrail.json that do not exist yet
            std::fs::create_dir_all(&d).map_err(|e| anyhow!("writable {d}: {e}"))?;
        }
        let d = util::realpath(&d).unwrap_or(d);
        if out == d || out.starts_with(&format!("{}/", d.trim_end_matches('/'))) {
            bail!("the output directory {} is inside the writable directory {w}, where the tests could change the records", p.out);
        }
    }
    let dir = hook_dir()?;
    // Strace, which runs the sandbox (bwrap) that runs the audited tests
    let status = Command::new("strace").args(sandbox_args(config, p, vars, &util::join(&[&dir, "hook.mjs"]), stacks)?).status();
    // The hook's directory, after the run
    let _ = std::fs::remove_dir_all(&dir);
    Ok(status?.code().map_or(1, |c| c as i64))
}
