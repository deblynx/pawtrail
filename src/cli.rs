//! The command line: pawtrail <lint|run|verify|review|accept|prune|snapshot import> [dir] [options]

use crate::lang::Lang;
use crate::manifest::{self, Manifest, RunFacts};
use crate::snapshot::{fingerprint, Entry, Snapshot, SNAPSHOT_FILE};
use crate::{classify, config, coverage, lint, patterns, report, run, util, verify};
use anyhow::{anyhow, bail, Result};
use serde_json::Value;
use std::collections::HashMap;

const USAGE: &str = "usage: pawtrail <command> [dir] [options]

  lint             list the external operation calls in the sources (no sandbox)
  run              run the tests in the sandbox while recording, then verify
                     --manifest <file>  then compare the result with that manifest's (a run of the same inputs)
  verify           compare the records of the last run with the snapshot (pawtrail.snap); write the reports
                     --manifest <file>  then check the records, the inputs and the result against that manifest
  review           list the differences the last verify found, numbered
  accept <n>...    add the numbered new operations to the snapshot, then verify again
                     --all             every new operation (a tool's first snapshot)
                     --as <pattern>    the entry's target pattern, instead of the one made from the targets seen
                     --reason <text>   why the tool does it (kept in the entry)
  prune <n>...     remove the numbered unused entries from the snapshot, then verify again (--all: every one)
  snapshot import  carry the reasons of `// pawtrail:` annotations to the snapshot's entries (once, when moving
                   from annotations to a snapshot; see docs/snapshots.md)

dir is the directory with pawtrail.json (default: the current directory).
--out is where the records and the report go (default: <dir>/.pawtrail).
--report writes the report files there instead of --out.
--lang is the language of the reports and of this output: en (the default) or ja.
  PAWTRAIL_LANG sets it too; --lang wins.
With --manifest, the exit code says whether the result is reproduced (0) or not (1), whatever the verdict.
lint --json prints the external operation calls as JSON (--json is for lint only).
pawtrail --version prints the version.";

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

fn print_lint(r: &lint::LintResult, root: &str, lang: Lang) {
    for i in &r.issues {
        println!("{}:{}: {}", util::relative(root, &i.file), i.line, i.message);
    }
    println!("lint: {} file(s), {} external operation call(s), {} problem(s)", r.files.len(), r.sinks.len(), r.issues.len());
    if !r.annotations.is_empty() {
        println!(
            "{}",
            match lang {
                Lang::En => format!(
                    "lint: {} `// pawtrail:` annotation(s): no longer used; `pawtrail snapshot import` carries their reasons to {SNAPSHOT_FILE}, then remove them (docs/snapshots.md)",
                    r.annotations.len()
                ),
                Lang::Ja => format!(
                    "lint: `// pawtrail:` 注釈 {} 件: もう使いません。`pawtrail snapshot import` で理由を {SNAPSHOT_FILE} に移してから消してください(docs/snapshots.md)",
                    r.annotations.len()
                ),
            }
        );
    }
}

/// The snapshot file's text ("" when there is none yet)
fn snapshot_text(root: &str) -> Result<String> {
    let path = util::join(&[root, SNAPSHOT_FILE]);
    match std::fs::read_to_string(&path) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(anyhow!("{path}: {e}")),
    }
}

/// The findings of the last verify (report.json), checked to be about the snapshot as it is now
fn last_findings(report_dir: &str, snap_text: &str, lang: Lang) -> Result<Vec<Value>> {
    let path = util::join(&[report_dir, "report.json"]);
    let text = std::fs::read_to_string(&path).map_err(|e| anyhow!("{path}: {e} (run `pawtrail run` or `pawtrail verify` first)"))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| anyhow!("{path}: {e}"))?;
    if v.get("snapshot").and_then(Value::as_str) != Some(fingerprint(snap_text).as_str()) {
        bail!(
            "{}",
            lang.pick(
                "pawtrail.snap changed since the last verify: its numbers no longer apply (run `pawtrail verify` for new numbers)",
                "最後の verify のあとで pawtrail.snap が変わっています: その番号はもう使えません(`pawtrail verify` で番号を取り直してください)",
            )
        );
    }
    Ok(v.get("findings").and_then(Value::as_array).cloned().unwrap_or_default())
}

