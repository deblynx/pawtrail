//! Target patterns of pawtrail annotations and of the policy in pawtrail.json.
//!
//! fs.write: paths. `*` matches within one path segment, `**` any number of segments; `dir/**` also matches `dir` itself.
//! net:      `host:port` or `unix:/path`. `*` matches anything.
//! exec:     a path pattern as for fs.write, or a bare name (no `/`) matched against the basename.
//! worker, addon: path patterns as for fs.write.

use regex::Regex;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

pub const KINDS: [&str; 6] = ["fs.write", "net", "exec", "worker", "addon", "dynamic"];

pub type Vars = HashMap<String, String>;

pub fn is_kind(k: &str) -> bool {
    KINDS.contains(&k)
}

fn var_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{([A-Za-z0-9_]+)\}").unwrap())
}

pub fn expand(pattern: &str, vars: &Vars) -> Result<String, String> {
    let mut err = None;
    let out = var_re().replace_all(pattern, |c: &regex::Captures| match vars.get(&c[1]) {
        Some(v) => v.clone(),
        None => {
            err.get_or_insert_with(|| format!("unknown variable {} in pattern \"{pattern}\"", &c[0]));
            String::new()
        }
    });
    match err {
        Some(e) => Err(e),
        None => Ok(out.into_owned()),
    }
}

fn escape(c: char) -> String {
    if ".+^${}()|[]\\".contains(c) {
        format!("\\{c}")
    } else {
        regex::escape(&c.to_string())
    }
}

fn path_regex(p: &str) -> String {
    let mut re = String::new();
    // (an iterator, not an index: a loop that cannot fail to advance)
    let mut chars = p.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '*' && chars.peek() == Some(&'*') {
            chars.next();
            // "**" as a whole segment is any number of segments, none included: "dir/**" matches dir itself, "a/**/b"
            // matches a/b, "**/b" matches b
            let next = chars.peek().copied();
            if re.ends_with('/') && (next.is_none() || next == Some('/')) {
                re.pop();
                re.push_str("(?:/.*)?");
            } else if re.is_empty() && next == Some('/') {
                re.push_str("(?:.*/)?");
                chars.next(); // the slash after "**" is in the group
            } else {
                re.push_str(".*");
            }
        } else if c == '*' {
            re.push_str("[^/]*");
        } else if c == '?' {
            re.push_str("[^/]");
        } else {
            re.push_str(&escape(c));
        }
    }
    format!("^{re}$")
}

fn loose_regex(p: &str) -> String {
    let parts: Vec<String> = p.split('*').map(|s| s.chars().map(escape).collect::<String>()).collect();
    format!("^{}$", parts.join(".*"))
}

/// Compiled regexes, by source (the same few patterns are matched against many targets). A run has a few dozen patterns;
/// the cache is cleared past a bound all the same, so that no input can make it grow without end
fn compiled(src: String) -> Result<Regex, String> {
    const MAX: usize = 4096;
    static CACHE: OnceLock<Mutex<HashMap<String, Regex>>> = OnceLock::new();
    // (a lock poisoned by a panic elsewhere still holds valid regexes)
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(r) = cache.get(&src) {
        return Ok(r.clone());
    }
    // Every pattern translates to a valid regex; a very long one can still be too big to compile
    let r = Regex::new(&src).map_err(|e| match e {
        regex::Error::CompiledTooBig(_) => "too long".to_string(),
        e => e.to_string(),
    })?;
    if cache.len() >= MAX {
        cache.clear();
    }
    cache.insert(src, r.clone());
    Ok(r)
}

pub fn matches(kind: &str, pattern: &str, target: &str, vars: &Vars) -> Result<bool, String> {
    let p = expand(pattern.trim(), vars)?;
    let compiled = |src: String| compiled(src).map_err(|e| format!("pattern \"{}\": {e}", pattern.chars().take(80).collect::<String>()));
    if kind == "net" {
        return Ok(if let Some(rest) = p.strip_prefix("unix:") {
            target.starts_with("unix:") && compiled(path_regex(rest))?.is_match(&target[5..])
        } else {
            compiled(loose_regex(&p))?.is_match(target)
        });
    }
    if kind == "exec" && !p.contains('/') {
        let base = &target[target.rfind('/').map_or(0, |i| i + 1)..];
        return Ok(compiled(loose_regex(&p))?.is_match(base));
    }
    Ok(compiled(path_regex(&p))?.is_match(target))
}

pub fn matches_any(kind: &str, patterns: Option<&Vec<String>>, target: &str, vars: &Vars) -> Result<bool, String> {
    for p in patterns.map(|v| v.as_slice()).unwrap_or(&[]) {
        if matches(kind, p, target, vars)? {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v() -> Vars {
        Vars::from([("tmp".to_string(), "/t".to_string())])
    }

    #[test]
    fn path_patterns() {
        assert!(matches("fs.write", "{tmp}/**", "/t", &v()).unwrap());
        assert!(matches("fs.write", "{tmp}/**", "/t/a/b", &v()).unwrap());
        assert!(!matches("fs.write", "{tmp}/*", "/t/a/b", &v()).unwrap());
        assert!(matches("fs.write", "/a/?.txt", "/a/b.txt", &v()).unwrap());
        // "**" as a segment in the middle or at the start: any number of segments, none included
        assert!(matches("fs.write", "{tmp}/**/out.txt", "/t/out.txt", &v()).unwrap());
        assert!(matches("fs.write", "{tmp}/**/out.txt", "/t/a/b/out.txt", &v()).unwrap());
        assert!(!matches("fs.write", "{tmp}/**/out.txt", "/t/a/xout.txt", &v()).unwrap());
        assert!(matches("exec", "**/bin/tool", "bin/tool", &v()).unwrap());
        assert!(matches("exec", "**/bin/tool", "usr/local/bin/tool", &v()).unwrap());
        assert!(matches("exec", "node", "/usr/bin/node", &v()).unwrap());
        assert!(matches("net", "127.0.0.1:*", "127.0.0.1:80", &v()).unwrap());
        // brackets are themselves: an IPv6 target as strace's records write it
        assert!(matches("net", "[::1]:*", "[::1]:9", &v()).unwrap());
        assert!(!matches("net", "[::1]:*", "1:9", &v()).unwrap());
        assert!(matches("net", "unix:/run/*.sock", "unix:/run/a.sock", &v()).unwrap());
        // a unix: pattern: the socket must match it, and be a unix socket
        assert!(!matches("net", "unix:/run/*.sock", "unix:/other/a.sock", &v()).unwrap());
        assert!(!matches("net", "unix:/run/*.sock", "127.0.0.1:80", &v()).unwrap());
        assert!(expand("{nope}", &v()).is_err());
        // A pattern too long to compile is an error, not a failure of pawtrail, and the next pattern still works
        let e = matches("fs.write", &format!("/{}", "?".repeat(30000)), "/a", &v()).unwrap_err();
        assert!(e.contains("too long"), "{e}");
        assert!(matches("fs.write", "/a", "/a", &v()).unwrap());
    }
}
