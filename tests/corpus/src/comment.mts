// comment.md: a short summary for a pull request comment (the full report is report.html / report.md). The first line is
// a marker, so a CI job can find and update its earlier comment instead of adding another.
import path from 'node:path';
import { RISK_TEXT } from './classify.mts';
import type { FileCoverage } from './coverage.mts';
import { type Capture, type Finding, RULE_TEXT, type Summary } from './verify.mts';

export const COMMENT_MARKER = '<!-- pawtrail-report -->';
/** GitHub refuses comments over 65,536 characters; the CI job appends a few lines */
const LIMIT = 60_000;

const pct = (n: number, d: number) => (d === 0 ? '-' : `${((n / d) * 100).toFixed(1)}%`);
const cell = (s: string | undefined) => (s ?? '').replace(/\|/g, '\\|').replace(/\n/g, ' ');
const code = (s: string | undefined) => (s ? `\`${cell(s).replace(/`/g, "'")}\`` : '');

export function commentMarkdown(input: {
  tool: string;
  root: string;
  summary: Summary;
  findings: Finding[];
  captures: Capture[];
  coverage?: FileCoverage[];
}): string {
  const { summary: s, findings, captures, coverage } = input;
  const fails = findings.filter((f) => f.fail);
  const unconfirmed = findings.filter((f) => !f.fail);
  const tool = captures.filter((c) => c.basis !== 'allow.tests');
  const ops = captures.reduce((n, c) => n + c.count, 0);
  const excl = (coverage ?? []).flatMap((c) => c.ignored.map((g) => ({ ...g, file: path.relative(input.root, c.file) })));
  const byRisk = (lv: string) => excl.filter((g) => g.risk?.level === lv).length;
  const out: string[] = [COMMENT_MARKER, `## pawtrail: ${input.tool}`, ''];
  out.push(fails.length ? `**❌ 失敗 ${fails.length} 件**` : '**✅ 失敗はありません**', '');
  out.push('| 項目 | 結果 |', '|---|---|');
  if (s.lines) out.push(`| 行 | ${pct(s.lines.covered, s.lines.total)}(${s.lines.covered} / ${s.lines.total}) |`);
  if (s.functions) out.push(`| 関数 | ${pct(s.functions.covered, s.functions.total)}(${s.functions.covered} / ${s.functions.total}) |`);
  if (s.branches) out.push(`| 分岐 | ${pct(s.branches.covered, s.branches.total)}(${s.branches.covered} / ${s.branches.total}) |`);
  out.push(`| 観測した外部操作 | ${ops} 件(ツール本体 ${tool.length} 行、テストコード ${captures.length - tool.length} 行) |`);
  out.push(`| 注釈 | ${s.annotations} 件のうちテストで通ったもの ${s.covered} 件(sink ${s.sinks} か所) |`);
  if (coverage) out.push(`| 除外 | ${excl.length} か所(高 ${byRisk('high')}、要確認 ${byRisk('review')}、低 ${byRisk('low')}) |`);
  out.push('');

  if (fails.length) {
    out.push('### 失敗', '', '| 判定 | 種類 | 宛先(例) | 発生箇所 | パッケージ | テスト(例) | 回数 |', '|---|---|---|---|---|---|---|');
    for (const f of fails.slice(0, 40))
      out.push(
        `| ${RULE_TEXT[f.rule]}${f.detail ? `(${cell(f.detail)})` : ''} | ${f.kind ?? ''} | ${code(f.targets[0])} | ${code(f.site ?? (f.origin ? `起動元 ${f.origin}` : undefined))} | ${cell(f.pkg)} | ${cell(f.tests[0])} | ${f.count} |`,
      );
    if (fails.length > 40) out.push('', `ほか ${fails.length - 40} 件(report.html を参照)`);
    out.push('');
  }
  // Where the coverage falls short
  const short = (coverage ?? []).filter((c) => c.uncovered.length || c.missed.length);
  if (short.length) {
    out.push('### 通らなかったところ', '', '| ファイル | 行 | 関数 | 分岐 | 通らなかった処理 |', '|---|---|---|---|---|');
    for (const c of short)
      out.push(
        `| ${code(path.relative(input.root, c.file))} | ${pct(c.covered, c.lines)} | ${pct(c.functions.covered, c.functions.total)} | ${pct(c.branches.covered, c.branches.total)} | ${c.missed
          .slice(0, 5)
          .map((m) => `${m.line}:${m.col} ${m.risk ? RISK_TEXT[m.risk.level] : ''}`)
          .join('、')}${c.missed.length > 5 ? ` ほか ${c.missed.length - 5}` : ''} |`,
      );
    out.push('');
  }
  if (unconfirmed.length) {
    out.push('<details><summary>記録で確かめられなかった注釈(' + unconfirmed.length + ' 件)</summary>', '', '| 注釈 | 種類 | 状態 |', '|---|---|---|');
    for (const f of unconfirmed) out.push(`| ${code(f.site)} | ${f.kind ?? ''} | ${RULE_TEXT[f.rule]} |`);
    out.push('', '</details>', '');
  }
  out.push(`<details><summary>ツール本体の外部操作(${tool.length} 行、許可されたものを含む)</summary>`, '', '| 可否 | 根拠 | 種類 | 操作 | 発生箇所 | 回数 |', '|---|---|---|---|---|---|');
  for (const c of tool)
    out.push(
      `| ${c.rule ? `❌ ${RULE_TEXT[c.rule]}` : '許可'} | ${cell(c.basis)} | ${c.kind} | ${cell(c.ops.join(', '))} | ${code(c.site ?? (c.origin ? `起動元 ${c.origin}` : c.process))} | ${c.count} |`,
    );
  out.push('', '</details>', '');
  const risky = excl.filter((g) => g.risk && g.risk.level !== 'low');
  if (risky.length) {
    out.push(`<details><summary>除外のうち「高」「要確認」(${risky.length} か所)</summary>`, '', '| 分類 | 場所 | 除外の理由 |', '|---|---|---|');
    for (const g of risky) out.push(`| ${RISK_TEXT[g.risk!.level]} | ${code(`${g.file}:${g.line}`)} | ${cell(g.reason)} |`);
    out.push('', '</details>', '');
  }
  let text = out.join('\n');
  if (text.length > LIMIT) text = text.slice(0, LIMIT) + '\n\n…(長すぎるので省略。report.html を参照)\n';
  return text;
}
