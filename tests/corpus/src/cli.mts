#!/usr/bin/env node
// pawtrail <command> [dir] [--out <dir>]
//   lint    check the pawtrail annotations of the sources (no sandbox)
//   run     lint, run the tests in the sandbox while recording, then verify
//   verify  verify the records of an earlier run again
import fs from 'node:fs';
import path from 'node:path';
import { loadConfig } from './config.mts';
import { classify } from './classify.mts';
import { collectCoverage, lineRanges } from './coverage.mts';
import { commentMarkdown } from './comment.mts';
import { renderHtml } from './html.mts';
import { lint, type LintResult } from './lint.mts';
import { expand, type Vars } from './patterns.mts';
import { prepareRun, runPaths, runSandboxed } from './run.mts';
import { canon, defaultVars, markdown, readHookLogs, readStrace, verify } from './verify.mts';

const USAGE = `usage: pawtrail <lint|run|verify> [dir] [--out <dir>]

  lint    check the pawtrail annotations of the sources (no sandbox)
  run     lint, run the tests in the sandbox while recording, then verify
  verify  verify the records of an earlier run again

dir is the directory with pawtrail.json (default: the current directory).
--out is where the records and the report go (default: <dir>/.pawtrail).`;

function printLint(r: LintResult, root: string): void {
  for (const i of r.issues) console.log(`${path.relative(root, i.file)}:${i.line}: ${i.message}`);
  console.log(`lint: ${r.files.length} file(s), ${r.sinks.length} sink(s), ${r.annotations.length} annotation(s), ${r.issues.length} problem(s)`);
}

/** Annotations may only use the built-in variables and the ones defined in pawtrail.json */
function checkVariables(l: LintResult, vars: Vars): void {
  for (const a of l.annotations)
    for (const pat of a.patterns) {
      try {
        expand(pat, vars);
      } catch (e) {
        l.issues.push({ file: a.file, line: a.line, message: `pawtrail: ${(e as Error).message} (define it in pawtrail.json "vars")` });
      }
    }
}

function main(argv: string[]): number {
  const [cmd, ...rest] = argv;
  let dir = '.';
  let out: string | undefined;
  for (let i = 0; i < rest.length; i++) {
    if (rest[i] === '--out') out = rest[++i];
    else if (rest[i].startsWith('-')) throw new Error(`unknown option ${rest[i]}\n\n${USAGE}`);
    else dir = rest[i];
  }
  if (!cmd || cmd === '-h' || cmd === '--help') {
    console.log(USAGE);
    return cmd ? 0 : 2;
  }
  if (!['lint', 'run', 'verify'].includes(cmd)) throw new Error(`unknown command ${cmd}\n\n${USAGE}`);
  const config = loadConfig(dir);
  let p = runPaths(canon(path.resolve(out ?? path.join(config.root, '.pawtrail'))));
  if (cmd === 'run') p = prepareRun(p);
  const vars = defaultVars(config, p);
  const l = lint(config.root, config.sources);
  checkVariables(l, vars);
  printLint(l, config.root);
  if (cmd === 'lint') return l.issues.length ? 1 : 0;

  let exitCode: number | undefined;
  if (cmd === 'run') {
    exitCode = runSandboxed(config, p, vars);
    // pawtrail: fs.write ** -- the output directory given with --out
    fs.writeFileSync(path.join(p.out, 'exit-code'), String(exitCode));
  } else {
    const f = path.join(p.out, 'exit-code');
    if (fs.existsSync(f)) exitCode = Number(fs.readFileSync(f, 'utf8'));
  }
  const coverage = fs.existsSync(p.coverage) ? collectCoverage(p.coverage, l.files) : undefined;
  if (coverage) classify(coverage, l, new Map(l.files.map((f) => [f, fs.readFileSync(f, 'utf8')])));
  const { findings, captures, summary } = verify({
    config,
    lint: l,
    hook: readHookLogs(p.hook),
    strace: readStrace(p.strace, config.root),
    vars,
    ownPaths: [p.hook, p.strace, p.coverage, path.join(p.out, 'tmpdir'), path.join(p.out, 'exit-code'), path.join(p.out, 'report.md'), path.join(p.out, 'report.json'), path.join(p.out, 'report.html'), path.join(p.out, 'comment.md')],
    exitCode,
    coverage,
  });
  const md = markdown(findings, summary, captures, coverage, l, config.root);
  // pawtrail: fs.write ** -- the output directory given with --out
  fs.writeFileSync(path.join(p.out, 'report.md'), md);
  // pawtrail: fs.write ** -- the output directory given with --out
  fs.writeFileSync(path.join(p.out, 'report.json'), JSON.stringify({ summary, findings, captures, coverage: coverage?.map((c) => ({ ...c, file: path.relative(config.root, c.file) })) }, null, 2) + '\n');
  // pawtrail: fs.write ** -- the output directory given with --out
  fs.writeFileSync(path.join(p.out, 'comment.md'), commentMarkdown({ tool: path.basename(config.root), root: config.root, summary, findings, captures, coverage }));
  // pawtrail: fs.write ** -- the output directory given with --out
  fs.writeFileSync(path.join(p.out, 'report.html'), renderHtml({ root: config.root, summary, findings, captures, coverage, lint: l, generatedAt: new Date() }));
  console.log(`\n${markdown(findings, summary)}\nreport: ${path.join(p.out, 'report.html')} (also report.md, report.json)`);
  // When the coverage is below the minimum, say where (the CI log is often all one has)
  if (coverage && findings.some((f) => f.rule === 'coverage-below')) {
    console.log('Not covered:');
    for (const c of coverage) {
      const name = path.relative(config.root, c.file);
      if (c.uncovered.length) console.log(`  ${name}: lines ${lineRanges(c.uncovered, 1000)}`);
      for (const m of c.missed) console.log(`  ${name}:${m.line}:${m.col}: ${m.kind}${m.name ? ` ${m.name}` : ''}: ${m.code}`);
    }
  }
  return l.issues.length || findings.some((f) => f.fail) ? 1 : 0;
}

try {
  process.exitCode = main(process.argv.slice(2));
} catch (e) {
  console.error(`pawtrail: ${(e as Error).message}`);
  process.exitCode = 2;
}
