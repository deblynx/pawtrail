//! pawtrail.json: what to lint, how to run the tests, what the test code may do, and how targets are generalized for the
//! snapshot (what the tool itself does is in pawtrail.snap: see snapshot.rs).

use crate::patterns::{is_kind, KINDS};
use crate::util;
use anyhow::{anyhow, bail, Result};
use serde_json::{Map, Value};
use std::collections::HashMap;

pub type Allow = HashMap<String, Vec<String>>;

#[derive(Default, Clone)]
pub struct Policy {
    pub tests: Allow,
}

#[derive(Default, Clone, Copy)]
pub struct CoverageMin {
    pub lines: Option<f64>,
    pub functions: Option<f64>,
    pub branches: Option<f64>,
}

#[derive(Clone)]
pub struct Config {
    pub root: String,
    pub sources: Vec<String>,
    pub tests: Vec<String>,
    pub command: Vec<String>,
    /// In the order of pawtrail.json
    pub env: Vec<(String, String)>,
    pub writable: Vec<String>,
    pub vars: Vec<(String, String)>,
    pub allow: Policy,
    pub ignore: Allow,
    pub coverage: CoverageMin,
    /// `snapshot.generalize`: the tool's rules for its targets, applied after the built-in ones
    pub generalize: crate::snapshot::Rules,
}

pub const CONFIG_FILE: &str = "pawtrail.json";

fn strings(v: Option<&Value>, what: &str) -> Result<Vec<String>> {
    let Some(v) = v else { return Ok(vec![]) };
    let bad = || anyhow!("{CONFIG_FILE}: {what} must be an array of strings");
    v.as_array().ok_or_else(bad)?.iter().map(|x| x.as_str().map(String::from).ok_or_else(bad)).collect()
}

fn object<'a>(v: Option<&'a Value>, what: &str) -> Result<Option<&'a Map<String, Value>>> {
    match v {
        None => Ok(None),
        Some(Value::Object(m)) => Ok(Some(m)),
        Some(_) => bail!("{CONFIG_FILE}: {what} must be an object"),
    }
}

fn allow(v: Option<&Value>, what: &str) -> Result<Allow> {
    let mut out = Allow::new();
    for (k, p) in object(v, what)?.into_iter().flatten() {
        if !is_kind(k) {
            bail!("{CONFIG_FILE}: {what}: unknown kind \"{k}\" (one of {})", KINDS.join(", "));
        }
        out.insert(k.clone(), strings(Some(p), &format!("{what}.{k}"))?);
    }
    Ok(out)
}

fn string_map(v: Option<&Value>, what: &str) -> Result<Vec<(String, String)>> {
    let mut out = vec![];
    for (k, x) in object(v, what)?.into_iter().flatten() {
        let s = x.as_str().ok_or_else(|| anyhow!("{CONFIG_FILE}: {what}.{k} must be a string"))?;
        out.push((k.clone(), s.to_string()));
    }
    Ok(out)
}

fn coverage_of(v: Option<&Value>) -> Result<CoverageMin> {
    let mut out = CoverageMin::default();
    let Some(v) = v else { return Ok(out) };
    let bad = || anyhow!("{CONFIG_FILE}: coverage must be {{ \"lines\"?, \"functions\"?, \"branches\"? }} with percents 0-100");
    let m = v.as_object().ok_or_else(bad)?;
    for (k, n) in m {
        let n = n.as_f64().filter(|n| (0.0..=100.0).contains(n)).ok_or_else(bad)?;
        match k.as_str() {
            "lines" => out.lines = Some(n),
            "functions" => out.functions = Some(n),
            "branches" => out.branches = Some(n),
            _ => return Err(bad()),
        }
    }
    Ok(out)
}

/// `snapshot`: `{ "generalize": [[regex, replacement], ...] }`
fn generalize_of(v: Option<&Value>) -> Result<crate::snapshot::Rules> {
    let mut out = vec![];
    let Some(m) = object(v, "snapshot")? else { return Ok(out) };
    for k in m.keys() {
        if k != "generalize" {
            bail!("{CONFIG_FILE}: unknown field \"snapshot.{k}\"");
        }
    }
    let bad = || anyhow!("{CONFIG_FILE}: snapshot.generalize must be a list of [regex, replacement]");
    for rule in m.get("generalize").map(|g| g.as_array().ok_or_else(bad)).transpose()?.into_iter().flatten() {
        let pair = rule.as_array().filter(|p| p.len() == 2).ok_or_else(bad)?;
        let (Some(re), Some(to)) = (pair[0].as_str(), pair[1].as_str()) else { return Err(bad()) };
        let re = regex::Regex::new(re).map_err(|e| anyhow!("{CONFIG_FILE}: snapshot.generalize: {e}"))?;
        out.push((re, to.to_string()));
    }
    Ok(out)
}

pub fn load_config(dir: &str) -> Result<Config> {
    let root = util::resolve(&[dir]);
    let file = util::join(&[&root, CONFIG_FILE]);
    let text = std::fs::read_to_string(&file).map_err(|e| anyhow!("{file}: {e}"))?;
    let raw: Value = serde_json::from_str(&text).map_err(|e| anyhow!("{file}: {e}"))?;
    let raw = raw.as_object().ok_or_else(|| anyhow!("{CONFIG_FILE}: must be an object"))?;
    const KNOWN: [&str; 11] = ["$comment", "sources", "tests", "command", "env", "writable", "vars", "allow", "ignore", "coverage", "snapshot"];
    for k in raw.keys() {
        if !KNOWN.contains(&k.as_str()) {
            bail!("{CONFIG_FILE}: unknown field \"{k}\"");
        }
    }
    let a = object(raw.get("allow"), "allow")?;
    let empty = Map::new();
    let a = a.unwrap_or(&empty);
    for k in a.keys() {
        if ["runtime", "unhooked", "dependencies"].contains(&k.as_str()) {
            bail!(
                "{CONFIG_FILE}: allow.{k} is now part of the snapshot ({}): remove it, run the tests, then `pawtrail accept --all` (docs/snapshots.md)",
                crate::snapshot::SNAPSHOT_FILE
            );
        }
        if k != "tests" {
            bail!("{CONFIG_FILE}: unknown field \"allow.{k}\"");
        }
    }
    let command = strings(raw.get("command"), "command")?;
    if command.is_empty() {
        bail!("{CONFIG_FILE}: command is required");
    }
    Ok(Config {
        sources: strings(raw.get("sources"), "sources")?,
        tests: strings(raw.get("tests"), "tests")?,
        command,
        env: string_map(raw.get("env"), "env")?,
        writable: strings(raw.get("writable"), "writable")?,
        vars: string_map(raw.get("vars"), "vars")?,
        allow: Policy { tests: allow(a.get("tests"), "allow.tests")? },
        generalize: generalize_of(raw.get("snapshot"))?,
        ignore: allow(raw.get("ignore"), "ignore")?,
        coverage: coverage_of(raw.get("coverage"))?,
        root,
    })
}
