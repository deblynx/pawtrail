//! The reports: report.md, comment.md (a short summary for a pull request comment) and report.html (one self-contained
//! page; its script and style are in assets/report/, the data is embedded as JSON).

use crate::classify::{risk_text, rule_text as class_rule_text, RULE_TEXT as CLASS_RULE_TEXT};
use crate::coverage::{line_ranges, FileCoverage};
use crate::lang::Lang;
use crate::lint::LintResult;
use crate::manifest::{short, Manifest};
use crate::util::{basename, js_cmp, relative, to_fixed1};
use crate::verify::{basis_text, detail_text, rule_text, Capture, Finding, SeenEntry, Summary, RULES};
use serde_json::{json, Map, Value};

fn pct(n: usize, d: usize) -> String {
    if d == 0 {
        "-".into()
    } else {
        format!("{}%", to_fixed1(n as f64 / d as f64 * 100.0))
    }
}

fn cell(s: Option<&str>) -> String {
    s.unwrap_or("").replace('|', "\\|").replace('\n', " ")
}

fn c(s: &str) -> String {
    cell(Some(s))
}

fn place(site: &Option<String>, origin: &Option<String>, fallback: Option<&str>, lang: Lang) -> Option<String> {
    site.clone()
        .or_else(|| origin.as_ref().filter(|o| !o.is_empty()).map(|o| format!("{} {o}", lang.pick("started by", "起動元"))))
        .or_else(|| fallback.map(String::from))
}

/// "90.0% (9 / 10)" in English, "90.0%(9 / 10)" in Japanese; `unit` follows the counts ("lines", "行")
fn ratio(n: usize, d: usize, unit: &str, lang: Lang) -> String {
    let unit = if unit.is_empty() { String::new() } else { format!(" {unit}") };
    match lang {
        Lang::En => format!("{} ({n} / {d}{unit})", pct(n, d)),
        Lang::Ja => format!("{}({n} / {d}{unit})", pct(n, d)),
    }
}

/// " (detail)" in English, " (detail)" or "(detail)" in Japanese (as the reports were first written)
fn paren(s: &str, space: bool, lang: Lang) -> String {
    if lang == Lang::En || space {
        format!(" ({s})")
    } else {
        format!("({s})")
    }
}

/// The heading of the report, also the first line of the terminal output
fn title(lang: Lang) -> &'static str {
    lang.pick("# pawtrail results", "# pawtrail の結果")
}

/// How far to trust the run, row by row (the item, what was found): for report.md, the comment and report.html
pub fn trust_rows(m: &Manifest, lang: Lang) -> Vec<(String, String)> {
    let l = lang;
    let t = &m.trust;
    let mut rows: Vec<(String, String)> = vec![];
    let n = |en: &str, ja: &str| l.pick(en, ja).to_string();
    rows.push((
        n("Recording self-check", "記録の自己点検"),
        match &t.self_check {
            None => n("not run (records made by hand, or by an earlier version)", "なし(手で作った記録か、以前の版の記録)"),
            Some(steps) => {
                let lacking: Vec<&str> = steps.iter().filter(|(_, ok)| !ok).map(|(s, _)| s.as_str()).collect();
                match (lacking.is_empty(), l) {
                    (true, Lang::En) => format!("all {} steps seen", steps.len()),
                    (true, Lang::Ja) => format!("{} 手順すべてを確認", steps.len()),
                    (false, Lang::En) => format!("{} of {} steps seen; not seen: {}", steps.len() - lacking.len(), steps.len(), lacking.join(", ")),
                    (false, Lang::Ja) => {
                        format!("{} 手順のうち {} 手順を確認。見えなかったもの: {}", steps.len(), steps.len() - lacking.len(), lacking.join("、"))
                    }
                }
            }
        },
    ));
    let mut cov = vec![];
    if let (Some(a), Some(b), Some(c)) = (&t.lines, &t.functions, &t.branches) {
        cov.push(match l {
            Lang::En => format!(
                "lines {}, functions {}, branches {}",
                ratio(a.covered, a.total, "", l),
                ratio(b.covered, b.total, "", l),
                ratio(c.covered, c.total, "", l)
            ),
            Lang::Ja => {
                format!("行 {}、関数 {}、分岐 {}", ratio(a.covered, a.total, "", l), ratio(b.covered, b.total, "", l), ratio(c.covered, c.total, "", l))
            }
        });
    }
    if t.js_sources > 0 {
        cov.push(match l {
            Lang::En => format!("{} of {} JavaScript and TypeScript sources measured", t.js_measured, t.js_sources),
            Lang::Ja => format!("JavaScript と TypeScript のソース {} 件のうち {} 件を計測", t.js_sources, t.js_measured),
        });
    }
    if t.rust_sources > 0 {
        cov.push(match l {
            Lang::En => format!("{} Rust sources not measured", t.rust_sources),
            Lang::Ja => format!("Rust のソース {} 件は計測していない", t.rust_sources),
        });
    }
    rows.push((n("Coverage", "カバレッジ"), cov.join(l.pick("; ", "。"))));
    let ops = t.at_function + t.at_runtime + t.at_command;
    rows.push((
        n("Where the operations came from", "発生箇所"),
        match l {
            Lang::En => format!(
                "of the tool's {ops} operations: {} at a function, {} at <runtime>, {} at <command>; {} stacks cut short",
                t.at_function, t.at_runtime, t.at_command, t.cut_stacks
            ),
            Lang::Ja => format!(
                "ツールの操作 {ops} 件: 関数まで決めたもの {}、<runtime> {}、<command> {}。途中で切れたスタック {} 件",
                t.at_function, t.at_runtime, t.at_command, t.cut_stacks
            ),
        },
    ));
    rows.push((
        n("Processes", "プロセス"),
        match l {
            Lang::En => format!("{} ({} with the JS hook)", t.processes, t.hooked_processes),
            Lang::Ja => format!("{}(JS フックあり {})", t.processes, t.hooked_processes),
        },
    ));
    rows.push((
        n("Snapshot", "スナップショット"),
        match l {
            Lang::En => format!("{} of {} entries used; {} untested external operation calls", t.entries_seen, t.entries, t.sinks_without_entry),
            Lang::Ja => {
                format!("項目 {} 件のうち使われたもの {} 件。テストされていない外部操作の呼び出し {} 件", t.entries, t.entries_seen, t.sinks_without_entry)
            }
        },
    ));
    if let Some(r) = &m.run {
        let order = ["os", "kernel", "strace", "bwrap", "node"];
        let mut env: Vec<(&String, &String)> = r.environment.iter().collect();
        env.sort_by_key(|(k, _)| order.iter().position(|o| o == k).unwrap_or(order.len()));
        let env: Vec<String> = env.into_iter().map(|(k, v)| if k == "os" { v.clone() } else { format!("{k} {v}") }).collect();
        rows.push((n("Machine", "マシン"), env.join(", ")));
        let mut progs: Vec<String> =
            r.programs.iter().take(5).map(|p| format!("{} {}", p.path, p.sha256.as_deref().map(short).unwrap_or_else(|| "?".into()))).collect();
        if r.programs.len() > 5 {
            progs.push(match l {
                Lang::En => format!("{} more", r.programs.len() - 5),
                Lang::Ja => format!("ほか {} 件", r.programs.len() - 5),
            });
        }
        rows.push((n("Programs the tests ran", "テストが起動したプログラム"), progs.join(", ")));
    }
    let ran = m.run.as_ref().map(|r| r.pawtrail.describe());
    rows.push((
        n("Digests", "ダイジェスト"),
        match l {
            Lang::En => format!(
                "pawtrail {}{}; records {}; inputs {} ({} files); result {}",
                m.pawtrail.describe(),
                ran.filter(|r| *r != m.pawtrail.describe()).map(|r| format!(" (the run: {r})")).unwrap_or_default(),
                short(&m.records.digest),
                short(&m.inputs.files.digest),
                m.inputs.files.files.len(),
                short(&m.result.digest)
            ),
            Lang::Ja => format!(
                "pawtrail {}{}。記録 {}、入力 {}({} ファイル)、結果 {}",
                m.pawtrail.describe(),
                ran.filter(|r| *r != m.pawtrail.describe()).map(|r| format!("(実行したもの: {r})")).unwrap_or_default(),
                short(&m.records.digest),
                short(&m.inputs.files.digest),
                m.inputs.files.files.len(),
                short(&m.result.digest)
            ),
        },
    ));
    rows
}

