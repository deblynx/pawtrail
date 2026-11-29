//! strace's output generated from its grammar rather than mutated as text: processes, syscalls, paths (any bytes, quoted
//! as strace quotes them), socket addresses and results, printed as strace prints them, then parsed. The parser must give
//! back exactly the operations that were generated: the right process, kind, target and result, nothing more.
#![no_main]
use libfuzzer_sys::arbitrary::{self, Arbitrary};
use libfuzzer_sys::fuzz_target;

#[derive(Arbitrary, Debug)]
enum Call {
    Open { path: Name, write: bool, at_dir: bool },
    Creat { path: Name },
    Mkdir { path: Name },
    Unlink { path: Name, at_dir: bool },
    Rename { from: Name, to: Name },
    Chmod { path: Name },
    Fchmod { fd_path: Name },
    Chown { path: Name },
    Utimensat { path: Option<Name> },
    Setxattr { path: Name },
    Connect { addr: Addr },
    Sendto { addr: Addr },
    Sendmsg { addr: Option<Addr> },
    Read { path: Name },
}

/// A file name: any bytes but "/" and NUL, at least one
#[derive(Arbitrary, Debug)]
struct Name(Vec<u8>);

#[derive(Arbitrary, Debug)]
enum Addr {
    V4([u8; 4], u16),
    V6([u16; 8], u16),
    Unix(Name),
}

#[derive(Arbitrary, Debug)]
struct Line {
    pid: u8,
    call: Call,
    denied: bool,
}

fn name(n: &Name) -> Vec<u8> {
    let mut b: Vec<u8> = n.0.iter().copied().filter(|&c| c != b'/' && c != 0).collect();
    if b.is_empty() || b == b"." || b == b".." {
        b = b"f".to_vec();
    }
    b
}

/// Bytes as strace quotes them: printable ASCII as is (" and \ escaped), \n \t by name, the rest in octal (three digits
/// when a digit follows); in a descriptor's path (-y), < and > in octal too
fn quote_as(b: &[u8], fd: bool) -> String {
    let mut out = String::new();
    for (i, &c) in b.iter().enumerate() {
        match c {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\t' => out.push_str("\\t"),
            b'<' | b'>' if fd && b.get(i + 1).is_some_and(|n| n.is_ascii_digit()) => out.push_str(&format!("\\{c:03o}")),
            b'<' | b'>' if fd => out.push_str(&format!("\\{c:o}")),
            0x20..=0x7e => out.push(c as char),
            _ if b.get(i + 1).is_some_and(|n| n.is_ascii_digit()) => out.push_str(&format!("\\{c:03o}")),
            _ => out.push_str(&format!("\\{c:o}")),
        }
    }
    out
}

fn quote(b: &[u8]) -> String {
    quote_as(b, false)
}

fn quote_fd(b: &[u8]) -> String {
    quote_as(b, true)
}

/// What the parser must report for the path: the bytes, decoded as UTF-8 (lossy), under the directory
fn shown(dir: &str, n: &[u8]) -> String {
    format!("{dir}/{}", String::from_utf8_lossy(n))
}

