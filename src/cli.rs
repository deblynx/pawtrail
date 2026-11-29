//! The command line: pawtrail <lint|run|verify> [dir] [--out <dir>] [--report <dir>] [--lang <en|ja>]

use crate::lang::Lang;
use crate::{classify, config, coverage, lint, patterns, report, run, util, verify};
use anyhow::{bail, Result};
use std::collections::HashMap;

const USAGE: &str = "usage: pawtrail <lint|run|verify> [dir] [--out <dir>] [--report <dir>] [--lang <en|ja>]

  lint    check the pawtrail annotations of the sources (no sandbox)
  run     lint, run the tests in the sandbox while recording, then verify
  verify  verify the records of an earlier run again

dir is the directory with pawtrail.json (default: the current directory).
--out is where the records and the report go (default: <dir>/.pawtrail).
--report writes the report files there instead of --out.
--lang is the language of the reports and of this output: en (the default) or ja.
  PAWTRAIL_LANG sets it too; --lang wins.
lint --json prints the sinks, annotations and problems as JSON.";

/// The language: --lang, else PAWTRAIL_LANG, else English
fn choose_lang(arg: Option<&str>) -> Result<Lang> {
    let env = std::env::var("PAWTRAIL_LANG").ok().filter(|v| !v.is_empty());
    match arg.map(|a| (a, "--lang")).or(env.as_deref().map(|e| (e, "PAWTRAIL_LANG"))) {
        None => Ok(Lang::En),
        Some((v, from)) => match Lang::parse(v) {
            Some(l) => Ok(l),
            None => bail!("{from}: unknown language {v} (en or ja)\n\n{USAGE}"),
        },
    }
}

fn print_lint(r: &lint::LintResult, root: &str) {
    for i in &r.issues {
        println!("{}:{}: {}", util::relative(root, &i.file), i.line, i.message);
    }
    println!("lint: {} file(s), {} sink(s), {} annotation(s), {} problem(s)", r.files.len(), r.sinks.len(), r.annotations.len(), r.issues.len());
}

/// Annotations may only use the built-in variables and the ones defined in pawtrail.json
fn check_variables(l: &mut lint::LintResult, vars: &patterns::Vars) {
    for a in &l.annotations {
        for pat in &a.patterns {
            if let Err(e) = patterns::expand(pat, vars) {
                l.issues.push(lint::Issue { file: a.file.clone(), line: a.line, message: format!("pawtrail: {e} (define it in pawtrail.json \"vars\")") });
            }
        }
    }
}

fn write(path: &str, text: &str) -> Result<()> {
    // pawtrail: fs.write ** -- the records and the reports, in the directories given with --out and --report
    std::fs::write(path, text).map_err(|e| anyhow::anyhow!("{path}: {e}"))
}

