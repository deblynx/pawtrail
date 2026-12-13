//! The snapshot of a tool's external operations (docs/snapshots.md): `pawtrail.snap` next to `pawtrail.json`, one entry
//! per line as JSON, sorted. An entry is one kind of operation, on one target pattern, made by one function of the tool
//! (its site), optionally through a package or a program (`via`).
//!
//! An observed operation is explained by an entry when the site, the kind and `via` are the same and the target matches
//! the entry's pattern. Observed targets are generalized before they become entries: the variables put back, the parts
//! that vary from run to run made `*`, and the tool's own rules applied (`snapshot.generalize` in pawtrail.json).

use crate::patterns::{self, Vars};
use anyhow::{anyhow, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

pub const SNAPSHOT_FILE: &str = "pawtrail.snap";
/// The version of the file's format, in its first line
pub const FORMAT: u64 = 1;

/// The site of operations no frame of the tool made (the runtime's own, or seen only by strace)
pub const RUNTIME: &str = "<runtime>";
/// The site of operations of a process the tool's code did not start (the test command itself, `cargo`, ...)
pub const COMMAND: &str = "<command>";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub site: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl Entry {
    /// What an entry is, without its reason: two entries with the same key are one
    pub fn key(&self) -> (&str, &str, &str, &str) {
        (&self.site, &self.kind, self.via.as_deref().unwrap_or(""), &self.target)
    }

    /// Whether the entry explains an operation
    pub fn explains(&self, site: &str, kind: &str, via: Option<&str>, target: &str, vars: &Vars) -> Result<bool> {
        if self.site != site || self.kind != kind || self.via.as_deref() != via {
            return Ok(false);
        }
        patterns::matches(kind, &self.target, target, vars).map_err(|e| anyhow!("{SNAPSHOT_FILE}: {e}"))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub entries: Vec<Entry>,
}

impl Snapshot {
    pub fn parse(text: &str) -> Result<Snapshot> {
        let mut entries = vec![];
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let err = |e: String| anyhow!("{SNAPSHOT_FILE}:{}: {e}", i + 1);
            let v: serde_json::Value = serde_json::from_str(line).map_err(|e| err(e.to_string()))?;
            if let Some(version) = v.get("pawtrail-snapshot") {
                if version.as_u64() != Some(FORMAT) {
                    return Err(err(format!("format {version} (this pawtrail reads format {FORMAT})")));
                }
                continue;
            }
            let e: Entry = serde_json::from_value(v).map_err(|e| err(e.to_string()))?;
            if !patterns::is_kind(&e.kind) {
                return Err(err(format!("unknown kind \"{}\" (one of {})", e.kind, patterns::KINDS.join(", "))));
            }
            entries.push(e);
        }
        Ok(Snapshot { entries })
    }

    /// The snapshot of a root: None when it has no snapshot file yet
    pub fn load(root: &str) -> Result<Option<Snapshot>> {
        let path = format!("{}/{SNAPSHOT_FILE}", root.trim_end_matches('/'));
        match std::fs::read_to_string(&path) {
            Ok(text) => Snapshot::parse(&text).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(anyhow!("{path}: {e}")),
        }
    }

    /// The file's text: the header, then the entries sorted by site, kind, via and target, one per line (two with the
    /// same key are one: the first reason is kept)
    pub fn to_text(&self) -> String {
        let mut entries: Vec<&Entry> = self.entries.iter().collect();
        entries.sort_by(|a, b| a.key().cmp(&b.key()));
        entries.dedup_by(|b, a| a.key() == b.key());
        let mut out = format!("{{\"pawtrail-snapshot\":{FORMAT}}}\n");
        for e in entries {
            out.push_str(&serde_json::to_string(e).expect("an entry is JSON"));
            out.push('\n');
        }
        out
    }

    /// Every entry that explains an operation (entries can overlap: a wide one and a narrow one, both seen)
    pub fn explaining(&self, site: &str, kind: &str, via: Option<&str>, target: &str, vars: &Vars) -> Result<Vec<usize>> {
        let mut out = vec![];
        for (i, e) in self.entries.iter().enumerate() {
            if e.explains(site, kind, via, target, vars)? {
                out.push(i);
            }
        }
        Ok(out)
    }
}

/// A fingerprint of a snapshot file's text (FNV-1a, 64 bits), so that numbers from a report are not applied to a
/// snapshot that changed since
pub fn fingerprint(text: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

/// The tool's own rules for its targets (`snapshot.generalize` in pawtrail.json): a regex and its replacement
pub type Rules = Vec<(Regex, String)>;

macro_rules! re {
    ($s:expr) => {{
        static RE: OnceLock<Regex> = OnceLock::new();
        RE.get_or_init(|| Regex::new($s).unwrap())
    }};
}

/// A target as a pattern for an entry. `target` has the variables put back already (`{tmp}/...`). The parts that vary
/// from run to run become `*`:
///
/// - the random part of a directory a `mkdtemp` call of the run made: `prefixes` are those calls' prefixes (with the
///   variables put back too), and a target under one of them, 6 letters or digits on, is under such a directory
/// - a run of 6 or more letters and digits that mixes them (a random name made otherwise, a hash), or of 6 or more digits
///   (a time)
/// - the process id of `/proc/<pid>`
/// - a port in the ephemeral range (32768 and above), of a network target
///
/// and a program started by its absolute path outside the variables (`/usr/bin/git`) is named by its name (`git`): where
/// a system's programs are installed differs between machines.
///
/// then the tool's rules are applied, in order. Characters that patterns read (`*`, `?`, `{`, `}` that are not a
/// variable), and white space at either end (patterns are trimmed), are made wildcards that match them.
pub fn generalize(kind: &str, target: &str, prefixes: &[String], rules: &Rules) -> String {
    let mut t = target.to_string();
    // (a program by its name: no variable was put back into it)
    let named = kind == "exec" && t.starts_with('/');
    if named {
        t = t.rsplit('/').next().unwrap_or("").to_string();
    }
    // The patterns of connections and of programs by name know only `*`; the others are path patterns (`*`, `?`, `**`)
    let loose = (kind == "net" && !t.starts_with("unix:")) || (kind == "exec" && !t.contains('/'));
    let wild = if loose { "*" } else { "?" };
    // Characters a pattern would read are matched, not read: in a path pattern by `?`; in the others `*` and `?` mean
    // themselves already, and braces are matched by `*`. The variable put back at the start (`{tmp}/a`, `{node}`) stays
    let quote = |t: &str| {
        let head = if kind == "net" || named { None } else { re!(r"^\{[A-Za-z0-9_]+\}").find(t).map(|m| m.end()) }.unwrap_or(0);
        let rest = re!(r"[*?{}]")
            .replace_all(&t[head..], |c: &regex::Captures| if loose && &c[0] != "{" && &c[0] != "}" { c[0].to_string() } else { wild.to_string() });
        format!("{}{rest}", &t[..head])
    };
    t = quote(&t);
    for p in prefixes.iter().map(|p| quote(p)).filter(|p| !p.is_empty()) {
        let Some(rest) = t.strip_prefix(p.as_str()) else { continue };
        let random = rest.len() >= 6 && rest.as_bytes()[..6].iter().all(u8::is_ascii_alphanumeric) && (rest.len() == 6 || rest.as_bytes()[6] == b'/');
        if random {
            t = format!("{p}*{}", &rest[6..]);
            break;
        }
    }
    if kind == "net" && !t.starts_with("unix:") {
        if let Some(i) = t.rfind(':') {
            if t[i + 1..].parse::<u32>().is_ok_and(|p| p >= 32768) {
                t = format!("{}:*", &t[..i]);
            }
        }
    } else {
        t = re!(r"^/proc/\d+/").replace(&t, "/proc/*/").into_owned();
        t = re!(r"\{[A-Za-z0-9_]+\}|[A-Za-z0-9]{6,}")
            .replace_all(&t, |c: &regex::Captures| {
                let s = &c[0];
                let digits = s.bytes().filter(u8::is_ascii_digit).count();
                let varies = !s.starts_with('{') && (digits == s.len() || (digits > 0 && s.bytes().any(|b| b.is_ascii_alphabetic())));
                if varies {
                    "*".to_string()
                } else {
                    s.to_string()
                }
            })
            .into_owned();
    }
    for (re, to) in rules {
        t = re.replace_all(&t, to.as_str()).into_owned();
    }
    // Patterns are trimmed when they are read: white space at either end is matched by a wildcard
    // (all of it white space: the start is past the end, and nothing is between)
    let (start, end) = (t.len() - t.trim_start().len(), t.trim_end().len());
    let q = |s: &str| wild.repeat(s.chars().count());
    format!("{}{}{}", q(&t[..start]), t.get(start..end).unwrap_or(""), q(&t[end.max(start)..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(site: &str, kind: &str, via: Option<&str>, target: &str) -> Entry {
        Entry { site: site.into(), kind: kind.into(), via: via.map(String::from), target: target.into(), reason: None }
    }

    #[test]
    fn the_file_is_sorted_one_entry_a_line() {
        let s = Snapshot {
            entries: vec![
                e("src/run.rs#run_sandboxed", "exec", None, "strace"),
                Entry { reason: Some("the hook".into()), ..e("src/run.rs#hook_dir", "fs.write", None, "{tmp}/pawtrail-hook-*/hook.mjs") },
                e("src/run.rs#hook_dir", "fs.write", None, "{tmp}/pawtrail-hook-*/hook.mjs"),
                e("src/a.mts#save", "net", Some("undici"), "example.com:443"),
            ],
        };
        let text = s.to_text();
        assert_eq!(
            text,
            "{\"pawtrail-snapshot\":1}\n\
             {\"site\":\"src/a.mts#save\",\"kind\":\"net\",\"via\":\"undici\",\"target\":\"example.com:443\"}\n\
             {\"site\":\"src/run.rs#hook_dir\",\"kind\":\"fs.write\",\"target\":\"{tmp}/pawtrail-hook-*/hook.mjs\",\"reason\":\"the hook\"}\n\
             {\"site\":\"src/run.rs#run_sandboxed\",\"kind\":\"exec\",\"target\":\"strace\"}\n"
        );
        let back = Snapshot::parse(&text).unwrap();
        assert_eq!(back.entries.len(), 3);
        assert_eq!(back.to_text(), text);
    }

    #[test]
    fn a_malformed_file_says_where() {
        let err = |t: &str| Snapshot::parse(t).unwrap_err().to_string();
        assert!(err("{\"pawtrail-snapshot\":2}").contains("pawtrail.snap:1: format 2"), "{}", err("{\"pawtrail-snapshot\":2}"));
        assert!(err("\n{\"site\":1}").starts_with("pawtrail.snap:2: "));
        assert!(err("{\"site\":\"a#b\",\"kind\":\"fs.read\",\"target\":\"x\"}").contains("unknown kind \"fs.read\""));
        assert!(err("{\"site\":\"a#b\",\"kind\":\"exec\",\"target\":\"x\",\"other\":1}").contains("unknown field"));
        assert!(Snapshot::parse("").unwrap().entries.is_empty());
    }

    #[test]
    fn an_entry_explains_the_same_site_kind_and_via_with_a_matching_target() {
        let vars = Vars::from([("tmp".to_string(), "/t".to_string())]);
        let s = Snapshot { entries: vec![e("a#f", "fs.write", None, "{tmp}/*.json"), e("a#f", "net", Some("undici"), "example.com:*")] };
        let x = |site, kind, via, target| s.explaining(site, kind, via, target, &vars).unwrap();
        assert_eq!(x("a#f", "fs.write", None, "/t/a.json"), vec![0]);
        assert_eq!(x("a#f", "fs.write", None, "/t/a/b.json"), Vec::<usize>::new());
        assert_eq!(x("a#g", "fs.write", None, "/t/a.json"), Vec::<usize>::new());
        assert_eq!(x("a#f", "fs.write", Some("fs-extra"), "/t/a.json"), Vec::<usize>::new());
        assert_eq!(x("a#f", "net", Some("undici"), "example.com:443"), vec![1]);
        assert_eq!(x("a#f", "net", None, "example.com:443"), Vec::<usize>::new());
        // overlapping entries: every one that matches
        let s = Snapshot { entries: vec![e("a#f", "fs.write", None, "{tmp}/**"), e("a#f", "fs.write", None, "{tmp}/*.json")] };
        assert_eq!(s.explaining("a#f", "fs.write", None, "/t/a.json", &vars).unwrap(), [0, 1]);
    }

    #[test]
    fn targets_lose_what_varies_from_run_to_run() {
        let g = |kind, t: &str| generalize(kind, t, &[], &vec![]);
        assert_eq!(g("fs.write", "{tmp}/pawtrail-hook-Ab12cD/hook.mjs"), "{tmp}/pawtrail-hook-*/hook.mjs");
        assert_eq!(g("fs.write", "{tmp}/report-1732950000123.json"), "{tmp}/report-*.json");
        assert_eq!(g("exec", "{root}/target/release/deps/cli-1a2b3c4d5e6f7a8b"), "{root}/target/release/deps/cli-*");
        assert_eq!(g("fs.write", "/proc/4242/uid_map"), "/proc/*/uid_map");
        assert_eq!(g("exec", "/usr/bin/git"), "git");
        assert_eq!(g("exec", "{node}"), "{node}");
        // words, short numbers and the variables stay
        assert_eq!(g("fs.write", "{coverage}/output/v8-12345/x86_64"), "{coverage}/output/v8-12345/x86_64");
        assert_eq!(g("net", "127.0.0.1:41234"), "127.0.0.1:*");
        assert_eq!(g("net", "example.com:443"), "example.com:443");
        // (a unix socket is a path)
        assert_eq!(g("net", "unix:/run/a1b2c3d4.sock"), "unix:/run/*.sock");
        // what a pattern would read is matched, not read
        assert_eq!(g("fs.write", "/a/{x}*?.txt"), "/a/?x???.txt");
        assert_eq!(g("fs.write", "/a/{.txt"), "/a/?.txt");
        assert_eq!(g("net", " a:1 "), "*a:1*");
        assert_eq!(g("fs.write", "/a/b "), "/a/b?");
        assert_eq!(g("fs.write", " /a/b"), "?/a/b");
        assert_eq!(g("net", "  "), "**");
        // (in the patterns of connections and of programs by name, `*` and `?` mean themselves already)
        assert_eq!(g("net", "a?b*{c}:1"), "a?b**c*:1");
        assert_eq!(g("fs.write", "{tmp}/{x}/{tmp}"), "{tmp}/?x?/?tmp?", "only the variable put back is one");
        assert_eq!(g("exec", "/usr/bin/a?b{"), "a?b*");
        assert_eq!(g("exec", "/usr/bin/{x}"), "*x*");
        let rules = vec![(Regex::new(r"/cache/[^/]+$").unwrap(), "/cache/*".to_string())];
        assert_eq!(generalize("fs.write", "{home}/.tool/cache/entry", &[], &rules), "{home}/.tool/cache/*");
        // under a directory a mkdtemp call of the run made, whatever its random part looks like
        let made = ["{tmp}/bad-".to_string()];
        assert_eq!(generalize("fs.write", "{tmp}/bad-bIoxMp/a.txt", &made, &vec![]), "{tmp}/bad-*/a.txt");
        assert_eq!(generalize("fs.write", "{tmp}/bad-bIoxMp", &made, &vec![]), "{tmp}/bad-*");
        assert_eq!(generalize("fs.write", "{tmp}/bad-out/a.txt", &made, &vec![]), "{tmp}/bad-out/a.txt", "not 6 characters");
        assert_eq!(generalize("fs.write", "{tmp}/bad-bIoxMpX/a", &made, &vec![]), "{tmp}/bad-bIoxMpX/a");
    }

    #[test]
    fn a_generalized_target_matches_the_target() {
        let vars = Vars::from([("tmp".to_string(), "/t".to_string())]);
        for (kind, t) in [
            ("fs.write", "/t/x-Ab12cD/f"),
            ("fs.write", "/a/b*c?d"),
            ("net", "127.0.0.1:40000"),
            ("exec", "/usr/bin/git"),
            ("net", " x:1 "),
            ("fs.write", "/a/b "),
            ("net", "a?b*{c}:1"),
            ("exec", "/x/a?b{"),
        ] {
            let short = t.replacen("/t/", "{tmp}/", 1);
            let p = generalize(kind, &short, &[], &vec![]);
            assert!(patterns::matches(kind, &p, t, &vars).unwrap(), "{p} / {t}");
        }
    }

    #[test]
    fn fingerprints_differ_with_the_text() {
        assert_eq!(fingerprint(""), "cbf29ce484222325");
        assert_ne!(fingerprint("a"), fingerprint("b"));
    }
}