fn addr(a: &Addr) -> (String, String) {
    match a {
        Addr::V4(ip, port) => {
            let ip = format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3]);
            (format!(r#"{{sa_family=AF_INET, sin_port=htons({port}), sin_addr=inet_addr("{ip}")}}"#), format!("{ip}:{port}"))
        }
        Addr::V6(seg, port) => {
            let ip = std::net::Ipv6Addr::new(seg[0], seg[1], seg[2], seg[3], seg[4], seg[5], seg[6], seg[7]).to_string();
            (
                format!(r#"{{sa_family=AF_INET6, sin6_port=htons({port}), sin6_flowinfo=htonl(0), inet_pton(AF_INET6, "{ip}", &sin6_addr), sin6_scope_id=0}}"#),
                format!("[{ip}]:{port}"),
            )
        }
        Addr::Unix(n) => {
            let p = name(n);
            (format!(r#"{{sa_family=AF_UNIX, sun_path="/run/{}"}}"#, quote(&p)), format!("unix:{}", shown("/run", &p)))
        }
    }
}

fuzz_target!(|lines: Vec<Line>| {
    let mut log = vec![r#"1  execve("/usr/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0"#.to_string()];
    let mut want: Vec<(i64, &str, String, bool)> = vec![];
    // processes 2..4, children of 1, each started once
    let mut started = std::collections::HashSet::new();
    for l in &lines {
        let pid = 2 + i64::from(l.pid % 3);
        if started.insert(pid) {
            log.push(format!("1  vfork() = {pid}"));
        }
        let (err, ret_fd) = if l.denied { (" = -1 EACCES (Permission denied)".to_string(), None) } else { (" = 0".to_string(), Some(())) };
        let mut push = |line: String, kind: &'static str, target: String| {
            log.push(format!("{pid}  {line}"));
            want.push((pid, kind, target, !l.denied));
        };
        match &l.call {
            Call::Open { path, write, at_dir } => {
                let n = name(path);
                let dir = if *at_dir { "/w/d" } else { "/w" };
                let flags = if *write { "O_WRONLY|O_CREAT|O_TRUNC" } else { "O_RDONLY" };
                let full = shown(dir, &n);
                let ret = match ret_fd {
                    Some(()) => format!(" = 3</{}/{}>", &dir[1..], quote_fd(&n)),
                    None => err.clone(),
                };
                let line = format!(r#"openat({}, "{dir}/{}", {flags}, 0666){ret}"#, if *at_dir { "7</w/d>" } else { "AT_FDCWD</w>" }, quote(&n));
                if *write {
                    push(line, "fs.write", full);
                } else {
                    log.push(format!("{pid}  {line}"));
                }
            }
            Call::Creat { path } => {
                let n = name(path);
                push(format!(r#"creat("/w/{}", 0644){err}"#, quote(&n)), "fs.write", shown("/w", &n));
            }
            Call::Mkdir { path } => {
                let n = name(path);
                push(format!(r#"mkdir("/w/{}", 0777){err}"#, quote(&n)), "fs.write", shown("/w", &n));
            }
            Call::Unlink { path, at_dir } => {
                let n = name(path);
                if *at_dir {
                    push(format!(r#"unlinkat(7</w/d>, "{}", 0){err}"#, quote(&n)), "fs.write", shown("/w/d", &n));
                } else {
                    push(format!(r#"unlink("/w/{}"){err}"#, quote(&n)), "fs.write", shown("/w", &n));
                }
            }
            Call::Rename { from, to } => {
                let (a, b) = (name(from), name(to));
                push(format!(r#"rename("/w/{}", "/w/d/{}"){err}"#, quote(&a), quote(&b)), "fs.write", shown("/w/d", &b));
            }
            Call::Chmod { path } => {
                let n = name(path);
                push(format!(r#"fchmodat(AT_FDCWD</w>, "/w/{}", 0600){err}"#, quote(&n)), "fs.write", shown("/w", &n));
            }
            Call::Fchmod { fd_path } => {
                let n = name(fd_path);
                push(format!(r#"fchmod(3</w/{}>, 0600){err}"#, quote_fd(&n)), "fs.write", shown("/w", &n));
            }
            Call::Chown { path } => {
                let n = name(path);
                push(format!(r#"chown("/w/{}", 0, 0){err}"#, quote(&n)), "fs.write", shown("/w", &n));
            }
            Call::Utimensat { path } => match path {
                Some(p) => {
                    let n = name(p);
                    push(format!(r#"utimensat(7</w/d>, "{}", NULL, 0){err}"#, quote(&n)), "fs.write", shown("/w/d", &n));
                }
                None => push(format!("utimensat(3</w/fd>, NULL, NULL, 0){err}"), "fs.write", "/w/fd".into()),
            },
            Call::Setxattr { path } => {
                let n = name(path);
                push(format!(r#"setxattr("/w/{}", "user.a", "b", 1, 0){err}"#, quote(&n)), "fs.write", shown("/w", &n));
            }
            Call::Connect { addr: a } => {
                let (text, target) = addr(a);
                push(format!("connect(5<socket:[1]>, {text}, 16){err}"), "net", target);
            }
            Call::Sendto { addr: a } => {
                let (text, target) = addr(a);
                push(format!(r#"sendto(5<socket:[1]>, "x", 1, 0, {text}, 16){err}"#), "net", target);
            }
            Call::Sendmsg { addr: a } => match a {
                Some(a) => {
                    let (text, target) = addr(a);
                    push(
                        format!(r#"sendmsg(5<socket:[1]>, {{msg_name={text}, msg_namelen=16, msg_iov=[{{iov_base="x", iov_len=1}}], msg_iovlen=1, msg_controllen=0, msg_flags=0}}, 0){err}"#),
                        "net",
                        target,
                    );
                }
                None => log.push(format!(r#"{pid}  sendmsg(5<socket:[1]>, {{msg_name=NULL, msg_namelen=0, msg_iov=[{{iov_base="x", iov_len=1}}], msg_iovlen=1, msg_controllen=0, msg_flags=0}}, 0){err}"#)),
            },
            Call::Read { path } => {
                let n = name(path);
                log.push(format!(r#"{pid}  openat(AT_FDCWD</w>, "/w/{}", O_RDONLY) = 3</w/{}>"#, quote(&n), quote_fd(&n)));
            }
        }
    }
    let r = pawtrail::strace::parse_strace(&log.join("\n"), "/w");
    let got: Vec<(i64, &str, String, bool)> = r.events.iter().filter(|e| e.kind != "exec").map(|e| (e.pid, e.kind, e.target.clone(), e.ok)).collect();
    assert_eq!(got, want, "{}", log.join("\n"));
});