/// The differences from the snapshot, numbered: the new operations (failures) and the unused entries (reported); for
/// the reports and for `pawtrail review`
pub fn differences(findings: &[Finding], lang: Lang) -> Vec<String> {
    let l = lang;
    let news: Vec<&Finding> = findings.iter().filter(|f| f.rule == "new").collect();
    let gone: Vec<&Finding> = findings.iter().filter(|f| f.rule == "not-seen").collect();
    let mut out = vec![];
    if news.is_empty() && gone.is_empty() {
        return out;
    }
    out.push(l.pick("## Differences from the snapshot", "## スナップショットとの違い").into());
    out.push(String::new());
    if !news.is_empty() {
        out.push(match l {
            Lang::En => format!("New operations (failures: no entry of pawtrail.snap explains them): {}", news.len()),
            Lang::Ja => format!("新しい操作(失敗: pawtrail.snap のどの項目でも説明されない): {} 件", news.len()),
        });
        out.push(String::new());
        out.push(
            l.pick(
                "| # | Site | Kind | Via | Entry target | Targets (examples) | Test (examples) | Count |",
                "| # | 場所 | 種類 | 経由 | 項目の対象 | 宛先(例) | テスト(例) | 回数 |",
            )
            .into(),
        );
        out.push("|---|---|---|---|---|---|---|---|".into());
        for f in &news {
            let e = f.entry.as_ref().expect("a new operation has its entry");
            let detail = f.detail.as_ref().map(|d| paren(&c(&detail_text(d, l)), false, l)).unwrap_or_default();
            out.push(format!(
                "| {} | {}{}{} | {} | {} | {} | {} | {} | {} |",
                f.number.unwrap_or(0),
                code(f.site.as_deref()),
                f.at.as_ref().filter(|a| Some(*a) != f.site.as_ref()).map(|a| format!(" ({})", c(a))).unwrap_or_default(),
                detail,
                f.kind.as_deref().unwrap_or(""),
                cell(f.pkg.as_deref()),
                code(Some(&e.target)),
                c(&f.targets.join(" / ")),
                c(&f.tests.join(" / ")),
                f.count
            ));
        }
        out.push(String::new());
    }
    if !gone.is_empty() {
        out.push(match l {
            Lang::En => format!("Unused entries (reported only: the tests did not reach them, or the tool no longer does this): {}", gone.len()),
            Lang::Ja => format!("使われなかった項目(報告のみ: テストがそこを通らなかったか、ツールがもうその操作をしなくなった): {} 件", gone.len()),
        });
        out.push(String::new());
        out.push(l.pick("| # | Site | Kind | Via | Target | Reason |", "| # | 場所 | 種類 | 経由 | 対象 | 理由 |").into());
        out.push("|---|---|---|---|---|---|".into());
        for f in &gone {
            let e = f.entry.as_ref().expect("an unused entry is an entry");
            out.push(format!(
                "| {} | {} | {} | {} | {} | {} |",
                f.number.unwrap_or(0),
                code(Some(&e.site)),
                e.kind,
                cell(e.via.as_deref()),
                code(Some(&e.target)),
                cell(e.reason.as_deref())
            ));
        }
        out.push(String::new());
    }
    out.push(
        l.pick(
            "Accept in the terminal, by number: `pawtrail accept <n>…` (`--as <pattern>` widens the target, `--reason <text>` says why); remove unused entries with `pawtrail prune <n>…`. Then commit pawtrail.snap.",
            "端末で番号を指定して承認します: `pawtrail accept <n>…`(`--as <パターン>` で対象を広げ、`--reason <文>` で理由を残す)。使われなかった項目は `pawtrail prune <n>…` で消します。そのあと pawtrail.snap をコミットします。",
        )
        .into(),
    );
    out.push(String::new());
    out
}

