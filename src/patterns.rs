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
    let chars: Vec<char> = p.chars().collect();
    let mut re = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '*' && chars.get(i + 1) == Some(&'*') {
            // "/**" at the end also matches the directory itself
            if re.ends_with('/') && i + 2 == chars.len() {
                re.pop();
                re.push_str("(?:/.*)?");
            } else {
                re.push_str(".*");
            }
            i += 1;
        } else if c == '*' {
            re.push_str("[^/]*");
        } else if c == '?' {
            re.push_str("[^/]");
        } else {
            re.push_str(&escape(c));
        }
        i += 1;
    }
    format!("^{re}$")
}

fn loose_regex(p: &str) -> String {
    let parts: Vec<String> = p.split('*').map(|s| s.chars().map(escape).collect::<String>()).collect();
    format!("^{}$", parts.join(".*"))
}

/// Compiled regexes, by source (the same few patterns are matched against many targets)
fn compiled(src: String) -> Regex {
    static CACHE: OnceLock<Mutex<HashMap<String, Regex>>> = OnceLock::new();
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
    cache.entry(src.clone()).or_insert_with(|| Regex::new(&src).expect("pattern regex")).clone()
}

pub fn matches(kind: &str, pattern: &str, target: &str, vars: &Vars) -> Result<bool, String> {
    let p = expand(pattern.trim(), vars)?;
    if kind == "net" {
        return Ok(if let Some(rest) = p.strip_prefix("unix:") {
            target.starts_with("unix:") && compiled(path_regex(rest)).is_match(&target[5..])
        } else {
            compiled(loose_regex(&p)).is_match(target)
        });
    }
    if kind == "exec" && !p.contains('/') {
        let base = &target[target.rfind('/').map_or(0, |i| i + 1)..];
        return Ok(compiled(loose_regex(&p)).is_match(base));
    }
    Ok(compiled(path_regex(&p)).is_match(target))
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
        assert!(matches("exec", "node", "/usr/bin/node", &v()).unwrap());
        assert!(matches("net", "127.0.0.1:*", "127.0.0.1:80", &v()).unwrap());
        assert!(matches("net", "unix:/run/*.sock", "unix:/run/a.sock", &v()).unwrap());
        assert!(expand("{nope}", &v()).is_err());
    }
}
