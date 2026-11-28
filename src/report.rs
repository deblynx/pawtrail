//! The reports: report.md, comment.md (a short summary for a pull request comment) and report.html (one self-contained
//! page; its script and style are in assets/report/, the data is embedded as JSON).

use crate::classify::{risk_text, rule_text as class_rule_text, RULE_TEXT as CLASS_RULE_TEXT};
use crate::coverage::{line_ranges, FileCoverage};
use crate::lint::LintResult;
use crate::util::{basename, js_cmp, relative, to_fixed1};
use crate::verify::{rule_text, Capture, Finding, Summary, RULES};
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

fn place(site: &Option<String>, origin: &Option<String>, fallback: Option<&str>) -> Option<String> {
    site.clone().or_else(|| origin.as_ref().filter(|o| !o.is_empty()).map(|o| format!("起動元 {o}"))).or_else(|| fallback.map(String::from))
}

pub fn markdown(
    findings: &[Finding],
    summary: &Summary,
    captures: &[Capture],
    coverage: Option<&[FileCoverage]>,
    lint: Option<&LintResult>,
    root: &str,
) -> String {
    let fails: Vec<&Finding> = findings.iter().filter(|f| f.fail).collect();
    let reports: Vec<&Finding> = findings.iter().filter(|f| !f.fail).collect();
    let mut out: Vec<String> = vec!["# pawtrail の結果".into(), String::new()];
    out.push(if fails.is_empty() { "**失敗はありません**".into() } else { format!("**失敗: {} 件**", fails.len()) });
    out.push(String::new());
    out.push(format!(
        "- 記録: JS フック {} 件、strace {} 件(プロセス {}、うち JS フックあり {})",
        summary.hook_events, summary.strace_events, summary.processes, summary.hooked_processes
    ));
    out.push(format!("- sink {} か所、実行時に確かめられる注釈 {} 件のうち、テストで通ったもの {} 件", summary.sinks, summary.annotations, summary.covered));
    if let Some(l) = &summary.lines {
        out.push(format!("- 行カバレッジ(全プロセス): {}({} / {} 行)", pct(l.covered, l.total), l.covered, l.total));
    }
    if let (Some(f), Some(b)) = (&summary.functions, &summary.branches) {
        out.push(format!("- 関数: {}({} / {})、分岐: {}({} / {})", pct(f.covered, f.total), f.covered, f.total, pct(b.covered, b.total), b.covered, b.total));
    }
    if summary.cut_stacks > 0 {
        out.push(format!("- {CUT_STACKS}: {} 件", summary.cut_stacks));
    }
    out.push(String::new());
    if !fails.is_empty() {
        out.push("## 失敗".into());
        out.push(String::new());
        out.push("| 判定 | 種類 | 操作 | 宛先 | 発生箇所 | パッケージ | プロセス | テスト | 回数 |".into());
        out.push("|---|---|---|---|---|---|---|---|---|".into());
        for f in &fails {
            out.push(format!(
                "| {}{} | {} | {} | {} | {} | {} | {} | {} | {} |",
                rule_text(f.rule),
                f.detail.as_ref().filter(|d| !d.is_empty()).map(|d| format!(" ({})", c(d))).unwrap_or_default(),
                f.kind.as_deref().unwrap_or(""),
                cell(f.op.as_deref()),
                c(&f.targets.join(" / ")),
                cell(place(&f.site, &f.origin, None).as_deref()),
                cell(f.pkg.as_deref()),
                cell(f.process.as_deref()),
                c(&f.tests.join(" / ")),
                f.count
            ));
        }
        out.push(String::new());
    }
    if !reports.is_empty() {
        out.push("## 報告: 記録で確かめられなかった注釈".into());
        out.push(String::new());
        out.push("| 注釈 | 種類 | パターン | 状態 |".into());
        out.push("|---|---|---|---|".into());
        for f in &reports {
            out.push(format!(
                "| {} | {} | {} | {} |",
                cell(f.site.as_deref()),
                f.kind.as_deref().unwrap_or("undefined"),
                cell(f.detail.as_deref()),
                rule_text(f.rule)
            ));
        }
        out.push(String::new());
    }
    if let Some(coverage) = coverage.filter(|c| !c.is_empty()) {
        out.push("## カバレッジ".into());
        out.push(String::new());
        out.push("テストを走らせたすべてのプロセス(子プロセス・Worker を含む)のカバレッジを合わせたものです。「分岐」は V8 のブロック(if/else、?:、&&・||・?? の右側、catch、ループの本体など)。「sink」は外部操作の箇所のうち、通らなかったもの / 全体です。".into());
        out.push(String::new());
        out.push("| ファイル | 行 | 関数 | 分岐 | sink | 通らなかった行 | 除外した行 |".into());
        out.push("|---|---|---|---|---|---|---|".into());
        for cv in coverage {
            let sinks: Vec<_> = lint.map(|l| l.sinks.iter().filter(|k| k.file == cv.file).collect()).unwrap_or_default();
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
                        format!("({} 行)", missed.iter().map(|k| k.line.to_string()).collect::<Vec<_>>().join(", "))
                    }
                )
            };
            let ignored: usize = cv.ignored.iter().map(|g| g.lines.len()).sum();
            out.push(format!(
                "| {} | {} | {} | {} | {} | {} | {} |",
                c(&name),
                if cv.not_loaded { "読み込まれていない".into() } else { pct(cv.covered, cv.lines) },
                pct(cv.functions.covered, cv.functions.total),
                pct(cv.branches.covered, cv.branches.total),
                sink_cell,
                c(&line_ranges(&cv.uncovered, 12)),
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
        let count = |l: &str| missed.iter().filter(|m| lv(m.1) == l).count();
        out.push(format!("### 通らなかった処理({} 件: 高 {}、要確認 {}、低 {})", missed.len(), count("high"), count("review"), count("low")));
        out.push(String::new());
        if !missed.is_empty() {
            out.push("どのプロセスでも一度も呼ばれなかった関数と、一度も通らなかった分岐(if/else、?:、&&・||・?? の右側、catch など)です。外側が通らなかったものだけを出します(その中は出さない)。「分類」はコードの形だけで決める汎用の静的ルールです: **高** は外部操作(sink)か抜け道を含む、**要確認** は関数呼び出し・外の状態の書き換え・ループ・await を含む、**低** は値を返すだけ・制御だけ・例外を投げるだけ・ローカル変数だけ・空。".into());
            out.push(String::new());
            out.push("| 分類 | 場所 | 種類 | 理由 | コード |".into());
            out.push("|---|---|---|---|---|".into());
            for (file, m) in &missed {
                out.push(format!(
                    "| {} | {} | {} | {} | `{}` |",
                    m.risk.as_ref().map_or("", |r| risk_text(r.level)),
                    c(&format!("{file}:{}:{}", m.line, m.col)),
                    if m.kind == "function" { format!("関数{}", m.name.as_ref().map(|n| format!(" {}", c(n))).unwrap_or_default()) } else { "分岐".into() },
                    m.risk.as_ref().map_or("", |r| class_rule_text(r.rule)),
                    c(&m.code.replace('`', "'"))
                ));
            }
        } else {
            out.push("ありません。".into());
        }
        out.push(String::new());
        let ex: Vec<(String, &crate::coverage::Ignored)> =
            coverage.iter().flat_map(|cv| cv.ignored.iter().map(move |g| (relative(root, &cv.file), g))).collect();
        if !ex.is_empty() {
            out.push(format!("### カバレッジから除外した行({} 箇所)", ex.len()));
            out.push(String::new());
            out.push("| 分類 | 場所 | 除外した行 | 除外の理由 | 分類の理由 |".into());
            out.push("|---|---|---|---|---|".into());
            for (file, g) in &ex {
                out.push(format!(
                    "| {} | {} | {} | {} | {} |",
                    g.risk.as_ref().map_or("", |r| risk_text(r.level)),
                    c(&format!("{file}:{}", g.line)),
                    c(&line_ranges(&g.lines, 12)),
                    c(&g.reason),
                    g.risk.as_ref().map_or("", |r| class_rule_text(r.rule))
                ));
            }
            out.push(String::new());
        }
    }
    if !captures.is_empty() {
        let ops: usize = captures.iter().map(|c| c.count).sum();
        let tool: Vec<&Capture> = captures.iter().filter(|c| c.basis != "allow.tests").collect();
        let tests: Vec<&Capture> = captures.iter().filter(|c| c.basis == "allow.tests").collect();
        let head = "| 判定 | 根拠 | 記録 | 種類 | 操作 | 宛先(例) | 発生箇所 | パッケージ | プロセス | テスト(例) | 回数 | strace |\n|---|---|---|---|---|---|---|---|---|---|---|---|";
        let row = |x: &Capture| {
            format!(
                "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                x.rule.map(|r| format!("**失敗**: {}", rule_text(r))).unwrap_or_else(|| "許可".into()),
                c(&x.basis),
                if x.source == "js" { "JS" } else { "strace" },
                x.kind,
                c(&x.ops.join(", ")),
                c(&x.targets.join(" / ")),
                cell(place(&x.site, &x.origin, None).as_deref()),
                cell(x.pkg.as_deref()),
                cell(x.process.as_deref()),
                c(&x.tests.join(" / ")),
                x.count,
                if x.source == "js" { x.confirmed.to_string() } else { String::new() }
            )
        };
        out.push("## 全キャプチャ一覧".into());
        out.push(String::new());
        out.push(format!("記録した外部操作 {ops} 件です(許可されたものを含む)。「根拠」はその操作を通した注釈・設定、「strace」は JS の呼び出しの裏の syscall を strace でも確認できた件数です。"));
        out.push(String::new());
        out.push(format!("### ツール本体({} 行)", tool.len()));
        out.push(String::new());
        out.push(head.into());
        out.extend(tool.iter().map(|x| row(x)));
        out.push(String::new());
        out.push(format!("### テストコード(allow.tests、ファイルごと、{} 行)", tests.len()));
        out.push(String::new());
        out.push("<details><summary>開く</summary>".into());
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
const CUT_STACKS: &str = "strace がスタックを途中までしか辿れず、発生箇所を決められなかった操作(JS フックの無いプロセスの操作として判定。Rust なら `-C force-frame-pointers=yes` でビルドすると辿れる)";

pub const COMMENT_MARKER: &str = "<!-- pawtrail-report -->";
/// GitHub refuses comments over 65,536 characters; the CI job appends a few lines
const LIMIT: usize = 60_000;

fn code(s: Option<&str>) -> String {
    match s {
        Some(s) if !s.is_empty() => format!("`{}`", c(s).replace('`', "'")),
        _ => String::new(),
    }
}

pub fn comment_markdown(tool_name: &str, root: &str, s: &Summary, findings: &[Finding], captures: &[Capture], coverage: Option<&[FileCoverage]>) -> String {
    let fails: Vec<&Finding> = findings.iter().filter(|f| f.fail).collect();
    let unconfirmed: Vec<&Finding> = findings.iter().filter(|f| !f.fail).collect();
    let tool: Vec<&Capture> = captures.iter().filter(|c| c.basis != "allow.tests").collect();
    let ops: usize = captures.iter().map(|c| c.count).sum();
    let excl: Vec<(String, &crate::coverage::Ignored)> =
        coverage.unwrap_or(&[]).iter().flat_map(|cv| cv.ignored.iter().map(move |g| (relative(root, &cv.file), g))).collect();
    let by_risk = |lv: &str| excl.iter().filter(|(_, g)| g.risk.as_ref().is_some_and(|r| r.level == lv)).count();
    let mut out: Vec<String> = vec![COMMENT_MARKER.into(), format!("## pawtrail: {tool_name}"), String::new()];
    out.push(if fails.is_empty() { "**✅ 失敗はありません**".into() } else { format!("**❌ 失敗 {} 件**", fails.len()) });
    out.push(String::new());
    out.push("| 項目 | 結果 |".into());
    out.push("|---|---|".into());
    if let Some(l) = &s.lines {
        out.push(format!("| 行 | {}({} / {}) |", pct(l.covered, l.total), l.covered, l.total));
    }
    if let Some(f) = &s.functions {
        out.push(format!("| 関数 | {}({} / {}) |", pct(f.covered, f.total), f.covered, f.total));
    }
    if let Some(b) = &s.branches {
        out.push(format!("| 分岐 | {}({} / {}) |", pct(b.covered, b.total), b.covered, b.total));
    }
    out.push(format!("| 観測した外部操作 | {ops} 件(ツール本体 {} 行、テストコード {} 行) |", tool.len(), captures.len() - tool.len()));
    out.push(format!("| 注釈 | {} 件のうちテストで通ったもの {} 件(sink {} か所) |", s.annotations, s.covered, s.sinks));
    if s.cut_stacks > 0 {
        out.push(format!("| スタック | {CUT_STACKS}: {} 件 |", s.cut_stacks));
    }
    if coverage.is_some() {
        out.push(format!("| 除外 | {} か所(高 {}、要確認 {}、低 {}) |", excl.len(), by_risk("high"), by_risk("review"), by_risk("low")));
    }
    out.push(String::new());

    if !fails.is_empty() {
        out.push("### 失敗".into());
        out.push(String::new());
        out.push("| 判定 | 種類 | 宛先(例) | 発生箇所 | パッケージ | テスト(例) | 回数 |".into());
        out.push("|---|---|---|---|---|---|---|".into());
        for f in fails.iter().take(40) {
            out.push(format!(
                "| {}{} | {} | {} | {} | {} | {} | {} |",
                rule_text(f.rule),
                f.detail.as_ref().filter(|d| !d.is_empty()).map(|d| format!("({})", c(d))).unwrap_or_default(),
                f.kind.as_deref().unwrap_or(""),
                code(f.targets.first().map(|s| s.as_str())),
                code(place(&f.site, &f.origin, None).as_deref()),
                cell(f.pkg.as_deref()),
                cell(f.tests.first().map(|s| s.as_str())),
                f.count
            ));
        }
        if fails.len() > 40 {
            out.push(String::new());
            out.push(format!("ほか {} 件(report.html を参照)", fails.len() - 40));
        }
        out.push(String::new());
    }
    // Where the coverage falls short
    let short: Vec<&FileCoverage> = coverage.unwrap_or(&[]).iter().filter(|cv| !cv.uncovered.is_empty() || !cv.missed.is_empty()).collect();
    if !short.is_empty() {
        out.push("### 通らなかったところ".into());
        out.push(String::new());
        out.push("| ファイル | 行 | 関数 | 分岐 | 通らなかった処理 |".into());
        out.push("|---|---|---|---|---|".into());
        for cv in short {
            let list: Vec<String> =
                cv.missed.iter().take(5).map(|m| format!("{}:{} {}", m.line, m.col, m.risk.as_ref().map_or("", |r| risk_text(r.level)))).collect();
            out.push(format!(
                "| {} | {} | {} | {} | {}{} |",
                code(Some(&relative(root, &cv.file))),
                pct(cv.covered, cv.lines),
                pct(cv.functions.covered, cv.functions.total),
                pct(cv.branches.covered, cv.branches.total),
                list.join("、"),
                if cv.missed.len() > 5 { format!(" ほか {}", cv.missed.len() - 5) } else { String::new() }
            ));
        }
        out.push(String::new());
    }
    if !unconfirmed.is_empty() {
        out.push(format!("<details><summary>記録で確かめられなかった注釈({} 件)</summary>", unconfirmed.len()));
        out.push(String::new());
        out.push("| 注釈 | 種類 | 状態 |".into());
        out.push("|---|---|---|".into());
        for f in &unconfirmed {
            out.push(format!("| {} | {} | {} |", code(f.site.as_deref()), f.kind.as_deref().unwrap_or(""), rule_text(f.rule)));
        }
        out.push(String::new());
        out.push("</details>".into());
        out.push(String::new());
    }
    out.push(format!("<details><summary>ツール本体の外部操作({} 行、許可されたものを含む)</summary>", tool.len()));
    out.push(String::new());
    out.push("| 可否 | 根拠 | 種類 | 操作 | 発生箇所 | 回数 |".into());
    out.push("|---|---|---|---|---|---|".into());
    for x in &tool {
        out.push(format!(
            "| {} | {} | {} | {} | {} | {} |",
            x.rule.map(|r| format!("❌ {}", rule_text(r))).unwrap_or_else(|| "許可".into()),
            c(&x.basis),
            x.kind,
            c(&x.ops.join(", ")),
            code(place(&x.site, &x.origin, x.process.as_deref()).as_deref()),
            x.count
        ));
    }
    out.push(String::new());
    out.push("</details>".into());
    out.push(String::new());
    let risky: Vec<&(String, &crate::coverage::Ignored)> = excl.iter().filter(|(_, g)| g.risk.as_ref().is_some_and(|r| r.level != "low")).collect();
    if !risky.is_empty() {
        out.push(format!("<details><summary>除外のうち「高」「要確認」({} か所)</summary>", risky.len()));
        out.push(String::new());
        out.push("| 分類 | 場所 | 除外の理由 |".into());
        out.push("|---|---|---|".into());
        for (file, g) in &risky {
            out.push(format!("| {} | {} | {} |", risk_text(g.risk.as_ref().unwrap().level), code(Some(&format!("{file}:{}", g.line))), c(&g.reason)));
        }
        out.push(String::new());
        out.push("</details>".into());
        out.push(String::new());
    }
    let text = out.join("\n");
    let u: Vec<u16> = text.encode_utf16().collect();
    if u.len() > LIMIT {
        String::from_utf16_lossy(&u[..LIMIT]) + "\n\n…(長すぎるので省略。report.html を参照)\n"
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
pub fn html_data(
    root: &str,
    summary: &Summary,
    findings: &[Finding],
    captures: &[Capture],
    coverage: Option<&[FileCoverage]>,
    lint: &LintResult,
    generated_at: &str,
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
                "annotations": lint.annotations.iter().filter(|a| a.file == cv.file).map(|a| json!({
                    "line": a.line, "start": a.start, "end": a.end, "kind": a.kind, "patterns": a.patterns, "reason": a.reason
                })).collect::<Vec<_>>(),
                "source": source,
            })
        })
        .collect();
    let mut rule = Map::new();
    for (k, v) in RULES {
        rule.insert(k.into(), Value::String(v.into()));
    }
    let mut class_rule = Map::new();
    for (k, v) in CLASS_RULE_TEXT {
        class_rule.insert(k.into(), Value::String(v.into()));
    }
    json!({
        "tool": basename(root),
        "generatedAt": generated_at,
        "summary": summary,
        "findings": findings,
        "captures": captures,
        "files": files,
        "text": { "rule": rule, "classRule": class_rule, "risk": { "high": "高", "review": "要確認", "low": "低" } },
    })
}

pub fn render_html(data: &Value) -> String {
    // JSON inside <script>: "<" escaped so that no "</script>" in the data can end the element
    let json = serde_json::to_string(data).unwrap().replace('<', "\\u003c");
    let tool = data["tool"].as_str().unwrap_or("");
    format!(
        "<!doctype html>\n<html lang=\"ja\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>pawtrail: {}</title>\n<style>\n{REPORT_CSS}\n</style>\n</head>\n<body>\n<div id=\"app\"></div>\n<script type=\"application/json\" id=\"data\">{json}</script>\n<script>\n{REPORT_JS}\n</script>\n</body>\n</html>\n",
        escape_html(tool)
    )
}
