//! Parsing V8 stack traces into frames and classifying them.

use crate::util::percent_decode;
use regex::Regex;
use std::sync::OnceLock;

#[derive(Clone, Debug)]
pub struct Frame {
    /// Absolute file path, or `node:...` for runtime internals
    pub file: String,
    pub line: i64,
}

fn frame_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*at (?:(async) )?(?:(.*?) \()?(.+?):(\d+):(\d+)\)?$").unwrap())
}

pub fn parse_stack(stack: &str) -> Vec<Frame> {
    let mut out = vec![];
    for line in stack.split('\n') {
        let Some(m) = frame_re().captures(line) else { continue };
        let mut file = m[3].to_string();
        if let Some(rest) = file.strip_prefix("file://") {
            // new URL(file).pathname, decoded
            let path = rest.split(['?', '#']).next().unwrap_or(rest);
            let path = path.find('/').map_or("/", |i| &path[i..]);
            match percent_decode(path) {
                Some(p) => file = p,
                None => continue,
            }
        }
        out.push(Frame { file, line: m[4].parse().unwrap_or(0) });
    }
    out
}

pub fn is_internal(file: &str) -> bool {
    file.starts_with("node:") || !file.starts_with('/')
}

/// The package a file belongs to (`undici`, `@resvg/resvg-js`), or None for code outside node_modules
pub fn package_of(file: &str) -> Option<String> {
    let i = file.rfind("/node_modules/")?;
    let rest: Vec<&str> = file[i + "/node_modules/".len()..].split('/').collect();
    Some(if rest[0].starts_with('@') { format!("{}/{}", rest[0], rest.get(1).unwrap_or(&"")) } else { rest[0].to_string() })
}
