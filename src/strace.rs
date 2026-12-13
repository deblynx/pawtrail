//! Parsing `strace -f -y` output into external operations, attributed to processes (thread ids are mapped to their thread
//! group through clone(CLONE_THREAD)).

use regex::Regex;
use std::collections::HashMap;
use std::sync::OnceLock;

/// The syscalls strace records: every one that creates, changes or removes a file or its metadata, connects or sends, or
/// starts a process. (A syscall with no name on the machine's architecture is skipped: strace's "?" prefix, see run.rs)
pub const STRACE_SYSCALLS: [&str; 49] = [
    "open",
    "openat",
    "openat2",
    "creat",
    "mkdir",
    "mkdirat",
    "unlink",
    "unlinkat",
    "rmdir",
    "rename",
    "renameat",
    "renameat2",
    "link",
    "linkat",
    "symlink",
    "symlinkat",
    "truncate",
    "chmod",
    "fchmodat",
    "chdir",
    "fchdir",
    "connect",
    "sendto",
    "sendmsg",
    "sendmmsg",
    "execve",
    "execveat",
    "clone",
    "clone3",
    "fork",
    "vfork",
    "fchmodat2",
    "chown",
    "lchown",
    "fchownat",
    "fchmod",
    "fchown",
    "utime",
    "utimes",
    "utimensat",
    "futimesat",
    "mknod",
    "mknodat",
    "setxattr",
    "lsetxattr",
    "fsetxattr",
    "removexattr",
    "lremovexattr",
    "fremovexattr",
];

#[derive(Clone, Debug)]
pub struct SysEvent {
    pub pid: i64,
    /// fs.write, net or exec
    pub kind: &'static str,
    pub syscall: String,
    /// Absolute path, `ip:port`, `[ipv6]:port` or `unix:/path`
    pub target: String,
    pub ok: bool,
    pub errno: Option<String>,
    /// The stack at the syscall (strace -k): binaries and file offsets, innermost first
    pub stack: Vec<StackEntry>,
    /// The arguments as strace printed them (cut at 300 characters)
    pub args: String,
    /// The unwinder gave up before the end of the stack (strace prints `unexpected_backtracing_error`): the callers that
    /// would say where the operation came from may be missing
    pub stack_cut: bool,
    /// The program the process ran at the syscall (for an execve: the one it ran before; a process can run several)
    pub program: Option<String>,
}