#[allow(clippy::too_many_arguments)]
pub fn markdown(
    findings: &[Finding],
    summary: &Summary,
    captures: &[Capture],
    entries: &[SeenEntry],
    manifest: Option<&Manifest>,
    coverage: Option<&[FileCoverage]>,
    lint: Option<&LintResult>,
    root: &str,
    lang: Lang,
) -> String {
    let l = lang;
    let fails: Vec<&Finding> = findings.iter().filter(|f| f.fail && f.rule != "new").collect();
    let reports: Vec<&Finding> = findings.iter().filter(|f| !f.fail && f.rule != "not-seen").collect();
    let failures = findings.iter().filter(|f| f.fail).count();
    let mut out: Vec<String> = vec![title(l).into(), String::new()];
    out.push(match (failures, l) {
        (0, _) => l.pick("**No failures**", "**失敗はありません**").into(),
        (n, Lang::En) => format!("**Failures: {n}**"),
        (n, Lang::Ja) => format!("**失敗: {n} 件**"),
    });
    out.push(String::new());
    let s = summary;
    out.push(match l {
        Lang::En => format!(
            "- Records: {} from the JS hook, {} from strace ({} processes, {} of them with the JS hook)",
            s.hook_events, s.strace_events, s.processes, s.hooked_processes
        ),
        Lang::Ja => format!(
            "- 記録: JS フック {} 件、strace {} 件(プロセス {}、うち JS フックあり {})",
            s.hook_events, s.strace_events, s.processes, s.hooked_processes
        ),
    });
    out.push(match l {
        Lang::En => format!("- Snapshot: {} entries, {} of them used in this run; external operation calls: {}", s.entries, s.entries_seen, s.sinks),
        Lang::Ja => format!("- スナップショット: 項目 {} 件、うちこの実行で使われたもの {} 件。外部操作の呼び出し {} か所", s.entries, s.entries_seen, s.sinks),
    });
    if let Some(c) = &s.lines {
        out.push(format!("- {}: {}", l.pick("Line coverage (all processes)", "行カバレッジ(全プロセス)"), ratio(c.covered, c.total, l.pick("lines", "行"), l)));
    }
    if let (Some(f), Some(b)) = (&s.functions, &s.branches) {
        out.push(match l {
            Lang::En => format!("- Functions: {}, branches: {}", ratio(f.covered, f.total, "", l), ratio(b.covered, b.total, "", l)),
            Lang::Ja => format!("- 関数: {}、分岐: {}", ratio(f.covered, f.total, "", l), ratio(b.covered, b.total, "", l)),
        });
    }
    if s.cut_stacks > 0 {
        out.push(match l {
            Lang::En => format!("- {}: {}", cut_stacks(l), s.cut_stacks),
            Lang::Ja => format!("- {}: {} 件", cut_stacks(l), s.cut_stacks),
        });
    }
    out.push(String::new());
    if let Some(m) = manifest {
        out.push(l.pick("## How far to trust this run", "## この実行の信頼性").into());
        out.push(String::new());
        out.push(l.pick("| Item | Result |", "| 項目 | 結果 |").into());
        out.push("|---|---|".into());
        out.extend(trust_rows(m, l).iter().map(|(k, v)| format!("| {} | {} |", c(k), c(v))));
        out.push(String::new());
    }
    out.extend(differences(findings, l));
    if !fails.is_empty() {
        out.push(l.pick("## Other failures", "## ほかの失敗").into());
        out.push(String::new());
        out.push(
            l.pick(
                "| Verdict | Kind | Operation | Target | Origin | Via | Process | Test | Count |",
                "| 判定 | 種類 | 操作 | 宛先 | 発生箇所 | 経由 | プロセス | テスト | 回数 |",
            )
            .into(),
        );
        out.push("|---|---|---|---|---|---|---|---|---|".into());
        for f in &fails {
            out.push(format!(
                "| {}{} | {} | {} | {} | {} | {} | {} | {} | {} |",
                rule_text(f.rule, l),
                f.detail.as_ref().filter(|d| !d.is_empty()).map(|d| paren(&c(&detail_text(d, l)), true, l)).unwrap_or_default(),
                f.kind.as_deref().unwrap_or(""),
                cell(f.op.as_deref()),
                c(&f.targets.join(" / ")),
                cell(place(&f.site, &f.origin, None, l).as_deref()),
                cell(f.pkg.as_deref()),
                cell(f.process.as_deref()),
                c(&f.tests.join(" / ")),
                f.count
            ));
        }
        out.push(String::new());
    }
    if !reports.is_empty() {
        out.push(l.pick("## Reported: untested external operation calls", "## 報告: テストされていない外部操作の呼び出し").into());
        out.push(String::new());
        out.push(l.pick("Calls in the code that may make an external operation, which no test made and no entry of the snapshot covers. Add a test that makes the operation (or remove the code if nothing uses it).", "コードにある外部操作の呼び出しのうち、テストで一度も起きず、スナップショットのどの項目にも無いものです。その操作を起こすテストを足してください(使われていないコードなら消します)。").into());
        out.push(String::new());
        out.push(l.pick("| Site | Kind | API | State |", "| 場所 | 種類 | API | 状態 |").into());
        out.push("|---|---|---|---|".into());
        for f in &reports {
            out.push(format!(
                "| {}{} | {} | {} | {} |",
                cell(f.site.as_deref()),
                f.at.as_ref().map(|a| format!(" ({})", c(a))).unwrap_or_default(),
                f.kind.as_deref().unwrap_or("undefined"),
                cell(f.detail.as_deref()),
                rule_text(f.rule, l)
            ));
        }
        out.push(String::new());
    }
    if let Some(coverage) = coverage.filter(|c| !c.is_empty()) {
        out.push(l.pick("## Coverage", "## カバレッジ").into());
        out.push(String::new());
        out.push(l.pick(
            "The coverage of every process the tests ran (child processes and workers included), merged. \"Branches\" are V8's blocks (if/else, ?:, the right side of && || ??, catch, loop bodies, ...). \"Sinks\" are the places of external operations not reached / all of them.",
            "テストを走らせたすべてのプロセス(子プロセス・Worker を含む)のカバレッジを合わせたものです。「分岐」は V8 のブロック(if/else、?:、&&・||・?? の右側、catch、ループの本体など)。「外部操作」は外部操作の呼び出しのうち、通らなかったもの / 全体です。",
        ).into());
        out.push(String::new());
        out.push(
            l.pick(
                "| File | Lines | Functions | Branches | Sinks | Lines not reached | Excluded lines |",
                "| ファイル | 行 | 関数 | 分岐 | 外部操作 | 通らなかった行 | 除外した行 |",
            )
            .into(),
        );
        out.push("|---|---|---|---|---|---|---|".into());
        for cv in coverage {
            let sinks: Vec<_> = lint.map(|li| li.sinks.iter().filter(|k| k.file == cv.file).collect()).unwrap_or_default();
            let missed: Vec<_> = sinks.iter().filter(|k| cv.uncovered.contains(&k.line)).collect();
            let name = relative(root, &cv.file);
            let sink_cell = if sinks.is_empty() {
                String::new()
            } else {
                format!(
                    "{} / {}{}",
                    if missed.is_empty() { "0".into() } else { format!("**{}**", missed.len()) },
                    sinks.len(),
                    if missed.is_empty() {
                        String::new()
                    } else {
                        let lines = missed.iter().map(|k| k.line.to_string()).collect::<Vec<_>>().join(", ");
                        match l {
                            Lang::En => format!(" (lines {lines})"),
                            Lang::Ja => format!("({lines} 行)"),
                        }
                    }
                )
            };
            let ignored: usize = cv.ignored.iter().map(|g| g.lines.len()).sum();
            out.push(format!(
                "| {} | {} | {} | {} | {} | {} | {} |",
                c(&name),
                if cv.not_loaded { l.pick("not loaded", "読み込まれていない").into() } else { pct(cv.covered, cv.lines) },
                pct(cv.functions.covered, cv.functions.total),
                pct(cv.branches.covered, cv.branches.total),
                sink_cell,
                c(&line_ranges(&cv.uncovered, 12, l)),
                if ignored > 0 { ignored.to_string() } else { String::new() }
            ));
        }
        out.push(String::new());
        let order = |lv: &str| match lv {
            "high" => 0,
            "review" => 1,
            _ => 2,
        };
        let mut missed: Vec<(String, &crate::coverage::Missed)> =
            coverage.iter().flat_map(|cv| cv.missed.iter().map(move |m| (relative(root, &cv.file), m))).collect();
        let lv = |m: &crate::coverage::Missed| m.risk.as_ref().map_or("review", |r| r.level);
        missed.sort_by(|a, b| order(lv(a.1)).cmp(&order(lv(b.1))).then_with(|| js_cmp(&a.0, &b.0)).then(a.1.line.cmp(&b.1.line)));
        let count = |x: &str| missed.iter().filter(|m| lv(m.1) == x).count();
        out.push(match l {
            Lang::En => format!("### Code that never ran ({}: high {}, check {}, low {})", missed.len(), count("high"), count("review"), count("low")),
            Lang::Ja => format!("### 通らなかった処理({} 件: 高 {}、要確認 {}、低 {})", missed.len(), count("high"), count("review"), count("low")),
        });
        out.push(String::new());
        if !missed.is_empty() {
            out.push(l.pick(
                "Functions that no process ever called, and branches never taken (if/else, ?:, the right side of && || ??, catch, ...). Only the outermost ones are listed (not what is inside them). The \"classification\" is a generic static rule that looks only at the shape of the code: **high** contains an external operation (sink) or a loophole; **check** contains a call, a change to outer state, a loop or await; **low** only returns a value, only controls flow, only throws, only uses local variables, or is empty.",
                "どのプロセスでも一度も呼ばれなかった関数と、一度も通らなかった分岐(if/else、?:、&&・||・?? の右側、catch など)です。外側が通らなかったものだけを出します(その中は出さない)。「分類」はコードの形だけで決める汎用の静的ルールです: **高** は外部操作の呼び出しか抜け道を含む、**要確認** は関数呼び出し・外の状態の書き換え・ループ・await を含む、**低** は値を返すだけ・制御だけ・例外を投げるだけ・ローカル変数だけ・空。",
            ).into());
            out.push(String::new());
            out.push(l.pick("| Classification | Location | Kind | Reason | Code |", "| 分類 | 場所 | 種類 | 理由 | コード |").into());
            out.push("|---|---|---|---|---|".into());
            for (file, m) in &missed {
                let name = m.name.as_ref().map(|n| format!(" {}", c(n))).unwrap_or_default();
                out.push(format!(
                    "| {} | {} | {} | {} | `{}` |",
                    m.risk.as_ref().map_or("", |r| risk_text(r.level, l)),
                    c(&format!("{file}:{}:{}", m.line, m.col)),
                    if m.kind == "function" { format!("{}{name}", l.pick("function", "関数")) } else { l.pick("branch", "分岐").into() },
                    m.risk.as_ref().map_or("", |r| class_rule_text(r.rule, l)),
                    c(&m.code.replace('`', "'"))
                ));
            }
        } else {
            out.push(l.pick("None.", "ありません。").into());
        }
        out.push(String::new());
        let ex: Vec<(String, &crate::coverage::Ignored)> =
            coverage.iter().flat_map(|cv| cv.ignored.iter().map(move |g| (relative(root, &cv.file), g))).collect();
        if !ex.is_empty() {
            out.push(match l {
                Lang::En => format!("### Lines excluded from coverage ({})", ex.len()),
                Lang::Ja => format!("### カバレッジから除外した行({} 箇所)", ex.len()),
            });
            out.push(String::new());
            out.push(
                l.pick(
                    "| Classification | Location | Excluded lines | Reason for the exclusion | Reason for the classification |",
                    "| 分類 | 場所 | 除外した行 | 除外の理由 | 分類の理由 |",
                )
                .into(),
            );
            out.push("|---|---|---|---|---|".into());
            for (file, g) in &ex {
                out.push(format!(
                    "| {} | {} | {} | {} | {} |",
                    g.risk.as_ref().map_or("", |r| risk_text(r.level, l)),
                    c(&format!("{file}:{}", g.line)),
                    c(&line_ranges(&g.lines, 12, l)),
                    c(&g.reason),
                    g.risk.as_ref().map_or("", |r| class_rule_text(r.rule, l))
                ));
            }
            out.push(String::new());
        }
    }
    if !entries.is_empty() {
        out.push(match l {
            Lang::En => format!("## The snapshot ({} entries)", entries.len()),
            Lang::Ja => format!("## スナップショット(項目 {} 件)", entries.len()),
        });
        out.push(String::new());
        out.push(l.pick("| Site | Kind | Via | Target | Reason | Seen |", "| 場所 | 種類 | 経由 | 対象 | 理由 | 回数 |").into());
        out.push("|---|---|---|---|---|---|".into());
        for e in entries {
            let x = &e.entry;
            out.push(format!(
                "| {} | {} | {} | {} | {} | {} |",
                code(Some(&x.site)),
                x.kind,
                cell(x.via.as_deref()),
                code(Some(&x.target)),
                cell(x.reason.as_deref()),
                e.count
            ));
        }
        out.push(String::new());
    }
    if !captures.is_empty() {
        let ops: usize = captures.iter().map(|c| c.count).sum();
        let tool: Vec<&Capture> = captures.iter().filter(|c| c.basis != "allow.tests").collect();
        let tests: Vec<&Capture> = captures.iter().filter(|c| c.basis == "allow.tests").collect();
        let head = l.pick(
            "| Verdict | Reason | Record | Kind | Operation | Target (examples) | Origin | Via | Process | Test (examples) | Count | strace |\n|---|---|---|---|---|---|---|---|---|---|---|---|",
            "| 判定 | 根拠 | 記録 | 種類 | 操作 | 宛先(例) | 発生箇所 | 経由 | プロセス | テスト(例) | 回数 | strace |\n|---|---|---|---|---|---|---|---|---|---|---|---|",
        );
        let allowed = l.pick("allowed", "許可");
        let row = |x: &Capture| {
            format!(
                "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                x.rule.map(|r| format!("**{}**: {}", l.pick("failure", "失敗"), rule_text(r, l))).unwrap_or_else(|| allowed.into()),
                c(&basis_text(&x.basis, l)),
                if x.source == "js" { "JS" } else { "strace" },
                x.kind,
                c(&x.ops.join(", ")),
                c(&x.targets.join(" / ")),
                cell(place(&x.site, &x.origin, None, l).as_deref()),
                cell(x.pkg.as_deref()),
                cell(x.process.as_deref()),
                c(&x.tests.join(" / ")),
                x.count,
                if x.source == "js" { x.confirmed.to_string() } else { String::new() }
            )
        };
        out.push(l.pick("## Every capture", "## 全キャプチャ一覧").into());
        out.push(String::new());
        out.push(match l {
            Lang::En => format!("{ops} external operations were recorded, the allowed ones included. \"Reason\" is what allowed the operation (pawtrail.snap: an entry of the snapshot); \"strace\" is how many of the JS calls strace also saw the syscall of."),
            Lang::Ja => format!("記録した外部操作 {ops} 件です(許可されたものを含む)。「根拠」はその操作を通したもの(pawtrail.snap はスナップショットの項目)、「strace」は JS の呼び出しの裏の syscall を strace でも確認できた件数です。"),
        });
        out.push(String::new());
        out.push(match l {
            Lang::En => format!("### The tool ({} rows)", tool.len()),
            Lang::Ja => format!("### ツール本体({} 行)", tool.len()),
        });
        out.push(String::new());
        out.push(head.into());
        out.extend(tool.iter().map(|x| row(x)));
        out.push(String::new());
        out.push(match l {
            Lang::En => format!("### The test code (allow.tests, per file, {} rows)", tests.len()),
            Lang::Ja => format!("### テストコード(allow.tests、ファイルごと、{} 行)", tests.len()),
        });
        out.push(String::new());
        out.push(format!("<details><summary>{}</summary>", l.pick("Open", "開く")));
        out.push(String::new());
        out.push(head.into());
        out.extend(tests.iter().map(|x| row(x)));
        out.push(String::new());
        out.push("</details>".into());
        out.push(String::new());
    }
    out.join("\n")
}

