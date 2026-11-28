// report.html: one self-contained page (no network) with the observed operations, the exclusions and a coverage view,
// all filterable and sortable. The data is embedded as JSON; the page's script and style are in src/report/.
import fs from 'node:fs';
import path from 'node:path';
import { RISK_TEXT, RULE_TEXT as CLASS_RULE_TEXT } from './classify.mts';
import type { FileCoverage } from './coverage.mts';
import type { LintResult } from './lint.mts';
import { type Capture, type Finding, RULE_TEXT, type Summary } from './verify.mts';

export interface HtmlInput {
  /** The audited tool's directory */
  root: string;
  summary: Summary;
  findings: Finding[];
  captures: Capture[];
  coverage?: FileCoverage[];
  lint: LintResult;
  generatedAt: Date;
}

const asset = (name: string) => fs.readFileSync(new URL(`./report/${name}`, import.meta.url), 'utf8');

export function renderHtml(input: HtmlInput): string {
  const rel = (f: string) => path.relative(input.root, f);
  const files = (input.coverage ?? []).map((c) => {
    const source = fs.readFileSync(c.file, 'utf8');
    const lines = source.split('\n');
    return {
      file: rel(c.file),
      lines: c.lines,
      covered: c.covered,
      functions: c.functions,
      branches: c.branches,
      uncovered: c.uncovered,
      executable: c.executable,
      notLoaded: c.notLoaded,
      ignored: c.ignored.map((g) => ({ ...g, code: g.lines.map((n) => lines[n - 1] ?? '').join('\n') })),
      missed: c.missed.map(({ start: _s, end: _e, ...m }) => m),
      sinks: input.lint.sinks.filter((k) => k.file === c.file).map((k) => ({ line: k.line, kind: k.kind, api: k.api })),
      annotations: input.lint.annotations
        .filter((a) => a.file === c.file)
        .map((a) => ({ line: a.line, start: a.start, end: a.end, kind: a.kind, patterns: a.patterns, reason: a.reason })),
      source,
    };
  });
  const data = {
    tool: path.basename(input.root),
    generatedAt: input.generatedAt.toISOString(),
    summary: input.summary,
    findings: input.findings,
    captures: input.captures,
    files,
    text: { rule: RULE_TEXT, classRule: CLASS_RULE_TEXT, risk: RISK_TEXT },
  };
  // JSON inside <script>: "<" escaped so that no "</script>" in the data can end the element
  const json = JSON.stringify(data).replace(/</g, '\\u003c');
  return `<!doctype html>
<html lang="ja">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>pawtrail: ${escapeHtml(data.tool)}</title>
<style>
${asset('report.css')}
</style>
</head>
<body>
<div id="app"></div>
<script type="application/json" id="data">${json}</script>
<script>
${asset('report.js')}
</script>
</body>
</html>
`;
}

function escapeHtml(s: string): string {
  return s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]!);
}