/// One frame of a stack from strace -k: the binary and the offset in that file
#[derive(Clone, Debug, PartialEq)]
pub struct StackEntry {
    pub binary: String,
    pub offset: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Proc {
    pub parent: Option<i64>,
    pub exe: Option<String>,
    pub argv: Option<Vec<String>>,
    pub cwd: Option<String>,
    /// Where the process was started (strace -k): the stack of the clone in the parent, and the last stack of that thread
    /// before it (posix_spawn's clone has no usable stack; its rt_sigprocmask just before has)
    pub spawn_stacks: Vec<Vec<StackEntry>>,
    /// The sandbox itself (bwrap, traced from outside), until it starts the audited command: its operations are not the
    /// tool's
    pub sandbox: bool,
}

#[derive(Default)]
pub struct StraceResult {
    pub events: Vec<SysEvent>,
    pub procs: HashMap<i64, Proc>,
    /// The process ids inside the sandbox's PID namespace (what the JS hook records) -> strace's (strace
    /// --pidns-translation prints both for the processes a clone creates). Ids are not reused within one run in practice:
    /// a new namespace counts up from 1
    pub ns_pids: HashMap<i64, i64>,
    /// Whether the audited command started (its execve succeeded)
    pub started: bool,
}

/// Decodes a C string literal as printed by strace (octal and hex escapes are raw bytes)
pub fn cstring(s: &str) -> String {
    let mut bytes: Vec<u8> = vec![];
    // (an iterator, not an index: a loop that cannot fail to advance)
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            let mut buf = [0u8; 4];
            bytes.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            continue;
        }
        let Some(n) = chars.next() else { break };
        if n == 'x' {
            let h: String = chars.by_ref().take(2).collect();
            bytes.push(u8::from_str_radix(&h, 16).unwrap_or(0));
        } else if ('0'..='7').contains(&n) {
            // up to three octal digits
            let mut o = String::from(n);
            while o.len() < 3 && chars.peek().is_some_and(|c| ('0'..='7').contains(c)) {
                o.extend(chars.next());
            }
            bytes.push(u32::from_str_radix(&o, 8).unwrap_or(0) as u8);
        } else {
            bytes.push(match n {
                'n' => 10,
                't' => 9,
                'r' => 13,
                'v' => 11,
                'f' => 12,
                '"' => 34,
                '\\' => 92,
                c => c as u32 as u8,
            });
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Splits the argument list at top-level commas (outside strings, braces and brackets)
fn split_args(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut depth = 0i32;
    let mut in_str = false;
    // A descriptor's path as -y prints it (`3</a/b>`, `AT_FDCWD</w>`): any character but an unescaped `>` (strace escapes
    // `<`, `>` and `"` there), so brackets, commas and quotes in a file name are not the arguments' structure
    let mut in_fd = false;
    let mut cur = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if in_fd {
            cur.push(c);
            if c == '\\' {
                if let Some(n) = it.next() {
                    cur.push(n);
                }
            } else if c == '>' {
                in_fd = false;
            }
            continue;
        }
        if in_str {
            cur.push(c);
            if c == '\\' {
                if let Some(n) = it.next() {
                    cur.push(n);
                }
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        // (outside a string only: a "<" in a quoted file name is just a character)
        if c == '<' && (cur.ends_with(|p: char| p.is_ascii_digit()) || cur.ends_with("AT_FDCWD")) {
            in_fd = true;
            cur.push(c);
            continue;
        }
        match c {
            '"' => in_str = true,
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => depth -= 1,
            _ => {}
        }
        if c == ',' && depth == 0 {
            out.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

macro_rules! re {
    ($s:expr) => {{
        static RE: OnceLock<Regex> = OnceLock::new();
        RE.get_or_init(|| Regex::new($s).unwrap())
    }};
}

/// The inside of a C string literal (`"..."`, or `"..."...` when strace cut it), as /^"((?:[^"\\]|\\.)*)"(\.\.\.)?$/
fn quoted(arg: &str) -> Option<&str> {
    let valid = |inner: &str| {
        let mut it = inner.chars();
        while let Some(c) = it.next() {
            match c {
                '\\' => {
                    it.next()?;
                }
                '"' => return None,
                _ => {}
            }
        }
        Some(())
    };
    let body = arg.strip_prefix('"')?;
    [body.strip_suffix("\"..."), body.strip_suffix('"')].into_iter().flatten().find(|inner| valid(inner).is_some())
}

fn str_arg(arg: Option<&String>) -> Option<String> {
    quoted(arg?).map(cstring)
}

/// `name(args) = ret after`, as /^(\w+)\((.*)\)\s+=\s+(-?\d+|\?)(.*)$/s: the last `)` that is followed by ` = <number>`
fn split_call(rest: &str) -> Option<(&str, &str, &str, &str)> {
    let open = rest.find(|c: char| !(c.is_alphanumeric() || c == '_'))?;
    if open == 0 || rest.as_bytes()[open] != b'(' {
        return None;
    }
    let b = rest.as_bytes();
    // (every `)` is after the `(`: the name before it is only letters, digits and `_`)
    for (close, _) in rest.rmatch_indices(')') {
        let mut i = close + 1;
        let ws = |i: &mut usize| {
            let s = *i;
            while *i < b.len() && (b[*i] as char).is_ascii_whitespace() {
                *i += 1;
            }
            *i > s
        };
        if !ws(&mut i) || b.get(i) != Some(&b'=') {
            continue;
        }
        i += 1;
        if !ws(&mut i) {
            continue;
        }
        let r = i;
        if b.get(i) == Some(&b'?') {
            i += 1;
        } else {
            if b.get(i) == Some(&b'-') {
                i += 1;
            }
            let d = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            if i == d {
                continue;
            }
        }
        return Some((&rest[..open], &rest[open + 1..close], &rest[r..i], &rest[i..]));
    }
    None
}

/// The directory an `*at` dirfd argument refers to (`AT_FDCWD</cwd>`, `5</dir>`), as decoded by -y
fn dirfd(arg: Option<&String>) -> Option<String> {
    let m = re!(r"<(.*)>$").captures(arg?)?;
    Some(cstring(&m[1]))
}

/// Drops empty and `.` segments only: `..` stays, because the kernel resolves it after following links (verify does it)
fn normalize(p: &str) -> String {
    let parts: Vec<&str> = p.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
    format!("/{}", parts.join("/"))
}

fn join(dir: Option<&str>, p: &str) -> String {
    if p.starts_with('/') {
        normalize(p)
    } else {
        normalize(&format!("{}/{p}", dir.unwrap_or(".")))
    }
}

fn sockaddr(arg: Option<&String>) -> Option<String> {
    let arg = arg?;
    if let Some(m) = re!(r#"sa_family=AF_UNIX, sun_path=@?"((?:[^"\\]|\\.)*)""#).captures(arg) {
        return Some(format!("unix:{}", cstring(&m[1])));
    }
    if let Some(m) = re!(r#"sa_family=AF_INET, sin_port=htons\((\d+)\), sin_addr=inet_addr\("([^"]+)"\)"#).captures(arg) {
        return Some(format!("{}:{}", &m[2], &m[1]));
    }
    if let Some(m) = re!(r#"sa_family=AF_INET6, sin6_port=htons\((\d+)\).*inet_pton\(AF_INET6, "([^"]+)""#).captures(arg) {
        return Some(format!("[{}]:{}", &m[2], &m[1]));
    }
    None
}

/// The address of a message header as strace prints it (`{msg_name={sa_family=AF_INET, ...}, msg_namelen=16, ...}`):
/// none when the socket is connected (`msg_name=NULL`). Only the name at the start is read, never the data after it
fn msg_name(hdr: &str) -> Option<String> {
    let name = hdr.strip_prefix("{msg_name=")?;
    let end = name.find("}, msg_namelen=")?;
    sockaddr(Some(&name[..=end].to_string()))
}

/// ` > /path/to/binary(symbol+0x12) [0x3456]` (the part after ` > `)
fn parse_frame(s: &str) -> Option<StackEntry> {
    let (head, off) = s.rsplit_once(" [0x")?;
    let offset = u64::from_str_radix(off.strip_suffix(']')?, 16).ok()?;
    let slash = head.rfind('/')?;
    let end = head[slash..].find('(').map_or(head.len(), |i| slash + i);
    Some(StackEntry { binary: head[..end].to_string(), offset })
}

/// Who started each process and thread, from the results of the clones (a resumed one too): child -> (the thread whose
/// clone started it, whether it is a thread). A child's lines can come before its parent's clone resumes (the child's
/// execve before `<... clone resumed>`, often on a busy machine), and it is the parent's child from its first line
fn creators(lines: &[&str]) -> HashMap<i64, (i64, bool)> {
    let mut pending: HashMap<i64, String> = HashMap::new();
    let mut by = HashMap::new();
    for raw in lines {
        let Some(m) = re!(r"^(\d+)\s+(.*)$").captures(raw) else { continue };
        let tid: i64 = m[1].parse().unwrap_or(0);
        let mut rest = m[2].to_string();
        if rest.starts_with("<... ") {
            let r = re!(r"^<\.\.\. \w+ resumed>\s?(.*)$").captures(&rest).map(|r| r[1].to_string());
            let (Some(r), Some(head)) = (r, pending.remove(&tid)) else { continue };
            rest = head + &r;
        } else if let Some(h) = rest.strip_suffix("<unfinished ...>") {
            pending.insert(tid, h.trim_end().to_string());
            continue;
        }
        let Some((name, arg_text, ret_text, after)) = split_call(&rest) else { continue };
        // (a clone that failed names no process: -1 or 0 is no process's id in the lines. In another PID namespace, the
        // lines use strace's id: `= 2 /* 305 in strace's PID NS */`)
        if let (true, Ok(ret)) = (matches!(name, "clone" | "clone3" | "fork" | "vfork"), ret_text.parse::<i64>()) {
            let child = re!(r"^\s*/\* (\d+) in strace's PID NS \*/").captures(after).and_then(|c| c[1].parse().ok()).unwrap_or(ret);
            by.insert(child, (tid, arg_text.contains("CLONE_THREAD")));
        }
    }
    by
}

pub fn parse_strace(text: &str, initial_cwd: &str) -> StraceResult {
    let mut events = vec![];
    let mut procs: HashMap<i64, Proc> = HashMap::new();
    let mut tgid: HashMap<i64, i64> = HashMap::new();
    let mut pending: HashMap<i64, String> = HashMap::new();
    let mut root: Option<i64> = None;
    let mut ns_pids: HashMap<i64, i64> = HashMap::new();
    let mut started = false;
    let new_proc = || Proc { cwd: Some(initial_cwd.to_string()), ..Default::default() };

    // The stack lines that follow a syscall line belong to it: the event it made, the process it started, its thread
    let mut stack: Vec<StackEntry> = vec![];
    let mut stack_cut = false;
    let mut line_tid: Option<i64> = None;
    let mut line_event = 0;
    let mut line_child: Option<i64> = None;
    // A clone that failed (clone3 without kernel support, before glibc falls back to clone) started nothing: its stack
    // (glibc's frame only) must not replace the thread's last one, which tells where the process that follows is started
    let mut line_spawn_failed = false;
    let mut thread_stack: HashMap<i64, Vec<StackEntry>> = HashMap::new();
    // The events of each process made before its program was known (a child's lines before its parent's clone resumes)
    let mut unknown_program: HashMap<i64, Vec<usize>> = HashMap::new();
    let lines: Vec<&str> = text.split('\n').collect();
    let creators = creators(&lines);
    for (n, raw) in lines.iter().enumerate() {
        if let Some(f) = raw.strip_prefix(" > ") {
            stack.extend(parse_frame(f));
            stack_cut |= f.starts_with("unexpected_backtracing_error");
            if n + 1 < lines.len() {
                continue;
            }
        }
        if let (Some(tid), false) = (line_tid, stack.is_empty()) {
            if events.len() > line_event {
                let e: &mut SysEvent = &mut events[line_event];
                e.stack = stack.clone();
                e.stack_cut = stack_cut;
            }
            if let Some(c) = line_child {
                procs.get_mut(&c).unwrap().spawn_stacks.insert(0, stack.clone());
            }
            if !line_spawn_failed {
                thread_stack.insert(tid, std::mem::take(&mut stack));
            }
        }
        stack.clear();
        stack_cut = false;
        line_tid = None;
        let Some(m) = re!(r"^(\d+)\s+(.*)$").captures(raw) else { continue };
        let tid: i64 = m[1].parse().unwrap_or(0);
        line_tid = Some(tid);
        line_event = events.len();
        line_child = None;
        line_spawn_failed = false;
        let mut rest = m[2].to_string();
        if root.is_none() {
            root = Some(tid);
            procs.entry(tid).or_insert_with(new_proc);
        }
        if rest.starts_with("<... ") {
            let r = re!(r"^<\.\.\. \w+ resumed>\s?(.*)$").captures(&rest).map(|r| r[1].to_string());
            let head = pending.remove(&tid);
            let (Some(r), Some(head)) = (r, head) else { continue };
            rest = head + &r;
        } else if let Some(h) = rest.strip_suffix("<unfinished ...>") {
            pending.insert(tid, h.trim_end().to_string());
            continue;
        }
        let Some((name, arg_text, ret_text, after)) = split_call(&rest) else { continue };
        let (name, arg_text, after) = (name.to_string(), arg_text.to_string(), after.to_string());
        let ret: i64 = if ret_text == "?" { 0 } else { ret_text.parse().unwrap_or(0) };
        let err = if ret >= 0 { None } else { re!(r"^\s*(\w+)").captures(&after).map(|c| c[1].to_string()) };
        // A non-blocking connect returns EINPROGRESS: the connection is being made
        let ok = ret >= 0 || err.as_deref() == Some("EINPROGRESS");
        let errno = if ok { None } else { err };
        line_spawn_failed = !ok && matches!(name.as_str(), "clone" | "clone3" | "fork" | "vfork");
        // A thread or a process whose lines come before the clone that started it resumes: its parent's from the start,
        // as the clone will say (a process with its parent's program, cwd and sandbox until it starts its own; its parent
        // is set when the clone resumes, as in the usual order)
        if let (false, false, Some(&(by, thread))) = (tgid.contains_key(&tid), procs.contains_key(&tid), creators.get(&tid)) {
            let from = *tgid.get(&by).unwrap_or(&by);
            if thread {
                tgid.insert(tid, from);
            } else if let Some(q) = procs.get(&from).cloned() {
                procs.insert(tid, Proc { exe: q.exe, argv: q.argv, cwd: q.cwd, sandbox: q.sandbox, ..Default::default() });
            }
        }
        let pid = *tgid.get(&tid).unwrap_or(&tid);
        procs.entry(pid).or_insert_with(new_proc);
        // Most lines open files for reading: nothing to do (the same as the check of the flags below, only sooner)
        if matches!(name.as_str(), "open" | "openat" | "openat2") && !re!("O_WRONLY|O_RDWR|O_CREAT|O_TRUNC|O_APPEND").is_match(&arg_text) {
            continue;
        }
        let args = split_args(&arg_text);
        let p = procs[&pid].clone();
        let mut add = |kind: &'static str, target: String| {
            if p.sandbox {
                return;
            }
            // Masked before it is cut: a cut string could no longer be read whole
            let masked = crate::util::redact_strace(&arg_text);
            let args: String = if masked.chars().count() > 300 { masked.chars().take(300).collect::<String>() + "…" } else { masked };
            let program = p.exe.clone().or_else(|| p.argv.as_ref().and_then(|a| a.first().cloned()));
            if program.is_none() {
                unknown_program.entry(pid).or_default().push(events.len());
            }
            events.push(SysEvent { pid, kind, syscall: name.clone(), target, ok, errno: errno.clone(), stack: vec![], args, stack_cut: false, program });
        };
        let arg = |i: usize| args.get(i);
        match name.as_str() {
            "clone" | "clone3" | "fork" | "vfork" => {
                if ok && ret != 0 {
                    // In another PID namespace: `= 2 /* 305 in strace's PID NS */`; the lines use strace's ids
                    let child = match re!(r"^\s*/\* (\d+) in strace's PID NS \*/").captures(&after) {
                        Some(c) => {
                            let host: i64 = c[1].parse().unwrap_or(ret);
                            ns_pids.insert(ret, host);
                            host
                        }
                        None => ret,
                    };
                    if arg_text.contains("CLONE_THREAD") {
                        tgid.insert(child, pid);
                    } else {
                        // (the child's lines can come before the clone resumes in the parent: it is already its
                        // parent's, and a program it started is kept, not replaced by the parent's, with what that
                        // program's start decided: whether it is still the sandbox)
                        let c = procs.entry(child).or_insert_with(new_proc);
                        c.parent = Some(pid);
                        if c.exe.is_none() {
                            c.cwd = p.cwd.clone();
                            c.exe = p.exe.clone();
                            c.argv = p.argv.clone();
                            c.sandbox = p.sandbox;
                        }
                        c.spawn_stacks.extend(thread_stack.get(&tid).cloned());
                        line_child = Some(child);
                        // Its syscalls that came before (its exec, at least) ran the parent's program: the program they
                        // name, and the `via` of the operations at the command, is the parent's, not unknown
                        for i in unknown_program.remove(&child).unwrap_or_default() {
                            events[i].program = p.exe.clone().or_else(|| p.argv.as_ref().and_then(|a| a.first().cloned()));
                        }
                    }
                }
            }
            "execve" | "execveat" => {
                let is_execve = name == "execve";
                let Some(file) = str_arg(arg(if is_execve { 0 } else { 1 })) else { continue };
                let dir = if is_execve { p.cwd.clone() } else { dirfd(arg(0)) };
                let target = join(dir.as_deref(), &file);
                // The audited command: the first process, or the sandbox's process that starts it (and that process's later
                // execs, like rustup's cargo that execs the toolchain's)
                let parent_sandbox = p.parent.and_then(|q| procs.get(&q)).is_some_and(|q| q.sandbox);
                let is_root = (Some(pid) == root && p.parent.is_none()) || parent_sandbox;
                if ok {
                    let av = arg(if is_execve { 1 } else { 2 }).cloned().unwrap_or_default();
                    let argv =
                        re!(r"(?s)^\[(.*)\]$").captures(&av).map(|c| split_args(&c[1]).iter().map(|a| str_arg(Some(a)).unwrap_or_else(|| a.clone())).collect());
                    let e = procs.get_mut(&pid).unwrap();
                    e.exe = Some(target.clone());
                    // Secrets on the command line (`--password VALUE`) stay out of the process's description
                    e.argv = argv.map(|a: Vec<String>| crate::util::redact_argv(&a));
                    // The first process is the sandbox (bwrap) when strace traces it from outside; its process that execs
                    // something else starts the audited command
                    if Some(pid) == root && p.parent.is_none() && !p.sandbox && file.rsplit('/').next() == Some("bwrap") {
                        e.sandbox = true;
                    } else if is_root || p.sandbox {
                        e.sandbox = false;
                        started = true;
                    }
                }
                // The audited command itself is not an operation of the tool
                if !is_root {
                    add("exec", target);
                }
            }
            "chdir" => {
                if let (true, Some(d)) = (ok, str_arg(arg(0))) {
                    procs.get_mut(&pid).unwrap().cwd = Some(join(p.cwd.as_deref(), &d));
                }
            }
            "fchdir" => {
                if let (true, Some(d)) = (ok, dirfd(arg(0))) {
                    procs.get_mut(&pid).unwrap().cwd = Some(d);
                }
            }
            "open" | "creat" | "openat" | "openat2" => {
                let at = name.starts_with("openat");
                let Some(file) = str_arg(arg(if at { 1 } else { 0 })) else { continue };
                let flags = arg(if at { 2 } else { 1 }).cloned().unwrap_or_default();
                if name != "creat" && !re!("O_WRONLY|O_RDWR|O_CREAT|O_TRUNC|O_APPEND").is_match(&flags) {
                    continue;
                }
                let fd_path = if ok { re!(r"^<(.*)>").captures(after.trim()).map(|c| cstring(&c[1])) } else { None };
                let dir = if at { dirfd(arg(0)) } else { p.cwd.clone() };
                add("fs.write", fd_path.unwrap_or_else(|| join(dir.as_deref(), &file)));
            }
            "mkdir" | "unlink" | "rmdir" | "truncate" | "chmod" | "chown" | "lchown" | "utime" | "utimes" | "mknod" | "setxattr" | "lsetxattr"
            | "removexattr" | "lremovexattr" => {
                if let Some(file) = str_arg(arg(0)) {
                    add("fs.write", join(p.cwd.as_deref(), &file));
                }
            }
            "mkdirat" | "unlinkat" | "fchmodat" | "fchmodat2" | "fchownat" | "mknodat" | "futimesat" => {
                if let Some(file) = str_arg(arg(1)) {
                    add("fs.write", join(dirfd(arg(0)).as_deref(), &file));
                }
            }
            // The metadata of a file through a descriptor (works on one opened read-only): the descriptor's path, from -y
            "fchmod" | "fchown" | "fsetxattr" | "fremovexattr" => {
                if let Some(d) = dirfd(arg(0)) {
                    add("fs.write", d);
                }
            }
            // utimensat(fd, NULL, ...) is futimens: the descriptor's own file
            "utimensat" => match str_arg(arg(1)) {
                Some(file) => add("fs.write", join(dirfd(arg(0)).as_deref(), &file)),
                None => {
                    if let Some(d) = dirfd(arg(0)) {
                        add("fs.write", d);
                    }
                }
            },
            "rename" | "link" | "symlink" => {
                if let Some(b) = str_arg(arg(1)) {
                    add("fs.write", join(p.cwd.as_deref(), &b));
                }
            }
            "renameat" | "renameat2" | "linkat" => {
                if let Some(b) = str_arg(arg(3)) {
                    add("fs.write", join(dirfd(arg(2)).as_deref(), &b));
                }
            }
            "symlinkat" => {
                if let Some(b) = str_arg(arg(2)) {
                    add("fs.write", join(dirfd(arg(1)).as_deref(), &b));
                }
            }
            "connect" => {
                if let Some(t) = sockaddr(arg(1)) {
                    add("net", t);
                }
            }
            "sendto" => {
                if let Some(t) = sockaddr(arg(4)) {
                    add("net", t);
                }
            }
            // UDP (Node's dgram sends with sendmsg): one operation per address a message was sent to
            "sendmsg" => {
                if let Some(t) = arg(1).and_then(|h| msg_name(h)) {
                    add("net", t);
                }
            }
            "sendmmsg" => {
                let list = arg(1).and_then(|l| l.strip_prefix('[')).and_then(|l| l.strip_suffix(']')).unwrap_or("");
                let mut seen = vec![];
                for m in split_args(list) {
                    if let Some(t) = m.strip_prefix("{msg_hdr=").and_then(msg_name) {
                        if !seen.contains(&t) {
                            seen.push(t.clone());
                            add("net", t);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    StraceResult { events, procs, ns_pids, started }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_calls_like_the_regex() {
        let re = Regex::new(r"(?s)^(\w+)\((.*)\)\s+=\s+(-?\d+|\?)(.*)$").unwrap();
        for line in [
            r#"openat(AT_FDCWD</w>, "a) = 1", O_RDONLY) = 3</w/a) = 1>"#,
            r#"connect(5, {sa_family=AF_INET}, 16) = -1 EINPROGRESS (Operation now in progress)"#,
            r#"exit_group(0) = ?"#,
            r#"read(3, "x", 1) =  12 y"#,
            r#"foo(1) = x"#,
            r#"foo(1)"#,
            r#"(1) = 2"#,
            // the spaces around `=` are required, and the `=`
            r#"foo(1)=2"#,
            r#"foo(1)= 2"#,
            r#"foo(1) =2"#,
            r#"foo(1) x 2"#,
            r#"foo(")") x 2"#,
            r#"foo(") = 1") x 2"#,
        ] {
            let want = re.captures(line).map(|c| (c[1].to_string(), c[2].to_string(), c[3].to_string(), c[4].to_string()));
            let got = split_call(line).map(|(a, b, c, d)| (a.to_string(), b.to_string(), c.to_string(), d.to_string()));
            assert_eq!(got, want, "{line}");
        }
        let re = Regex::new(r#"^"((?:[^"\\]|\\.)*)"(\.\.\.)?$"#).unwrap();
        for arg in [r#""abc""#, r#""a\"b""#, r#""abc"..."#, r#""a"b""#, r#"""#, r#""""#, r#""..."""#, r#""x\""#, "5", r#""a"...x"#] {
            assert_eq!(quoted(arg), re.captures(arg).map(|c| c.get(1).unwrap().as_str()), "{arg}");
        }
    }

    #[test]
    fn decodes_escapes() {
        assert_eq!(cstring(r"\346\227\245"), "日");
        assert_eq!(cstring(r"a\x41\n"), "aA\n");
    }

    #[test]
    fn parses_operations() {
        let log = [
            r#"100 execve("/usr/bin/node", ["node", "x.js"], 0x0 /* 3 vars */) = 0"#,
            r#"100 clone(child_stack=NULL, flags=CLONE_VM|CLONE_THREAD) = 101"#,
            r#"101 openat(AT_FDCWD</w>, "out.txt", O_WRONLY|O_CREAT|O_TRUNC, 0666) = 3</w/out.txt>"#,
            r#"100 connect(5<socket:[1]>, {sa_family=AF_INET, sin_port=htons(80), sin_addr=inet_addr("10.0.0.1")}, 16) = -1 EINPROGRESS (Operation now in progress)"#,
            r#"100 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>"#,
            r#"100 <... clone resumed>) = 102"#,
            r#"102 execve("/bin/sh", ["sh", "-c", "x"], 0x0 /* 3 vars */) = 0"#,
            r#"102 mkdir("d", 0777) = -1 EROFS (Read-only file system)"#,
        ]
        .join("\n");
        let r = parse_strace(&log, "/w");
        let ev: Vec<(i64, &str, &str, bool)> = r.events.iter().map(|e| (e.pid, e.kind, e.target.as_str(), e.ok)).collect();
        assert_eq!(
            ev,
            vec![(100, "fs.write", "/w/out.txt", true), (100, "net", "10.0.0.1:80", true), (102, "exec", "/bin/sh", true), (102, "fs.write", "/w/d", false)]
        );
        assert_eq!(r.procs[&102].parent, Some(100));
        assert_eq!(r.procs[&102].argv.as_ref().unwrap()[2], "x");
    }

    /// The child's execve can come before the parent's clone resumes (posix_spawn): the child keeps its program
    #[test]
    fn a_child_that_started_its_program_before_the_clone_resumed_keeps_it() {
        let log = [
            r#"1  execve("/r/tool", ["tool"], 0x0 /* 3 vars */) = 0"#,
            r#"1  clone3({flags=CLONE_VM|CLONE_VFORK, exit_signal=SIGCHLD, stack=0x1, stack_size=0x9000}, 88 <unfinished ...>"#,
            r#"2  execve("/usr/bin/git", ["git", "status"], 0x0 /* 3 vars */) = 0"#,
            r#"1  <... clone3 resumed>) = 2"#,
            r#"1  clone(child_stack=NULL, flags=SIGCHLD) = 3"#,
        ]
        .join("\n");
        let r = parse_strace(&log, "/w");
        assert_eq!(
            (r.procs[&2].exe.as_deref(), r.procs[&2].argv.as_ref().map(|a| a[0].as_str()), r.procs[&2].parent),
            (Some("/usr/bin/git"), Some("git"), Some(1))
        );
        // a child seen first at the clone has the parent's program until it starts its own
        assert_eq!((r.procs[&3].exe.as_deref(), r.procs[&3].parent), (Some("/r/tool"), Some(1)));
        // its exec, seen before the clone, was made by the parent's program (else the operation would go through "?")
        let exec: Vec<(i64, &str, Option<&str>)> = r.events.iter().map(|e| (e.pid, e.kind, e.program.as_deref())).collect();
        assert_eq!(exec, [(2, "exec", Some("/r/tool"))]);
    }

    /// On a busy machine, the command's execve can come before the sandbox's clone resumes: the command is still the
    /// sandbox's child, its own process (not the sandbox), and what it starts is the tool's, as in the usual order
    #[test]
    fn the_command_started_before_the_sandbox_clone_resumed_is_judged_alike() {
        let (head, tail) = (
            [
                r#"1 execve("/usr/bin/bwrap", ["bwrap", "--", "node"], 0x0 /* 3 vars */) = 0"#,
                r#"1 clone(child_stack=NULL, flags=CLONE_NEWNS|CLONE_NEWPID|SIGCHLD) = 2"#,
            ],
            [
                r#"3 clone(child_stack=NULL, flags=CLONE_CHILD_CLEARTID|CLONE_CHILD_SETTID|SIGCHLD, child_tidptr=0x1) = 8 /* 4 in strace's PID NS */"#,
                r#"4 execve("/usr/bin/node", ["/usr/bin/node", "t.mts"], 0x0 /* 3 vars */) = 0"#,
                r#"4 openat(AT_FDCWD</w>, "out.txt", O_WRONLY|O_CREAT|O_TRUNC, 0666) = 3</w/out.txt>"#,
            ],
        );
        // (the sandbox's own write before it starts the command is not the tool's)
        let exec = [
            r#"3 openat(AT_FDCWD</>, "/proc/self/setgroups", O_WRONLY) = 3</proc/3/setgroups>"#,
            r#"3 execve("/usr/bin/node", ["node", "--test", "t.mts"], 0x0 /* 3 vars */) = 0"#,
        ];
        let clone = r#"2 clone(child_stack=NULL, flags=CLONE_CHILD_CLEARTID|CLONE_CHILD_SETTID|SIGCHLD, child_tidptr=0x1) = 2 /* 3 in strace's PID NS */"#;
        let usual = [&head[..], &[clone], &exec[..], &tail[..]].concat();
        let late = [
            &head[..],
            &[r#"2 clone(child_stack=NULL, flags=CLONE_CHILD_CLEARTID|CLONE_CHILD_SETTID|SIGCHLD <unfinished ...>"#],
            &exec[..],
            &[r#"2 <... clone resumed>, child_tidptr=0x1) = 2 /* 3 in strace's PID NS */"#],
            &tail[..],
        ]
        .concat();
        for log in [usual, late] {
            let r = parse_strace(&log.join("\n"), "/w");
            let ev: Vec<(i64, &str, &str, Option<&str>)> = r.events.iter().map(|e| (e.pid, e.kind, e.target.as_str(), e.program.as_deref())).collect();
            assert_eq!(ev, [(4, "exec", "/usr/bin/node", Some("/usr/bin/node")), (4, "fs.write", "/w/out.txt", Some("/usr/bin/node"))], "{log:?}");
            assert_eq!((r.procs[&3].parent, r.procs[&3].sandbox, r.procs[&4].parent, r.started), (Some(2), false, Some(3), true), "{log:?}");
            assert_eq!(r.ns_pids, [(2, 3), (8, 4)].into(), "{log:?}");
        }
        // a child of the tool, before its clone resumes: the tool's directory and command line until it starts its own
        let log = [
            r#"1 execve("/r/tool", ["tool", "-x"], 0x0 /* 3 vars */) = 0"#,
            r#"1 chdir("/x") = 0"#,
            r#"1 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>"#,
            r#"2 mkdir("d", 0777) = 0"#,
            r#"1 <... clone resumed>) = 2"#,
        ]
        .join("\n");
        let r = parse_strace(&log, "/w");
        assert_eq!(r.events.iter().map(|e| (e.pid, e.target.as_str(), e.program.as_deref())).collect::<Vec<_>>(), [(2, "/x/d", Some("/r/tool"))]);
        assert_eq!((r.procs[&2].parent, r.procs[&2].argv.clone()), (Some(1), Some(vec!["tool".to_string(), "-x".to_string()])));
        // a thread whose lines come before its clone3 resumes is its process's
        let log = [
            r#"1 execve("/r/tool", ["tool"], 0x0 /* 3 vars */) = 0"#,
            r#"1 clone3({flags=CLONE_VM|CLONE_FS|CLONE_FILES|CLONE_SIGHAND|CLONE_THREAD, exit_signal=0, stack=0x1, stack_size=0x9000}, 88 <unfinished ...>"#,
            r#"5 openat(AT_FDCWD</w>, "a.txt", O_WRONLY|O_CREAT, 0666) = 3</w/a.txt>"#,
            r#"1 <... clone3 resumed>) = 5"#,
        ]
        .join("\n");
        let r = parse_strace(&log, "/w");
        assert_eq!(r.events.iter().map(|e| (e.pid, e.target.as_str())).collect::<Vec<_>>(), [(1, "/w/a.txt")]);
        assert!(!r.procs.contains_key(&5));
    }

    /// Without clone3 (an older kernel, or a sandbox that refuses it), glibc tries it, gets ENOSYS, then calls clone: the
    /// failed clone3's stack (glibc's frame only) must not hide the one before it, where the program was started
    #[test]
    fn a_failed_clone3_keeps_the_stack_of_the_spawn() {
        let log = [
            r#"1  execve("/r/tool", ["tool"], 0x0 /* 3 vars */) = 0"#,
            r#"1  rt_sigprocmask(SIG_BLOCK, ~[], [], 8) = 0"#,
            " > /r/tool(tool::spawn+0x1) [0x11]",
            r#"1  clone3({flags=CLONE_VM|CLONE_VFORK|CLONE_CLEAR_SIGHAND, exit_signal=SIGCHLD, stack=0x1, stack_size=0x9000}, 88) = -1 ENOSYS (Function not implemented)"#,
            " > /usr/lib/libc.so.6(__clone+0x23d) [0x22]",
            " > unexpected_backtracing_error [0x1000]",
            r#"1  clone(child_stack=0x1, flags=CLONE_VM|CLONE_VFORK|SIGCHLD <unfinished ...>"#,
            r#"2  execve("/usr/bin/git", ["git", "status"], 0x0 /* 3 vars */) = 0"#,
            r#"1  <... clone resumed>) = 2"#,
            " > /usr/lib/libc.so.6(__clone+0x44) [0x33]",
            " > unexpected_backtracing_error [0x1000]",
            r#"1  clone3({flags=CLONE_VM, exit_signal=SIGCHLD, stack=0x1, stack_size=0x9000}, 88) = -1 ENOSYS (Function not implemented)"#,
            r#"1  clone(child_stack=NULL, flags=SIGCHLD) = 3"#,
        ]
        .join("\n");
        let r = parse_strace(&log, "/w");
        let offsets = |pid: i64| -> Vec<Vec<u64>> { r.procs[&pid].spawn_stacks.iter().map(|s| s.iter().map(|f| f.offset).collect()).collect() };
        // the clone's own stack, then the thread's last one before it: the rt_sigprocmask's, not the failed clone3's
        assert_eq!(offsets(2), [vec![0x33], vec![0x11]]);
        assert_eq!(r.procs[&2].parent, Some(1));
        // a failed clone3 with no stack lines changes nothing either
        assert_eq!(offsets(3), [vec![0x33]]);
    }

    /// File names with what the arguments' structure is made of, as strace prints them (taken from strace 6.8): a
    /// descriptor's path is one argument whatever it holds (strace escapes <, > and " there)
    #[test]
    fn descriptors_paths_with_brackets_commas_and_quotes() {
        let log = [
            r#"1  fchmod(20</t/odd)d,ir/a]b>, 0600) = 0"#,
            r#"1  fchmod(20</t/odd)d,ir/c)d,e>, 0600) = 0"#,
            r#"1  fchmod(20</t/odd)d,ir/f\76g\74h>, 0600) = 0"#,
            r#"1  fchmod(20</t/odd)d,ir/i\"j>, 0600) = 0"#,
            r#"1  mkdirat(7</t/odd)d,ir>, "sub", 0777) = 0"#,
            r#"1  openat(AT_FDCWD</t/a,b)>, "x[1]", O_WRONLY|O_CREAT, 0666) = 3</t/a,b)/x[1]>"#,
            r#"1  unlinkat(7</t/q\"r>, "s<t\"u", 0) = 0"#,
        ]
        .join("\n");
        let r = parse_strace(&log, "/w");
        let got: Vec<&str> = r.events.iter().map(|e| e.target.as_str()).collect();
        assert_eq!(got, ["/t/odd)d,ir/a]b", "/t/odd)d,ir/c)d,e", "/t/odd)d,ir/f>g<h", "/t/odd)d,ir/i\"j", "/t/odd)d,ir/sub", "/t/a,b)/x[1]", "/t/q\"r/s<t\"u"]);
    }
}