/// The records the last verify judged, by their hashes (None: a report without them)
fn last_records(report_dir: &str) -> Option<manifest::Files> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(util::join(&[report_dir, "report.json"])).ok()?).ok()?;
    serde_json::from_value(v.get("manifest")?.get("records")?.clone()).ok()
}

/// The findings with these numbers and this rule; every number must be one
fn numbered<'a>(findings: &'a [Value], numbers: &[usize], all: bool, rule: &str, lang: Lang) -> Result<Vec<&'a Value>> {
    let of_rule: Vec<&Value> = findings.iter().filter(|f| f["rule"] == rule).collect();
    if all {
        return Ok(of_rule);
    }
    if numbers.is_empty() {
        bail!("{}\n\n{USAGE}", lang.pick("give the numbers (or --all)", "番号(か --all)を指定してください"));
    }
    numbers
        .iter()
        .map(|&n| {
            of_rule.iter().copied().find(|f| f["number"].as_u64() == Some(n as u64)).ok_or_else(|| match (rule, lang) {
                ("new", Lang::En) => anyhow!("{n} is not a new operation of the last verify (`pawtrail review` lists them; prune removes unused entries)"),
                ("new", Lang::Ja) => anyhow!("{n} は最後の verify の新しい操作ではありません(`pawtrail review` で一覧。使われなかった項目は prune で消します)"),
                (_, Lang::En) => anyhow!("{n} is not an unused entry of the last verify (`pawtrail review` lists them; accept adds new operations)"),
                (_, Lang::Ja) => anyhow!("{n} は最後の verify の使われなかった項目ではありません(`pawtrail review` で一覧。新しい操作は accept で足します)"),
            })
        })
        .collect()
}

fn entry_of(f: &Value) -> Result<Entry> {
    serde_json::from_value(f["entry"].clone()).map_err(|e| anyhow!("report.json: an entry: {e}"))
}

/// `pawtrail review`: the differences of the last verify, grouped by site, with examples
fn review(findings: &[Value], lang: Lang) {
    let l = lang;
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    for (rule, title) in [
        ("new", l.pick("New operations (failures: no entry of pawtrail.snap explains them)", "新しい操作(失敗: pawtrail.snap のどの項目でも説明されない)")),
        (
            "not-seen",
            l.pick(
                "Unused entries (reported only: the tests did not reach them, or the tool no longer does this)",
                "使われなかった項目(報告のみ: テストがそこを通らなかったか、ツールがもうその操作をしなくなった)",
            ),
        ),
    ] {
        let list: Vec<&Value> = findings.iter().filter(|f| f["rule"] == rule).collect();
        if list.is_empty() {
            continue;
        }
        println!("{title}: {}", list.len());
        let mut last_site = String::new();
        for f in list {
            let e = &f["entry"];
            let site = s(&e["site"]);
            if site != last_site {
                let sig = f["signature"].as_str().map(|x| format!("    {x}")).unwrap_or_default();
                println!("\n  {site}{sig}");
                last_site = site;
            }
            let via = e["via"].as_str().map(|v| format!(" via {v}")).unwrap_or_default();
            let count = f["count"].as_u64().unwrap_or(0);
            let detail = f["detail"].as_str().map(|d| format!("  ({})", verify::detail_text(d, l))).unwrap_or_default();
            let times = if rule == "new" {
                match l {
                    Lang::En => format!("  ({count} time{})", if count == 1 { "" } else { "s" }),
                    Lang::Ja => format!("({count} 回)"),
                }
            } else {
                String::new()
            };
            println!("    [{}] {}{via} {}{times}{detail}", f["number"], s(&e["kind"]), s(&e["target"]));
            if rule == "new" {
                let targets: Vec<String> = f["targets"].as_array().into_iter().flatten().map(&s).collect();
                let tests: Vec<String> = f["tests"].as_array().into_iter().flatten().map(&s).collect();
                for t in targets {
                    println!("         {} {t}", l.pick("e.g.", "例"));
                }
                if !tests.is_empty() {
                    println!("         {} {}", l.pick("tests:", "テスト:"), tests.join(", "));
                }
                if let Some(at) = f["at"].as_str() {
                    println!("         {} {at}", l.pick("at", "場所"));
                }
            } else if let Some(r) = e["reason"].as_str() {
                println!("         {} {r}", l.pick("reason:", "理由:"));
            }
        }
        println!();
    }
    if !findings.iter().any(|f| f["rule"] == "new" || f["rule"] == "not-seen") {
        println!("{}", l.pick("No differences from the snapshot.", "スナップショットとの違いはありません。"));
        return;
    }
    println!(
        "{}",
        l.pick(
            "Accept: pawtrail accept <n>... [--as <pattern>] [--reason <text>]; remove unused entries: pawtrail prune <n>...",
            "承認: pawtrail accept <n>... [--as <パターン>] [--reason <文>]。使われなかった項目を消す: pawtrail prune <n>...",
        )
    );
}

