//! Helpers that behave like the Node.js functions the reports were first written with (path.*, Number#toFixed, String#trim,
//! string comparison), so both implementations write the same reports.

use std::cmp::Ordering;

/// path.normalize (POSIX)
pub fn normalize(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let abs = p.starts_with('/');
    let trailing = p.ends_with('/');
    let mut out: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if !out.is_empty() && *out.last().unwrap() != ".." {
                    out.pop();
                } else if !abs {
                    out.push("..");
                }
            }
            s => out.push(s),
        }
    }
    let mut s = out.join("/");
    if s.is_empty() && !abs {
        s = ".".into();
    }
    if !s.is_empty() && trailing {
        s.push('/');
    }
    if abs {
        format!("/{s}")
    } else {
        s
    }
}

/// path.join (POSIX)
pub fn join(parts: &[&str]) -> String {
    let joined: Vec<&str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
    if joined.is_empty() {
        return ".".into();
    }
    normalize(&joined.join("/"))
}

pub fn cwd() -> String {
    std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| "/".into())
}

/// path.resolve (POSIX)
pub fn resolve(parts: &[&str]) -> String {
    let mut acc = String::new();
    for p in parts.iter().rev() {
        if p.is_empty() {
            continue;
        }
        acc = if acc.is_empty() { (*p).to_string() } else { format!("{p}/{acc}") };
        if p.starts_with('/') {
            break;
        }
    }
    if !acc.starts_with('/') {
        acc = if acc.is_empty() { cwd() } else { format!("{}/{acc}", cwd()) };
    }
    let n = normalize(&acc);
    if n.len() > 1 && n.ends_with('/') {
        n[..n.len() - 1].to_string()
    } else {
        n
    }
}

/// path.relative (POSIX)
pub fn relative(from: &str, to: &str) -> String {
    let from = resolve(&[from]);
    let to = resolve(&[to]);
    if from == to {
        return String::new();
    }
    let f: Vec<&str> = from.split('/').filter(|s| !s.is_empty()).collect();
    let t: Vec<&str> = to.split('/').filter(|s| !s.is_empty()).collect();
    let mut i = 0;
    while i < f.len() && i < t.len() && f[i] == t[i] {
        i += 1;
    }
    let mut out: Vec<&str> = vec![".."; f.len() - i];
    out.extend_from_slice(&t[i..]);
    out.join("/")
}

/// path.dirname (POSIX)
pub fn dirname(p: &str) -> String {
    // Node's algorithm: from the end, the first slash after a character that is not one; only that slash is cut, so a
    // doubled slash before the last segment keeps one ("a/b//c" -> "a/b/"), and "//a" gives "//"
    let b = p.as_bytes();
    if b.is_empty() {
        return ".".into();
    }
    let has_root = b[0] == b'/';
    let mut end = None;
    let mut matched_slash = true;
    for i in (1..b.len()).rev() {
        if b[i] == b'/' {
            if !matched_slash {
                end = Some(i);
                break;
            }
        } else {
            matched_slash = false;
        }
    }
    match end {
        None => (if has_root { "/" } else { "." }).into(),
        Some(1) if has_root => "//".into(),
        Some(i) => p[..i].to_string(),
    }
}

/// path.basename (POSIX)
pub fn basename(p: &str) -> String {
    let trimmed = p.trim_end_matches('/');
    match trimmed.rfind('/') {
        None => trimmed.to_string(),
        Some(i) => trimmed[i + 1..].to_string(),
    }
}

/// Number#toFixed(1) (ties round up, as in JavaScript)
pub fn to_fixed1(x: f64) -> String {
    let s = format!("{:.40}", x.abs());
    let (int, frac) = s.split_once('.').unwrap();
    let d1 = frac.as_bytes()[0] - b'0';
    let d2 = frac.as_bytes()[1] - b'0';
    let mut tenths: u128 = int.parse::<u128>().unwrap() * 10 + d1 as u128;
    if d2 >= 5 {
        tenths += 1;
    }
    let sign = if x < 0.0 && tenths != 0 { "-" } else { "" };
    format!("{sign}{}.{}", tenths / 10, tenths % 10)
}

/// The characters of JavaScript's \s and String#trim
pub fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

