// Writes the golden files of the Rust tests (tests/golden/) with the TypeScript implementation frozen in this directory.
// Run once, when the Rust implementation took over: node tests/corpus/gen-golden.mts (needs typescript in node_modules).
import fs from 'node:fs';
import path from 'node:path';
import ts from 'typescript';
import { classify } from './src/classify.mts';
import type { FileCoverage } from './src/coverage.mts';
import { lintFile } from './src/lint.mts';

const here = path.dirname(new URL(import.meta.url).pathname);
const root = path.resolve(here, '..');
const files: string[] = [];
const walk = (d: string) => {
  for (const e of fs.readdirSync(d).sort()) {
    const p = path.join(d, e);
    if (fs.statSync(p).isDirectory()) walk(p);
    else if (/\.(m|c)?[jt]sx?$/.test(e)) files.push(p);
  }
};
walk(path.join(root, 'corpus'));
walk(path.join(root, 'fixtures'));
const rel = (f: string) => path.relative(root, f);

// Function and block ranges from the syntax tree (an approximation of V8's blocks; methods also from their parameter list)
function treeRanges(file: string, text: string) {
  const sf = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true);
  const out: { start: number; end: number; kind: 'function' | 'branch' }[] = [];
  const visit = (n: ts.Node) => {
    if (ts.isFunctionLike(n) && 'body' in n && n.body) {
      out.push({ start: n.getStart(sf), end: n.getEnd(), kind: 'function' });
      const paren = text.indexOf('(', n.getStart(sf));
      if (paren >= 0 && paren < (n.body as ts.Node).getStart(sf)) out.push({ start: paren, end: n.getEnd(), kind: 'function' });
    } else if (ts.isBlock(n) || ts.isCaseClause(n)) out.push({ start: n.getStart(sf), end: n.getEnd(), kind: 'branch' });
    else if (ts.isConditionalExpression(n)) {
      out.push({ start: n.whenTrue.getStart(sf), end: n.whenTrue.getEnd(), kind: 'branch' });
      out.push({ start: n.whenFalse.getStart(sf), end: n.whenFalse.getEnd(), kind: 'branch' });
    } else if (ts.isBinaryExpression(n) && [ts.SyntaxKind.AmpersandAmpersandToken, ts.SyntaxKind.BarBarToken, ts.SyntaxKind.QuestionQuestionToken].includes(n.operatorToken.kind))
      out.push({ start: n.right.getStart(sf), end: n.right.getEnd(), kind: 'branch' });
    n.forEachChild(visit);
  };
  sf.forEachChild(visit);
  return out;
}

const lint: unknown[] = [];
const cls: unknown[] = [];
const sinks = [];
for (const f of files) {
  const text = fs.readFileSync(f, 'utf8');
  const r = lintFile(f, text);
  sinks.push(...r.sinks);
  lint.push({
    file: rel(f),
    sinks: r.sinks.map((s) => [s.line, s.kind, s.api]),
    annotations: r.annotations.map((a) => [a.line, a.kind, a.patterns, a.reason, a.start, a.end]),
    issues: r.issues.map((i) => [i.line, i.message]),
  });
}
for (const f of files) {
  const text = fs.readFileSync(f, 'utf8');
  const n = text.split('\n').length;
  const ignored: { line: number; lines: number[]; reason: string }[] = [];
  for (let i = 1; i <= n; i++) ignored.push({ line: 0, lines: [i], reason: '' });
  for (let i = 1; i + 2 <= n; i++) ignored.push({ line: 0, lines: [i, i + 1, i + 2], reason: '' });
  const missed = treeRanges(f, text).map((m) => ({ line: 0, col: 0, code: '', ...m }));
  const c: FileCoverage = { file: f, lines: 0, covered: 0, uncovered: [], executable: [], notLoaded: false, ignored, problems: [], functions: { total: 0, covered: 0 }, branches: { total: 0, covered: 0 }, missed };
  classify([c], { files, sinks, annotations: [], issues: [] }, new Map([[f, text]]));
  cls.push({ file: rel(f), missed: c.missed.map((m) => [m.start, m.end, m.kind, m.risk!.level, m.risk!.rule]), ignored: c.ignored.map((g) => `${g.risk!.level} ${g.risk!.rule}`) });
}
const line = (x: unknown) => JSON.stringify(x);
// pawtrail: fs.write ** -- the golden files
fs.writeFileSync(path.join(root, 'golden', 'lint.json'), '[\n' + lint.map(line).join(',\n') + '\n]\n');
// pawtrail: fs.write ** -- the golden files
fs.writeFileSync(path.join(root, 'golden', 'classify.json'), '[\n' + cls.map(line).join(',\n') + '\n]\n');
console.log(`${files.length} files`);