fn main_inner(argv: Vec<String>) -> Result<i32> {
    // The recording self-check, run by run in the sandbox (not for people)
    if argv.first().map(String::as_str) == Some("__probe") {
        return Ok(run::probe(argv.get(1).map(String::as_str) == Some("node")));
    }
    let Some(cmd) = argv.first().cloned() else {
        println!("{USAGE}");
        return Ok(2);
    };
    if cmd == "-h" || cmd == "--help" {
        println!("{USAGE}");
        return Ok(0);
    }
    let mut dir = ".".to_string();
    let mut out: Option<String> = None;
    let mut report_dir: Option<String> = None;
    let mut json = false;
    let mut lang_arg: Option<String> = None;
    let mut rest: Vec<String> = vec![];
    let mut i = 1;
    while i < argv.len() {
        let a = &argv[i];
        if a == "--out" || a == "--report" {
            // A missing value must not become "" (the current directory, which run would clear)
            let Some(v) = argv.get(i + 1).filter(|v| !v.is_empty() && !v.starts_with('-')).cloned() else {
                bail!("{a} needs a directory\n\n{USAGE}");
            };
            if a == "--out" {
                out = Some(v);
            } else {
                report_dir = Some(v);
            }
            i += 1;
        } else if a == "--lang" {
            let Some(v) = argv.get(i + 1).cloned() else {
                bail!("--lang needs en or ja\n\n{USAGE}");
            };
            lang_arg = Some(v);
            i += 1;
        } else if a == "--json" {
            json = true;
        } else if a.starts_with('-') {
            bail!("unknown option {a}\n\n{USAGE}");
        } else {
            rest.push(a.clone());
            dir = a.clone();
        }
        i += 1;
    }
    if !["lint", "run", "verify"].contains(&cmd.as_str()) {
        bail!("unknown command {cmd}\n\n{USAGE}");
    }
    let lang = choose_lang(lang_arg.as_deref())?;
    let config = config::load_config(&dir)?;
    let out_dir = verify::canon(&util::resolve(&[out.as_deref().unwrap_or(&util::join(&[&config.root, ".pawtrail"]))]));
    let mut p = run::run_paths(&out_dir);
    if cmd == "run" {
        p = run::prepare_run(p, &config)?;
    }
    let vars = verify::default_vars(&config, &p.tmp, &p.coverage)?;
    let mut l = lint::lint(&config.root, &config.sources)?;
    check_variables(&mut l, &vars.map);
    if json {
        println!("{}", serde_json::to_string_pretty(&l)?);
        return Ok(if l.issues.is_empty() { 0 } else { 1 });
    }
    print_lint(&l, &config.root);
    if cmd == "lint" {
        return Ok(if l.issues.is_empty() { 0 } else { 1 });
    }

    let exit_file = util::join(&[&p.out, "exit-code"]);
    // A tool with JavaScript sources: the probe also checks Node with the JS hook
    let with_node = l.files.iter().any(|f| !f.ends_with(".rs"));
    if cmd == "run" {
        run::run_probe(&config, &p, &vars.map, with_node)?;
    }
    let exit_code: Option<i64> = if cmd == "run" {
        let code = run::run_sandboxed(&config, &p, &vars.map, l.files.iter().any(|f| f.ends_with(".rs")))?;
        write(&exit_file, &code.to_string())?;
        Some(code)
    } else {
        std::fs::read_to_string(&exit_file).ok().and_then(|s| util::js_trim(&s).parse().ok())
    };
    let strace = verify::read_strace(&p.strace, &config.root);
    // Without these records nothing was audited: no finding is not a pass
    let mut missing = vec![];
    if exit_code.is_none() {
        missing.push(format!("{exit_file}: missing or not a number (the exit code of the tests)"));
    }
    match &strace {
        None => missing.push(format!("{}: missing", p.strace)),
        Some(s) if !s.started => missing.push(format!("{}: the tests' command never started", p.strace)),
        Some(_) => {}
    }
    // The recording self-check of the run (records made by hand, or by an earlier version, have none)
    if util::exists(&run::probe_paths(&p).out) {
        let lacking = run::check_probe(&p, &config.root, with_node);
        if !lacking.is_empty() {
            missing.push(format!("the recording self-check did not see: {}", lacking.join(", ")));
        }
    }
    // V8 coverage of the JavaScript and TypeScript sources, when a Node process ran (Rust coverage is not measured yet)
    let js_files: Vec<String> = l.files.iter().filter(|f| !f.ends_with(".rs")).cloned().collect();
    let node_ran = std::fs::read_dir(&p.coverage).is_ok_and(|mut d| d.next().is_some());
    let mut coverage = (node_ran && !js_files.is_empty()).then(|| coverage::collect_coverage(&p.coverage, &js_files));
    if let Some(cov) = coverage.as_mut() {
        let texts: HashMap<String, String> = l.files.iter().map(|f| (f.clone(), std::fs::read_to_string(f).unwrap_or_default())).collect();
        classify::classify(cov, &l, &texts);
    }
    let rep = util::resolve(&[report_dir.as_deref().unwrap_or(&p.out)]);
    // pawtrail: fs.write ** -- the directory given with --report
    std::fs::create_dir_all(&rep)?;
    let own: Vec<String> = vec![
        p.hook.clone(),
        p.strace.clone(),
        p.coverage.clone(),
        util::join(&[&p.out, "tmpdir"]),
        util::join(&[&p.out, "exit-code"]),
        util::join(&[&p.out, "report.md"]),
        util::join(&[&p.out, "report.json"]),
        util::join(&[&p.out, "report.html"]),
        util::join(&[&p.out, "comment.md"]),
        util::join(&[&p.out, run::OUT_MARK]),
    ];
    let v = verify::verify(&verify::VerifyInput {
        config: &config,
        lint: &l,
        hook: verify::read_hook_logs(&p.hook)?,
        strace,
        vars: &vars,
        own_paths: own,
        exit_code,
        coverage: coverage.as_deref(),
        missing,
        symbolize: None,
    })?;
    let cov = coverage.as_deref();
    let md = report::markdown(&v.findings, &v.summary, &v.captures, cov, Some(&l), &config.root, lang);
    write(&util::join(&[&rep, "report.md"]), &md)?;
    let rel_cov: Option<Vec<coverage::FileCoverage>> =
        coverage.as_ref().map(|c| c.iter().map(|f| coverage::FileCoverage { file: util::relative(&config.root, &f.file), ..f.clone() }).collect());
    let report_json = serde_json::json!({ "summary": v.summary, "findings": v.findings, "captures": v.captures, "coverage": rel_cov });
    let mut report_json = report_json;
    if rel_cov.is_none() {
        report_json.as_object_mut().unwrap().remove("coverage");
    }
    write(&util::join(&[&rep, "report.json"]), &(serde_json::to_string_pretty(&report_json)? + "\n"))?;
    let comment = report::comment_markdown(&util::basename(&config.root), &config.root, &v.summary, &v.findings, &v.captures, cov, lang);
    write(&util::join(&[&rep, "comment.md"]), &comment)?;
    let data = report::html_data(&config.root, &v.summary, &v.findings, &v.captures, cov, &l, &report::iso_time(std::time::SystemTime::now()), lang);
    write(&util::join(&[&rep, "report.html"]), &report::render_html(&data))?;
    println!(
        "\n{}\nreport: {} (also report.md, report.json)",
        report::markdown(&v.findings, &v.summary, &[], None, None, "", lang),
        util::join(&[&rep, "report.html"])
    );
    // When the coverage is below the minimum, say where (the CI log is often all one has)
    if let Some(cov) = cov {
        if v.findings.iter().any(|f| f.rule == "coverage-below") {
            println!("{}", lang.pick("Not covered:", "通らなかったところ:"));
            for c in cov {
                let name = util::relative(&config.root, &c.file);
                if !c.uncovered.is_empty() {
                    println!("  {name}: lines {}", coverage::line_ranges(&c.uncovered, 1000, lang));
                }
                for m in &c.missed {
                    println!("  {name}:{}:{}: {}{}: {}", m.line, m.col, m.kind, m.name.as_ref().map(|n| format!(" {n}")).unwrap_or_default(), m.code);
                }
            }
        }
    }
    Ok(if !l.issues.is_empty() || v.findings.iter().any(|f| f.fail) { 1 } else { 0 })
}

/// Runs the command line; returns the exit code (0 passed, 1 problems or failures, 2 errors)
pub fn run(argv: Vec<String>) -> i32 {
    match main_inner(argv) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("pawtrail: {e}");
            2
        }
    }
}