/// String#trim
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// JavaScript's string order (UTF-16 code units)
pub fn js_cmp(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// Decodes %XX escapes (decodeURIComponent); None when malformed
pub fn percent_decode(s: &str) -> Option<String> {
    // (an iterator, not an index: a loop that cannot fail to advance)
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.bytes();
    while let Some(c) = bytes.next() {
        if c == b'%' {
            let h = [bytes.next()?, bytes.next()?];
            out.push(u8::from_str_radix(std::str::from_utf8(&h).ok()?, 16).ok()?);
        } else {
            out.push(c);
        }
    }
    String::from_utf8(out).ok()
}

/// url.fileURLToPath for file:///absolute URLs
pub fn file_url_to_path(url: &str) -> Option<String> {
    let rest = url.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let path = rest.split(['?', '#']).next().unwrap_or(rest);
    if path.contains("%2F") || path.contains("%2f") {
        return None;
    }
    percent_decode(path)
}

pub fn home_dir() -> String {
    std::env::var("HOME").ok().filter(|h| !h.is_empty()).unwrap_or_else(|| "/".into())
}

/// os.tmpdir()
pub fn tmp_dir() -> String {
    let t = std::env::var("TMPDIR").ok().filter(|t| !t.is_empty()).unwrap_or_else(|| "/tmp".into());
    if t.len() > 1 && t.ends_with('/') {
        t[..t.len() - 1].to_string()
    } else {
        t
    }
}

pub fn exists(p: &str) -> bool {
    std::fs::metadata(p).is_ok()
}

/// fs.realpathSync
pub fn realpath(p: &str) -> Option<String> {
    std::fs::canonicalize(p).ok().map(|p| p.to_string_lossy().into_owned())
}

/// The names of options and fields whose value is a secret (the end of the name: `--db-password`, `GITHUB_TOKEN`)
macro_rules! secret_names {
    () => {
        "(?:token|secret|password|passwd|pass|apikey|api_key|api-key|key|auth|credential)"
    };
}

/// A quoted part of a shell word, or an escaped character: 'single' (no escapes), "double" (with escapes), \x. An
/// unterminated quote runs to the end
macro_rules! quoted {
    () => {
        r#"'[^']*(?:'|$)|"(?:[^"\\]|\\.)*(?:"|$)|\\."#
    };
}

/// An argument list (argv): the value after a secret option (`--password VALUE`) is masked too, then each argument as in
/// [`redact`]. The same rule as the JS hook's scrubArgs()
pub fn redact_argv(args: &[String]) -> Vec<String> {
    use std::sync::OnceLock;
    static FLAG: OnceLock<regex::Regex> = OnceLock::new();
    let flag = FLAG.get_or_init(|| regex::Regex::new(concat!(r"(?i)^-{1,2}[A-Za-z0-9_.-]*", secret_names!(), "s?$")).unwrap());
    // The value after a secret option, whatever it starts with (a secret may start with "-"); a value is not an option
    let mut out = Vec::with_capacity(args.len());
    let mut value_next = false;
    for a in args {
        if value_next {
            out.push("<secret>".to_string());
            value_next = false;
        } else {
            out.push(redact(a));
            value_next = flag.is_match(a);
        }
    }
    out
}

/// Masks secrets written into a string (a command line, a URL, a call's arguments): private keys, tokens of well-known
/// services, `Bearer <token>`, `name=value` and `name: value` where the name says token, secret, password, key, auth or
/// credential, and the password of a URL. The same rules as the JS hook's scrub(), so the hook's records and strace's agree.
pub fn redact(text: &str) -> String {
    use std::sync::OnceLock;
    static RULES: OnceLock<Vec<(regex::Regex, &'static str)>> = OnceLock::new();
    let rules = RULES.get_or_init(|| {
        [
            (r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(-----END [A-Z ]*PRIVATE KEY-----|$)", "<private key>"),
            (
                r"\b(gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|sk-[A-Za-z0-9_-]{20,}|xox[abprs]-[A-Za-z0-9-]{10,}|AKIA[0-9A-Z]{16}|AIza[0-9A-Za-z_-]{30,}|glpat-[A-Za-z0-9_-]{20,})\b",
                "<secret>",
            ),
            (r"(?i)\b(Bearer|Basic|Token)\s+[A-Za-z0-9._~+/=-]{8,}", "$1 <secret>"),
            // name=value: the whole value, quoted parts included (`--password='a b'`), up to & or ; in a URL's query
            (
                concat!(r"(?i)([?&;\s-]|^)([A-Za-z0-9_-]*?", secret_names!(), r"s?)([=:])(?:", quoted!(), r"|[^\s&;'\x22\\])+"),
                "$1$2$3<secret>",
            ),
            (r"(//[^/\s:@]+):[^/\s@]+@", "$1:<secret>@"),
            // `--password VALUE` written in one string (a shell command): the whole word as the shell reads it, quotes and
            // escapes included (`--password 'a b'`, `--password a\ b`)
            (
                concat!(r"(?i)((?:^|\s)-{1,2}[A-Za-z0-9_.-]*", secret_names!(), r"s?)\s+(?:", quoted!(), r"|[^\s'\x22\\])+"),
                "$1 <secret>",
            ),
        ]
        .into_iter()
        .map(|(re, to)| (regex::Regex::new(re).unwrap(), to))
        .collect()
    });
    let mut out = text.to_string();
    for (re, to) in rules {
        if re.is_match(&out) {
            out = re.replace_all(&out, *to).into_owned();
        }
    }
    out
}

/// Masks secrets in arguments as strace prints them (`"sh", "-c", "tool --password 'a b'"`): each string is decoded,
/// masked like [`redact`] and quoted again, then an option and its value as two strings (`"--password", "VALUE"`). A
/// string that does not end (the text was cut) is left out from where it starts: what was cut off cannot be checked
pub fn redact_strace(text: &str) -> String {
    use std::sync::OnceLock;
    static PAIR: OnceLock<regex::Regex> = OnceLock::new();
    let pair = PAIR.get_or_init(|| regex::Regex::new(concat!(r#"(?i)("-{1,2}[A-Za-z0-9_.-]*"#, secret_names!(), r#"s?",\s*)"(?:[^"\\]|\\.)*""#)).unwrap());
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('"') {
        out.push_str(&rest[..open]);
        let body = &rest[open + 1..];
        // The closing quote: the first one not escaped
        let mut end = None;
        let mut chars = body.char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '\\' => {
                    chars.next();
                }
                '"' => {
                    end = Some(i);
                    break;
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            out.push_str("\"<…>");
            return pair.replace_all(&out, r#"$1"<secret>""#).into_owned();
        };
        let raw = &body[..end];
        let plain = crate::strace::cstring(raw);
        let masked = redact(&plain);
        if masked == plain {
            out.push('"');
            out.push_str(raw);
            out.push('"');
        } else {
            out.push('"');
            for ch in masked.chars() {
                match ch {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\t' => out.push_str("\\t"),
                    c if (c as u32) < 0x20 => out.push_str(&format!("\\x{:02x}", c as u32)),
                    c => out.push(c),
                }
            }
            out.push('"');
        }
        rest = &body[end + 1..];
    }
    out.push_str(rest);
    pair.replace_all(&out, r#"$1"<secret>""#).into_owned()
}

/// Masks secrets in a JSON value of call arguments (the JS hook's): every string like [`redact`], every list of strings
/// like [`redact_argv`], and the value of every field named like a secret or data (`password`, `input`, `apiToken`) as the
/// hook does: `<N characters>` for a string, `<name>` for anything else. What the hook masked already is kept.
pub fn redact_value(v: &serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    use std::sync::OnceLock;
    // assets/hook.mjs, SECRET_KEY
    static KEY: OnceLock<regex::Regex> = OnceLock::new();
    let key = KEY.get_or_init(|| {
        regex::Regex::new(
            r"(?i)^(input|body|data|auth|password|passwd|passphrase|secret|token|cookie|credentials?|key|cert|pfx|ca|crl|psk.*|.*(secret|token|password|apikey|api_key|privatekey|private_key))$",
        )
        .unwrap()
    });
    let masked = |s: &str| s.starts_with('<') && s.ends_with('>');
    match v {
        Value::String(s) => Value::String(redact(s)),
        Value::Array(a) if !a.is_empty() && a.iter().all(|x| x.is_string()) => {
            let list: Vec<String> = a.iter().filter_map(|x| x.as_str().map(String::from)).collect();
            Value::Array(redact_argv(&list).into_iter().map(Value::String).collect())
        }
        Value::Array(a) => Value::Array(a.iter().map(redact_value).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| {
                    // (a value the hook masked already is kept as it is, under a secret's name only: elsewhere every
                    // string is masked like any other)
                    let x = match x {
                        Value::Null => Value::Null,
                        Value::String(s) if key.is_match(k) && masked(s) => x.clone(),
                        Value::String(s) if key.is_match(k) => Value::String(format!("<{} characters>", s.encode_utf16().count())),
                        _ if key.is_match(k) => Value::String(format!("<{k}>")),
                        _ => redact_value(x),
                    };
                    (k.clone(), x)
                })
                .collect(),
        ),
        x => x.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_like_node() {
        assert_eq!(join(&["/a/b", "../c", "d/"]), "/a/c/d/");
        assert_eq!(join(&["a", ""]), "a");
        assert_eq!(relative("/a/b/c", "/a/d"), "../../d");
        assert_eq!(relative("/a", "/a/b/c"), "b/c");
        assert_eq!(relative("/a", "/a"), "");
        assert_eq!(dirname("/a/b/"), "/a");
        assert_eq!(dirname("/a"), "/");
        assert_eq!(dirname("a"), ".");
        assert_eq!(basename("/a/b/"), "b");
        assert_eq!(resolve(&["/a", "b", "../c"]), "/a/c");
    }

    #[test]
    fn to_fixed_like_js() {
        assert_eq!(to_fixed1(0.25), "0.3");
        assert_eq!(to_fixed1(12.25), "12.3");
        assert_eq!(to_fixed1(99.94999), "99.9");
        assert_eq!(to_fixed1(99.95), "100.0"); // 99.95 is above 99.95 in binary
        assert_eq!(to_fixed1(100.0), "100.0");
        assert_eq!(to_fixed1(1.0 / 3.0 * 100.0), "33.3");
    }
}