/// What a cut stack means for the reader, and what to do about it
fn cut_stacks(lang: Lang) -> &'static str {
    lang.pick(
        "Operations whose origin could not be told because strace could follow their stack only part of the way (judged as operations of a process without the JS hook; for Rust, build with `-C force-frame-pointers=yes` so that it can follow them)",
        "strace がスタックを途中までしか辿れず、発生箇所を決められなかった操作(JS フックの無いプロセスの操作として判定。Rust なら `-C force-frame-pointers=yes` でビルドすると辿れる)",
    )
}

pub const COMMENT_MARKER: &str = "<!-- pawtrail-report -->";
/// GitHub refuses comments over 65,536 characters; the CI job appends a few lines
const LIMIT: usize = 60_000;

fn code(s: Option<&str>) -> String {
    match s {
        Some(s) if !s.is_empty() => format!("`{}`", c(s).replace('`', "'")),
        _ => String::new(),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn comment_markdown(
    tool_name: &str,
    root: &str,
    s: &Summary,
    findings: &[Finding],
    captures: &[Capture],
    manifest: Option<&Manifest>,
    coverage: Option<&[FileCoverage]>,
    lang: Lang,
) -> String {
    let l = lang;
    let failures = findings.iter().filter(|f| f.fail).count();
    let fails: Vec<&Finding> = findings.iter().filter(|f| f.fail && f.rule != "new").collect();
    let unconfirmed: Vec<&Finding> = findings.iter().filter(|f| !f.fail && f.rule != "not-seen").collect();
    let tool: Vec<&Capture> = captures.iter().filter(|c| c.basis != "allow.tests").collect();
    let ops: usize = captures.iter().map(|c| c.count).sum();
    let excl: Vec<(String, &crate::coverage::Ignored)> =
        coverage.unwrap_or(&[]).iter().flat_map(|cv| cv.ignored.iter().map(move |g| (relative(root, &cv.file), g))).collect();
    let by_risk = |lv: &str| excl.iter().filter(|(_, g)| g.risk.as_ref().is_some_and(|r| r.level == lv)).count();
    let mut out: Vec<String> = vec![COMMENT_MARKER.into(), format!("## pawtrail: {tool_name}"), String::new()];
    out.push(match (failures, l) {
        (0, _) => l.pick("**✅ No failures**", "**✅ 失敗はありません**").into(),
        (n, Lang::En) => format!("**❌ Failures: {n}**"),
        (n, Lang::Ja) => format!("**❌ 失敗 {n} 件**"),
    });
    out.push(String::new());
    out.push(l.pick("| Item | Result |", "| 項目 | 結果 |").into());
    out.push("|---|---|".into());
    if let Some(x) = &s.lines {
        out.push(format!("| {} | {} |", l.pick("Lines", "行"), ratio(x.covered, x.total, "", l)));
    }
    if let Some(x) = &s.functions {
        out.push(format!("| {} | {} |", l.pick("Functions", "関数"), ratio(x.covered, x.total, "", l)));
    }
    if let Some(x) = &s.branches {
        out.push(format!("| {} | {} |", l.pick("Branches", "分岐"), ratio(x.covered, x.total, "", l)));
    }
    let test_rows = captures.len() - tool.len();
    out.push(match l {
        Lang::En => format!("| Observed external operations | {ops} (the tool: {} rows, the test code: {test_rows} rows) |", tool.len()),
        Lang::Ja => format!("| 観測した外部操作 | {ops} 件(ツール本体 {} 行、テストコード {test_rows} 行) |", tool.len()),
    });
    out.push(match l {
        Lang::En => format!("| Snapshot | {} entries, {} of them used ({} external operation calls) |", s.entries, s.entries_seen, s.sinks),
        Lang::Ja => format!("| スナップショット | 項目 {} 件、うち使われたもの {} 件(外部操作の呼び出し {} か所) |", s.entries, s.entries_seen, s.sinks),
    });
    if s.cut_stacks > 0 {
        out.push(match l {
            Lang::En => format!("| Stacks | {}: {} |", cut_stacks(l), s.cut_stacks),
            Lang::Ja => format!("| スタック | {}: {} 件 |", cut_stacks(l), s.cut_stacks),
        });
    }
    if let Some(m) = manifest {
        // (the rows of the trust section that fit a summary; the rest is in report.md)
        for (k, v) in trust_rows(m, l).into_iter().filter(|(k, _)| k != l.pick("Snapshot", "スナップショット")) {
            out.push(format!("| {} | {} |", c(&k), c(&v)));
        }
    }
    if coverage.is_some() {
        out.push(match l {
            Lang::En => format!("| Exclusions | {} (high {}, check {}, low {}) |", excl.len(), by_risk("high"), by_risk("review"), by_risk("low")),
            Lang::Ja => format!("| 除外 | {} か所(高 {}、要確認 {}、低 {}) |", excl.len(), by_risk("high"), by_risk("review"), by_risk("low")),
        });
    }
    out.push(String::new());
    // The differences, one level down (the comment's heading is ##). The numbers are this run's: a person runs `pawtrail
    // verify` (or downloads the run's records) before accepting
    out.extend(differences(findings, l).into_iter().map(|line| if line.starts_with("## ") { format!("#{line}") } else { line }));

    if !fails.is_empty() {
        out.push(l.pick("### Other failures", "### ほかの失敗").into());
        out.push(String::new());
        out.push(
            l.pick(
                "| Verdict | Kind | Target (example) | Origin | Via | Test (example) | Count |",
                "| 判定 | 種類 | 宛先(例) | 発生箇所 | 経由 | テスト(例) | 回数 |",
            )
            .into(),
        );
        out.push("|---|---|---|---|---|---|---|".into());
        for f in fails.iter().take(40) {
            out.push(format!(
                "| {}{} | {} | {} | {} | {} | {} | {} |",
                rule_text(f.rule, l),
                f.detail.as_ref().filter(|d| !d.is_empty()).map(|d| paren(&c(&detail_text(d, l)), false, l)).unwrap_or_default(),
                f.kind.as_deref().unwrap_or(""),
                code(f.targets.first().map(|s| s.as_str())),
                code(place(&f.site, &f.origin, None, l).as_deref()),
                cell(f.pkg.as_deref()),
                cell(f.tests.first().map(|s| s.as_str())),
                f.count
            ));
        }
        if fails.len() > 40 {
            out.push(String::new());
            out.push(match l {
                Lang::En => format!("{} more (see report.html)", fails.len() - 40),
                Lang::Ja => format!("ほか {} 件(report.html を参照)", fails.len() - 40),
            });
        }
        out.push(String::new());
    }
    // Where the coverage falls short
    let short: Vec<&FileCoverage> = coverage.unwrap_or(&[]).iter().filter(|cv| !cv.uncovered.is_empty() || !cv.missed.is_empty()).collect();
    if !short.is_empty() {
        out.push(l.pick("### Not reached", "### 通らなかったところ").into());
        out.push(String::new());
        out.push(l.pick("| File | Lines | Functions | Branches | Code that never ran |", "| ファイル | 行 | 関数 | 分岐 | 通らなかった処理 |").into());
        out.push("|---|---|---|---|---|".into());
        for cv in short {
            let list: Vec<String> =
                cv.missed.iter().take(5).map(|m| format!("{}:{} {}", m.line, m.col, m.risk.as_ref().map_or("", |r| risk_text(r.level, l)))).collect();
            let more = cv.missed.len().saturating_sub(5);
            out.push(format!(
                "| {} | {} | {} | {} | {}{} |",
                code(Some(&relative(root, &cv.file))),
                pct(cv.covered, cv.lines),
                pct(cv.functions.covered, cv.functions.total),
                pct(cv.branches.covered, cv.branches.total),
                list.join(l.pick(", ", "、")),
                match (more, l) {
                    (0, _) => String::new(),
                    (n, Lang::En) => format!(", {n} more"),
                    (n, Lang::Ja) => format!(" ほか {n}"),
                }
            ));
        }
        out.push(String::new());
    }
    if !unconfirmed.is_empty() {
        out.push(match l {
            Lang::En => format!("<details><summary>Untested external operation calls ({})</summary>", unconfirmed.len()),
            Lang::Ja => format!("<details><summary>テストされていない外部操作の呼び出し({} 件)</summary>", unconfirmed.len()),
        });
        out.push(String::new());
        out.push(l.pick("| Site | Kind | State |", "| 場所 | 種類 | 状態 |").into());
        out.push("|---|---|---|".into());
        for f in &unconfirmed {
            out.push(format!("| {} | {} | {} |", code(f.site.as_deref()), f.kind.as_deref().unwrap_or(""), rule_text(f.rule, l)));
        }
        out.push(String::new());
        out.push("</details>".into());
        out.push(String::new());
    }
    out.push(match l {
        Lang::En => format!("<details><summary>External operations of the tool ({} rows, the allowed ones included)</summary>", tool.len()),
        Lang::Ja => format!("<details><summary>ツール本体の外部操作({} 行、許可されたものを含む)</summary>", tool.len()),
    });
    out.push(String::new());
    out.push(l.pick("| Verdict | Reason | Kind | Operation | Origin | Count |", "| 可否 | 根拠 | 種類 | 操作 | 発生箇所 | 回数 |").into());
    out.push("|---|---|---|---|---|---|".into());
    for x in &tool {
        out.push(format!(
            "| {} | {} | {} | {} | {} | {} |",
            x.rule.map(|r| format!("❌ {}", rule_text(r, l))).unwrap_or_else(|| l.pick("allowed", "許可").into()),
            c(&basis_text(&x.basis, l)),
            x.kind,
            c(&x.ops.join(", ")),
            code(place(&x.site, &x.origin, x.process.as_deref(), l).as_deref()),
            x.count
        ));
    }
    out.push(String::new());
    out.push("</details>".into());
    out.push(String::new());
    let risky: Vec<&(String, &crate::coverage::Ignored)> = excl.iter().filter(|(_, g)| g.risk.as_ref().is_some_and(|r| r.level != "low")).collect();
    if !risky.is_empty() {
        out.push(match l {
            Lang::En => format!("<details><summary>Exclusions classified \"high\" or \"check\" ({})</summary>", risky.len()),
            Lang::Ja => format!("<details><summary>除外のうち「高」「要確認」({} か所)</summary>", risky.len()),
        });
        out.push(String::new());
        out.push(l.pick("| Classification | Location | Reason for the exclusion |", "| 分類 | 場所 | 除外の理由 |").into());
        out.push("|---|---|---|".into());
        for (file, g) in &risky {
            out.push(format!("| {} | {} | {} |", risk_text(g.risk.as_ref().unwrap().level, l), code(Some(&format!("{file}:{}", g.line))), c(&g.reason)));
        }
        out.push(String::new());
        out.push("</details>".into());
        out.push(String::new());
    }
    let text = out.join("\n");
    let u: Vec<u16> = text.encode_utf16().collect();
    if u.len() > LIMIT {
        String::from_utf16_lossy(&u[..LIMIT]) + l.pick("\n\n… (cut: too long; see report.html)\n", "\n\n…(長すぎるので省略。report.html を参照)\n")
    } else {
        text
    }
}

const REPORT_CSS: &str = include_str!("../assets/report/report.css");
const REPORT_JS: &str = include_str!("../assets/report/report.js");

/// Date#toISOString
pub fn iso_time(t: std::time::SystemTime) -> String {
    let d = t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let secs = d.as_secs() as i64;
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // civil_from_days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z", rem / 3600, rem % 3600 / 60, rem % 60, d.subsec_millis())
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The data the page shows (embedded as JSON)
#[allow(clippy::too_many_arguments)]
pub fn html_data(
    root: &str,
    summary: &Summary,
    findings: &[Finding],
    captures: &[Capture],
    entries: &[SeenEntry],
    manifest: Option<&Manifest>,
    coverage: Option<&[FileCoverage]>,
    lint: &LintResult,
    generated_at: &str,
    lang: Lang,
) -> Value {
    let files: Vec<Value> = coverage
        .unwrap_or(&[])
        .iter()
        .map(|cv| {
            let source = std::fs::read_to_string(&cv.file).unwrap_or_default();
            let lines: Vec<&str> = source.split('\n').collect();
            let ignored: Vec<Value> = cv
                .ignored
                .iter()
                .map(|g| {
                    let mut v = serde_json::to_value(g).unwrap();
                    let code: Vec<&str> = g.lines.iter().map(|&n| lines.get(n - 1).copied().unwrap_or("")).collect();
                    v.as_object_mut().unwrap().insert("code".into(), Value::String(code.join("\n")));
                    v
                })
                .collect();
            let missed: Vec<Value> = cv
                .missed
                .iter()
                .map(|m| {
                    let mut v = serde_json::to_value(m).unwrap();
                    let o = v.as_object_mut().unwrap();
                    o.remove("start");
                    o.remove("end");
                    v
                })
                .collect();
            json!({
                "file": relative(root, &cv.file),
                "lines": cv.lines,
                "covered": cv.covered,
                "functions": cv.functions,
                "branches": cv.branches,
                "uncovered": cv.uncovered,
                "executable": cv.executable,
                "notLoaded": cv.not_loaded,
                "ignored": ignored,
                "missed": missed,
                "sinks": lint.sinks.iter().filter(|k| k.file == cv.file).map(|k| json!({"line": k.line, "kind": k.kind, "api": k.api})).collect::<Vec<_>>(),
                "source": source,
            })
        })
        .collect();
    let mut rule = Map::new();
    for (k, en, ja) in RULES {
        rule.insert(k.into(), Value::String(lang.pick(en, ja).into()));
    }
    let mut class_rule = Map::new();
    for (k, en, ja) in CLASS_RULE_TEXT {
        class_rule.insert(k.into(), Value::String(lang.pick(en, ja).into()));
    }
    // The reason each operation was allowed, in the language of the page (`basis` stays as in report.json)
    let captures: Vec<Value> = captures
        .iter()
        .map(|c| {
            let mut v = serde_json::to_value(c).unwrap();
            v.as_object_mut().unwrap().insert("basisText".into(), Value::String(basis_text(&c.basis, lang)));
            v
        })
        .collect();
    let risk = |level| Value::String(risk_text(level, lang).into());
    json!({
        "lang": lang.tag(),
        "tool": basename(root),
        "generatedAt": generated_at,
        "summary": summary,
        "findings": findings,
        "captures": captures,
        "entries": entries,
        "trust": manifest.map(|m| trust_rows(m, lang)).unwrap_or_default(),
        "manifest": manifest,
        "files": files,
        "text": { "rule": rule, "classRule": class_rule, "risk": { "high": risk("high"), "review": risk("review"), "low": risk("low") } },
    })
}

pub fn render_html(data: &Value) -> String {
    // JSON inside <script>: "<" escaped so that no "</script>" in the data can end the element
    let json = serde_json::to_string(data).unwrap().replace('<', "\\u003c");
    let tool = data["tool"].as_str().unwrap_or("");
    let lang = data["lang"].as_str().unwrap_or("en");
    format!(
        "<!doctype html>\n<html lang=\"{lang}\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>pawtrail: {}</title>\n<style>\n{REPORT_CSS}\n</style>\n</head>\n<body>\n<div id=\"app\"></div>\n<script type=\"application/json\" id=\"data\">{json}</script>\n<script>\n{REPORT_JS}\n</script>\n</body>\n</html>\n",
        escape_html(tool)
    )
}