/// `pawtrail snapshot import`: each annotation's reason to the entries of the function it is in (of its kind, without a
/// reason yet); returns the annotations no entry came from
fn import_annotations(snap: &mut Snapshot, l: &lint::LintResult, root: &str) -> Vec<String> {
    let mut sites = crate::sites::SiteCache::default();
    let mut lonely = vec![];
    for a in &l.annotations {
        let site = sites.site(&a.file, &util::relative(root, &a.file), a.start);
        let mut found = false;
        for e in snap.entries.iter_mut().filter(|e| e.site == site && e.kind == a.kind) {
            found = true;
            if e.reason.is_none() && !a.reason.is_empty() {
                e.reason = Some(a.reason.clone());
            }
        }
        if !found {
            lonely.push(format!("{}:{}: {} {} -- {}", util::relative(root, &a.file), a.line, a.kind, a.patterns.join(" "), a.reason));
        }
    }
    lonely
}

fn write(path: &str, text: &str) -> Result<()> {
    // The records and the reports, in the directories given with --out and --report
    std::fs::write(path, text).map_err(|e| anyhow::anyhow!("{path}: {e}"))
}

fn main_inner(argv: Vec<String>) -> Result<i32> {
    // The recording self-check, run by run in the sandbox (not for people)
    if argv.first().map(String::as_str) == Some("__probe") {
        return Ok(run::probe(argv.get(1).map(String::as_str) == Some("node")));
    }
    let Some(mut cmd) = argv.first().cloned() else {
        println!("{USAGE}");
        return Ok(2);
    };
    if cmd == "-h" || cmd == "--help" {
        println!("{USAGE}");
        return Ok(0);
    }
    if cmd == "-V" || cmd == "--version" {
        println!("pawtrail {}", env!("CARGO_PKG_VERSION"));
        return Ok(0);
    }
    let mut rest = argv.iter().skip(1).peekable();
    if cmd == "snapshot" {
        match rest.next().map(String::as_str) {
            Some("import") => cmd = "snapshot import".into(),
            _ => bail!("snapshot: the only subcommand is import\n\n{USAGE}"),
        }
    }
    let mut dir = ".".to_string();
    let mut out: Option<String> = None;
    let mut report_dir: Option<String> = None;
    let mut json = false;
    let mut lang_arg: Option<String> = None;
    let mut numbers: Vec<usize> = vec![];
    let mut all = false;
    let mut as_pattern: Option<String> = None;
    let mut reason: Option<String> = None;
    let mut manifest_arg: Option<String> = None;
    let takes_numbers = cmd == "accept" || cmd == "prune";
    // (an iterator, not an index: a loop over the arguments cannot fail to advance)
    while let Some(a) = rest.next() {
        if a == "--out" || a == "--report" {
            // A missing value must not become "" (the current directory, which run would clear)
            let Some(v) = rest.next().filter(|v| !v.is_empty() && !v.starts_with('-')).cloned() else {
                bail!("{a} needs a directory\n\n{USAGE}");
            };
            if a == "--out" {
                out = Some(v);
            } else {
                report_dir = Some(v);
            }
        } else if a == "--lang" {
            let Some(v) = rest.next().cloned() else {
                bail!("--lang needs en or ja\n\n{USAGE}");
            };
            lang_arg = Some(v);
        } else if cmd == "lint" && a == "--json" {
            // (lint only: run or verify with it would print the lint and pass without auditing anything)
            json = true;
        } else if (cmd == "run" || cmd == "verify") && a == "--manifest" {
            let Some(v) = rest.next().filter(|v| !v.is_empty()).cloned() else {
                bail!("--manifest needs a file\n\n{USAGE}");
            };
            manifest_arg = Some(v);
        } else if takes_numbers && a == "--all" {
            all = true;
        } else if cmd == "accept" && (a == "--as" || a == "--reason") {
            let Some(v) = rest.next().filter(|v| !v.is_empty()).cloned() else {
                bail!("{a} needs a value\n\n{USAGE}");
            };
            if a == "--as" {
                as_pattern = Some(v);
            } else {
                reason = Some(v);
            }
        } else if a.starts_with('-') {
            bail!("unknown option {a}\n\n{USAGE}");
        } else if takes_numbers && !a.is_empty() && a.bytes().all(|b| b.is_ascii_digit()) {
            numbers.push(a.parse().map_err(|_| anyhow!("{a}: not a number"))?);
        } else {
            dir = a.clone();
        }
    }
    if !["lint", "run", "verify", "review", "accept", "prune", "snapshot import"].contains(&cmd.as_str()) {
        bail!("unknown command {cmd}\n\n{USAGE}");
    }
    if all && !numbers.is_empty() {
        bail!("--all or numbers, not both\n\n{USAGE}");
    }
    let lang = choose_lang(lang_arg.as_deref())?;
    // (read first: it may be in the output directory, which run clears)
    let expected: Option<(String, Manifest)> = match &manifest_arg {
        Some(f) => Some((f.clone(), manifest::read(f)?)),
        None => None,
    };
    let config = config::load_config(&dir)?;
    let out_dir = verify::canon(&util::resolve(&[out.as_deref().unwrap_or(&util::join(&[&config.root, ".pawtrail"]))]));
    let mut p = run::run_paths(&out_dir);
    // The paths the run had (its output and temporary directories, kept in run.json): the records name their files by
    // them, wherever the records are now (an artifact downloaded elsewhere)
    let earlier: Option<RunFacts> = std::fs::read_to_string(util::join(&[&p.out, manifest::RUN_FILE])).ok().and_then(|t| serde_json::from_str(&t).ok());
    let mut pj = run::judged_paths(&p, earlier.as_ref().and_then(|f| f.out.as_deref()), earlier.as_ref().and_then(|f| f.tmp.as_deref()));
    let rep = util::resolve(&[report_dir.as_deref().unwrap_or(&p.out)]);
    // The manifest compared against stays as it is: written over, a second comparison would compare the result with itself
    let compared_here = expected.as_ref().is_some_and(|(f, _)| same_file(f, &util::join(&[&rep, manifest::MANIFEST_FILE])));
    // (run clears its output directory, and writes its manifest where the reports go: either would lose it)
    if let (Some((file, _)), "run") = (&expected, cmd.as_str()) {
        if compared_here || inside(file, &p.out) {
            bail!(
                "{}",
                lang.pick(
                    &format!(
                        "--manifest {file}: the run would delete it or write its own over it: move it out of {} (and of the --report directory) first",
                        p.out
                    ),
                    &format!("--manifest {file}: この実行で消えるか上書きされます。先に {} (と --report のディレクトリ)の外へ移してください", p.out)
                )
            );
        }
    }
    let snap_path = util::join(&[&config.root, SNAPSHOT_FILE]);
    let mut snap_text = snapshot_text(&config.root)?;
    let mut snapshot = Snapshot::parse(&snap_text)?;

    if cmd == "review" {
        review(&last_findings(&rep, &snap_text, lang)?, lang);
        return Ok(0);
    }
    // accept and prune: what they print once pawtrail.snap is written
    let mut changed: Option<String> = None;
    if cmd == "accept" || cmd == "prune" {
        let findings = last_findings(&rep, &snap_text, lang)?;
        // The numbers are those of the records the last verify judged: not of other records
        if let Some(judged) = last_records(&rep) {
            let differ = manifest::records_changed(&judged, &manifest::records(&p.out));
            if !differ.is_empty() {
                bail!(
                    "{}\n  {}",
                    lang.pick(
                        &format!("{SNAPSHOT_FILE} not changed: the records changed since the last verify (run `pawtrail verify` on whole records)"),
                        &format!("{SNAPSHOT_FILE} は変えていません: 最後の verify のあとで実行の記録が変わっています(記録が揃った状態で `pawtrail verify` を実行してください)")
                    ),
                    differ.join("\n  ")
                );
            }
        }
        if cmd == "accept" {
            let chosen = numbered(&findings, &numbers, all, "new", lang)?;
            let vars = verify::default_vars(&config, &pj.tmp, &pj.coverage)?;
            for f in &chosen {
                let mut e = entry_of(f)?;
                if let Some(pattern) = &as_pattern {
                    // The pattern must explain what was seen, or the operations stay new
                    for call in f["calls"].as_array().into_iter().flatten() {
                        let shown = call["target"].as_str().unwrap_or("");
                        let target = patterns::expand(shown, &vars.map).unwrap_or_else(|_| shown.to_string());
                        if !patterns::matches(&e.kind, pattern, &target, &vars.map).map_err(anyhow::Error::msg)? {
                            bail!(
                                "{}",
                                match lang {
                                    Lang::En => format!("--as {pattern}: does not match {shown}, a target of {}", f["number"]),
                                    Lang::Ja => format!("--as {pattern}: {} の宛先 {shown} に合いません", f["number"]),
                                }
                            );
                        }
                    }
                    e.target = pattern.clone();
                }
                if reason.is_some() {
                    e.reason = reason.clone();
                }
                snapshot.entries.push(e);
            }
            changed = Some(match lang {
                Lang::En => format!("accept: {} entr{} added to {SNAPSHOT_FILE}", chosen.len(), if chosen.len() == 1 { "y" } else { "ies" }),
                Lang::Ja => format!("accept: {SNAPSHOT_FILE} に {} 件の項目を足しました", chosen.len()),
            });
        } else {
            let chosen = numbered(&findings, &numbers, all, "not-seen", lang)?;
            let gone: Vec<Entry> = chosen.iter().map(|f| entry_of(f)).collect::<Result<_>>()?;
            snapshot.entries.retain(|e| !gone.iter().any(|g| g.key() == e.key()));
            changed = Some(match lang {
                Lang::En => format!("prune: {} entr{} removed from {SNAPSHOT_FILE}", gone.len(), if gone.len() == 1 { "y" } else { "ies" }),
                Lang::Ja => format!("prune: {SNAPSHOT_FILE} から {} 件の項目を消しました", gone.len()),
            });
        }
        // (written once the records are known to be there and whole: below, before the reports)
        snap_text = snapshot.to_text();
        snapshot = Snapshot::parse(&snap_text)?;
        // Then verify again: new numbers, and the reports of the snapshot as it is now
        cmd = "verify".into();
    }

    if cmd == "run" {
        p = run::prepare_run(p, &config)?;
        pj = run::judged_paths(&p, None, None);
    }
    let vars = verify::default_vars(&config, &pj.tmp, &pj.coverage)?;
    let l = lint::lint(&config.root, &config.sources)?;
    if cmd == "snapshot import" {
        let lonely = import_annotations(&mut snapshot, &l, &config.root);
        snap_text = snapshot.to_text();
        write(&snap_path, &snap_text)?;
        let with_reason = snapshot.entries.iter().filter(|e| e.reason.is_some()).count();
        println!(
            "{}",
            match lang {
                Lang::En =>
                    format!("snapshot import: {} annotation(s) read; {with_reason} of {} entries have a reason", l.annotations.len(), snapshot.entries.len()),
                Lang::Ja => format!(
                    "snapshot import: 注釈 {} 件を読みました。項目 {} 件のうち理由のあるもの {with_reason} 件",
                    l.annotations.len(),
                    snapshot.entries.len()
                ),
            }
        );
        if !lonely.is_empty() {
            println!(
                "{}",
                lang.pick(
                    "Annotations no entry came from (the tests never made their operation: a test is missing, or the code is dead):",
                    "どの項目にもならなかった注釈(その操作をテストが一度もしなかった: テストが足りないか、使われないコード):",
                )
            );
            for x in lonely {
                println!("  {x}");
            }
        }
        return Ok(0);
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&l)?);
        return Ok(if l.issues.is_empty() { 0 } else { 1 });
    }
    print_lint(&l, &config.root, lang);
    if cmd == "lint" {
        return Ok(if l.issues.is_empty() { 0 } else { 1 });
    }

    // verify --manifest, with records made elsewhere (or none): they name the files of another machine and cannot be
    // judged again here; the inputs here are checked against the manifest's, and the records' hashes if they are here
    if let (Some((file, e)), "verify") = (&expected, cmd.as_str()) {
        let facts: Option<RunFacts> = std::fs::read_to_string(util::join(&[&p.out, manifest::RUN_FILE])).ok().and_then(|t| serde_json::from_str(&t).ok());
        let made_here = facts.as_ref().and_then(|f| f.root.as_deref()).is_none_or(|r| r == config.root);
        if !util::exists(&p.strace) || !made_here {
            let now = Manifest {
                format: manifest::FORMAT,
                pawtrail: manifest::Pawtrail::this(),
                run: facts,
                inputs: manifest::inputs(&config.root, &config.command, &l, &config.tests),
                records: manifest::records(&p.out),
                result: e.result.clone(),
                trust: Default::default(),
            };
            let (lines, same) = manifest::compare(e, &now, manifest::Mode::Inputs, lang);
            println!("\n{} {file}:", lang.pick("Compared with", "比べた manifest:"));
            for line in lines {
                println!("{line}");
            }
            return Ok(if same { 0 } else { 1 });
        }
    }
    let exit_file = util::join(&[&p.out, "exit-code"]);
    if cmd != "run" {
        // Nothing of a run (no records, and not the output directory of a run that left none): nothing to verify, and
        // the reports are not written (they would make a directory that a later run, not knowing it, refuses to clear)
        if ![&p.strace, &exit_file, &util::join(&[&p.out, run::OUT_MARK])].iter().any(|f| util::exists(f)) {
            bail!(
                "{}",
                lang.pick(
                    &format!("{}: no records of a run (no strace.log or exit-code): run first (pawtrail run)", p.out),
                    &format!("{}: 実行の記録がありません(strace.log も exit-code もありません)。先に pawtrail run を実行してください", p.out)
                )
            );
        }
        // Records made in another directory name the files there: they are judged again only there
        if let Some(r) = earlier.as_ref().and_then(|f| f.root.as_deref()).filter(|r| *r != config.root) {
            bail!(
                "{}",
                match lang {
                    Lang::En => format!(
                        "{}: the records were made in {r}, not in {}: they name the files there, so they can be judged again only there. To check them against this checkout, use verify --manifest <their manifest.json> (docs/provenance.md)",
                        p.out, config.root
                    ),
                    Lang::Ja => format!(
                        "{}: この記録は {r} で作られたもので、{} ではありません。記録はそこにあるファイルを指すため、再判定できるのはそこだけです。この作業コピーと照合するには verify --manifest <その manifest.json> を使ってください(docs/ja/provenance.md)",
                        p.out, config.root
                    ),
                }
            );
        }
    }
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
    // What only the run knows (the machine, the programs the tests ran, hashed before anything can rebuild them): with
    // the records, for the manifest of every later verify
    let run_file = util::join(&[&p.out, manifest::RUN_FILE]);
    if cmd == "run" {
        let facts = RunFacts {
            root: Some(config.root.clone()),
            out: Some(p.out.clone()),
            tmp: Some(p.tmp.clone()),
            pawtrail: manifest::Pawtrail::this(),
            environment: run::environment(with_node),
            programs: strace.as_ref().map(|s| manifest::programs(s, &vars.list)).unwrap_or_default(),
            records: Some(manifest::records_of_run(&p.out)),
        };
        write(&run_file, &(serde_json::to_string_pretty(&facts)? + "\n"))?;
    }
    // (missing, or not read: then nothing says what the run left, which is a broken record too)
    let run_read: std::result::Result<RunFacts, String> = match std::fs::read_to_string(&run_file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(format!("{run_file}: missing (it keeps the hashes of the records as the run left them)")),
        Err(e) => Err(format!("{run_file}: {e}")),
        Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{run_file}: broken ({e})")),
    };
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
    // Records that are no longer those the run left (a log cut short, a file lost): what is missing from them would not
    // be judged, and could hide what the tests did
    if cmd != "run" {
        match &run_read {
            Err(why) => missing.push(why.clone()),
            Ok(RunFacts { records: None, .. }) => {
                missing.push(format!("{run_file}: no hashes of the records (made by hand, or by an earlier pawtrail: run again)"))
            }
            Ok(RunFacts { records: Some(made), .. }) => {
                let differ = manifest::records_changed(made, &manifest::records_of_run(&p.out));
                if !differ.is_empty() {
                    missing.push(format!("the records are not those the run left ({})", differ.join(", ")));
                }
            }
        }
    }
    let run_facts = run_read.ok();
    // accept and prune change pawtrail.snap only once the records were read whole and verified against it: until then,
    // any record missing or broken leaves it as it was
    let not_changed = |why: &[String]| {
        anyhow::anyhow!(
            "{}\n  {}",
            lang.pick(
                &format!("{SNAPSHOT_FILE} not changed: the records of the run are missing or broken"),
                &format!("{SNAPSHOT_FILE} は変えていません: 実行の記録が無いか壊れています")
            ),
            why.join("\n  ")
        )
    };
    if changed.is_some() && !missing.is_empty() {
        return Err(not_changed(&missing));
    }
    // The recording self-check of the run (records made by hand, or by an earlier version, have none)
    let self_check = util::exists(&run::probe_paths(&p).out).then(|| run::probe_steps(&p, &config.root, with_node));
    if let Some(steps) = &self_check {
        let lacking: Vec<&str> = steps.iter().filter(|(_, seen)| !seen).map(|(what, _)| what.as_str()).collect();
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
    // The directory given with --report
    std::fs::create_dir_all(&rep)?;
    // (where the run wrote them: the records name these paths)
    let own: Vec<String> = vec![
        pj.hook.clone(),
        pj.strace.clone(),
        pj.coverage.clone(),
        util::join(&[&pj.out, "tmpdir"]),
        util::join(&[&pj.out, "exit-code"]),
        util::join(&[&pj.out, "report.md"]),
        util::join(&[&pj.out, "report.json"]),
        util::join(&[&pj.out, "report.html"]),
        util::join(&[&pj.out, "comment.md"]),
        util::join(&[&pj.out, run::OUT_MARK]),
        util::join(&[&pj.out, manifest::RUN_FILE]),
        util::join(&[&pj.out, manifest::MANIFEST_FILE]),
    ];
    let hook = match verify::read_hook_logs(&p.hook) {
        Err(e) if changed.is_some() => return Err(not_changed(&[e.to_string()])),
        r => r?,
    };
    let v = verify::verify(&verify::VerifyInput {
        config: &config,
        lint: &l,
        snapshot: &snapshot,
        hook,
        strace,
        vars: &vars,
        own_paths: own,
        exit_code,
        coverage: coverage.as_deref(),
        missing,
        symbolize: None,
        sites: None,
    })?;
    if let Some(done) = &changed {
        let broken: Vec<String> = v.findings.iter().filter(|f| f.rule == "records-missing").filter_map(|f| f.detail.clone()).collect();
        if !broken.is_empty() {
            return Err(not_changed(&broken));
        }
        write(&snap_path, &snap_text)?;
        println!("{done}");
    }
    let cov = coverage.as_deref();
    // What the result was made from, by their hashes, and how far to trust it
    let m = Manifest {
        format: manifest::FORMAT,
        pawtrail: manifest::Pawtrail::this(),
        run: run_facts,
        inputs: manifest::inputs(&config.root, &config.command, &l, &config.tests),
        records: manifest::records(&p.out),
        result: manifest::outcome(&v.findings, &v.entries, &config.generalize),
        trust: manifest::trust(&v.summary, &v.findings, &v.captures, &l, cov, self_check),
    };
    if compared_here {
        // (verify --manifest on the directory of the records it compares with: an artifact, kept as it was signed)
        println!(
            "\n{}\n{}",
            report::markdown(&v.findings, &v.summary, &[], &[], None, None, None, "", lang),
            lang.pick(
                &format!("reports not written: {rep} holds the manifest compared with (give --report <dir> to write them)"),
                &format!("レポートは書いていません: {rep} には比べる manifest があります(書くには --report <dir> を指定してください)")
            )
        );
    } else {
        write(&util::join(&[&rep, manifest::MANIFEST_FILE]), &(serde_json::to_string_pretty(&m)? + "\n"))?;
        let md = report::markdown(&v.findings, &v.summary, &v.captures, &v.entries, Some(&m), cov, Some(&l), &config.root, lang);
        write(&util::join(&[&rep, "report.md"]), &md)?;
        let rel_cov: Option<Vec<coverage::FileCoverage>> =
            coverage.as_ref().map(|c| c.iter().map(|f| coverage::FileCoverage { file: util::relative(&config.root, &f.file), ..f.clone() }).collect());
        // (the snapshot's fingerprint: accept and prune refuse the numbers once the snapshot has changed)
        let report_json = serde_json::json!({
            "snapshot": fingerprint(&snap_text),
            "summary": v.summary,
            "findings": v.findings,
            "entries": v.entries,
            "captures": v.captures,
            "coverage": rel_cov,
            "manifest": m,
        });
        let mut report_json = report_json;
        if rel_cov.is_none() {
            report_json.as_object_mut().unwrap().remove("coverage");
        }
        write(&util::join(&[&rep, "report.json"]), &(serde_json::to_string_pretty(&report_json)? + "\n"))?;
        let comment = report::comment_markdown(&util::basename(&config.root), &config.root, &v.summary, &v.findings, &v.captures, Some(&m), cov, lang);
        write(&util::join(&[&rep, "comment.md"]), &comment)?;
        let data = report::html_data(
            &config.root,
            &v.summary,
            &v.findings,
            &v.captures,
            &v.entries,
            Some(&m),
            cov,
            &l,
            &report::iso_time(std::time::SystemTime::now()),
            lang,
        );
        write(&util::join(&[&rep, "report.html"]), &report::render_html(&data))?;
        println!(
            "\n{}\nreport: {} (also report.md, report.json)",
            report::markdown(&v.findings, &v.summary, &[], &[], None, None, None, "", lang),
            util::join(&[&rep, "report.html"])
        );
    }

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
    if let Some((file, e)) = &expected {
        let mode = if cmd == "run" { manifest::Mode::Rerun } else { manifest::Mode::Again };
        let (lines, reproduced) = manifest::compare(e, &m, mode, lang);
        println!("\n{} {file}:", lang.pick("Compared with", "比べた manifest:"));
        for line in lines {
            println!("{line}");
        }
        return Ok(if reproduced { 0 } else { 1 });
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

/// Whether a file is in a directory, at any depth (false when either is not there)
fn inside(file: &str, dir: &str) -> bool {
    matches!((std::fs::canonicalize(file), std::fs::canonicalize(dir)), (Ok(f), Ok(d)) if f.starts_with(&d) && f != d)
}

/// Whether two paths name the same file (false when either is not there)
fn same_file(a: &str, b: &str) -> bool {
    matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(x), Ok(y)) if x == y)
}
