import assert from 'node:assert/strict';
import { test } from 'node:test';
import { lintFile, parseAnnotationText } from '../src/lint.mts';
import { matches } from '../src/patterns.mts';
import { packageOf, parseStack } from '../src/stack.mts';
import { cstring, parseStrace } from '../src/strace.mts';

const vars = { tmp: '/t', home: '/h', node: '/usr/bin/node', repo: '/t/*' };

test('patterns: paths, variables, net and exec', () => {
  assert.ok(matches('fs.write', '{tmp}/**', '/t/a/b', vars));
  assert.ok(matches('fs.write', '{tmp}/**', '/t', vars), 'dir/** matches the directory itself');
  assert.ok(!matches('fs.write', '{tmp}/**', '/tx/a', vars));
  assert.ok(matches('fs.write', '{tmp}/*.txt', '/t/a.txt', vars));
  assert.ok(!matches('fs.write', '{tmp}/*.txt', '/t/d/a.txt', vars));
  assert.ok(matches('fs.write', '{repo}/**', '/t/x-1/docs/a.svg', vars), 'variables may hold globs');
  assert.ok(matches('net', '127.0.0.1:*', '127.0.0.1:8080', vars));
  assert.ok(!matches('net', '127.0.0.1:*', '10.0.0.1:8080', vars));
  assert.ok(matches('net', 'unix:{tmp}/**', 'unix:/t/s.sock', vars));
  assert.ok(matches('exec', '{node}', '/usr/bin/node', vars));
  assert.ok(matches('exec', 'git', '/usr/local/bin/git', vars), 'a bare name matches the basename');
  assert.throws(() => matches('fs.write', '{nope}/**', '/x', vars), /unknown variable \{nope\}/);
});

test('stack: frames, file URLs, async frames and packages', () => {
  const frames = parseStack(
    [
      'Error',
      '    at Object.connect (node:net:246:17)',
      '    at fetch (/r/node_modules/undici/index.js:155:10)',
      '    at async load (file:///r/src/a%20b.mts:12:3)',
      '    at /r/src/c.mts:1:2',
    ].join('\n'),
  );
  assert.deepEqual(frames.map((f) => [f.file, f.line, !!f.async]), [
    ['node:net', 246, false],
    ['/r/node_modules/undici/index.js', 155, false],
    ['/r/src/a b.mts', 12, true],
    ['/r/src/c.mts', 1, false],
  ]);
  assert.equal(packageOf('/r/node_modules/undici/lib/x.js'), 'undici');
  assert.equal(packageOf('/r/node_modules/a/node_modules/@scope/b/x.js'), '@scope/b');
  assert.equal(packageOf('/r/src/x.mts'), undefined);
});

test('strace: writes, resumed calls, threads, processes and sockets', () => {
  assert.equal(cstring('a\\346\\227\\245\\x41\\"'), 'a日A"');
  const log = [
    '100  execve("/usr/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0',
    '100  clone3({flags=CLONE_VM|CLONE_FS|CLONE_THREAD|CLONE_SIGHAND, exit_signal=0}, 88) = 101',
    '101  openat(AT_FDCWD</w>, "out/a.txt", O_WRONLY|O_CREAT|O_TRUNC|O_CLOEXEC, 0666 <unfinished ...>',
    '100  openat(AT_FDCWD</w>, "src/x.mts", O_RDONLY|O_CLOEXEC) = 5</w/src/x.mts>',
    '101  <... openat resumed>) = 21</w/out/a.txt>',
    '100  openat(AT_FDCWD</w>, "\\346\\227\\245.txt", O_WRONLY|O_CREAT, 0666) = 6</w/\\346\\227\\245.txt>',
    '100  mkdir("rel/dir", 0777) = -1 EROFS (Read-only file system)',
    '100  renameat2(AT_FDCWD</w>, "a.tmp", AT_FDCWD</w>, "b", 0) = 0',
    '100  connect(22<socket:[1]>, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("192.0.2.1")}, 16) = -1 ENETUNREACH (Network is unreachable)',
    '100  connect(23<socket:[2]>, {sa_family=AF_UNIX, sun_path="/run/x.sock"}, 110) = 0',
    '100  connect(24<socket:[3]>, {sa_family=AF_INET, sin_port=htons(8080), sin_addr=inet_addr("127.0.0.1")}, 16) = -1 EINPROGRESS (Operation now in progress)',
    '100  vfork() = 102',
    '102  execve("/bin/sh", ["sh", "-c", "true"], 0x0 /* 3 vars */) = 0',
  ].join('\n');
  const r = parseStrace(log, '/w');
  const ev = r.events.map((e) => [e.pid, e.kind, e.target, e.ok ? 'ok' : e.errno]);
  assert.deepEqual(ev, [
    [100, 'fs.write', '/w/out/a.txt', 'ok'], // thread 101 belongs to process 100
    [100, 'fs.write', '/w/日.txt', 'ok'], // -y escapes non-ASCII bytes
    [100, 'fs.write', '/w/rel/dir', 'EROFS'],
    [100, 'fs.write', '/w/b', 'ok'],
    [100, 'net', '192.0.2.1:443', 'ENETUNREACH'],
    [100, 'net', 'unix:/run/x.sock', 'ok'],
    [100, 'net', '127.0.0.1:8080', 'ok'], // non-blocking connect: in progress is a connection
    [102, 'exec', '/bin/sh', 'ok'],
  ]);
  assert.equal(r.procs.get(102)!.parent, 100);
  assert.deepEqual(r.procs.get(102)!.argv, ['sh', '-c', 'true']);
  assert.equal(r.root, 100);
});

test('annotation text', () => {
  assert.deepEqual(parseAnnotationText(' fs.write {tmp}/**, {home}/.x -- why'), { kind: 'fs.write', patterns: ['{tmp}/**', '{home}/.x'], reason: 'why' });
  assert.deepEqual(parseAnnotationText(' dynamic -- loads a plugin'), { kind: 'dynamic', patterns: [], reason: 'loads a plugin' });
  assert.match(parseAnnotationText(' fs.write {tmp}/**') as string, /reason is missing/);
  assert.match(parseAnnotationText(' disk {tmp} -- x') as string, /unknown kind/);
  assert.match(parseAnnotationText(' net -- x') as string, /needs target patterns/);
});

test('lint: finds sinks through every kind of import, and only those', () => {
  const src = `
import fs, { writeFileSync as w, readFileSync } from 'node:fs';
import * as cp from 'child_process';
import { fetch as uf } from 'undici';
import { fetch } from './remote.mts';
import type { Worker } from 'node:worker_threads';
const { spawn } = require('node:child_process');
const fsp = require('fs').promises;
let x: Worker | undefined;
let y: typeof fs.writeFileSync;
readFileSync('a');
fs.openSync('a', 'r');
fs.openSync('a', 'w');
w('a', 'b');
fs.promises.rm('a');
cp.execFileSync('git');
spawn('x');
uf('http://a');
fetch('http://b');
globalThis.fetch('http://c');
eval('1');
new Function('return 1');
import(name);
`;
  const r = lintFile('/r/x.mts', src);
  assert.deepEqual(
    r.sinks.map((s) => `${s.line} ${s.kind} ${s.api}`),
    [
      '13 fs.write fs.openSync',
      '14 fs.write fs.writeFileSync',
      '15 fs.write fs/promises.rm',
      '16 exec child_process.execFileSync',
      '17 exec child_process.spawn',
      '18 net undici.fetch',
      '20 net fetch',
      '21 dynamic eval',
      '22 dynamic Function',
      '23 dynamic import(computed)',
    ],
  );
  assert.equal(r.issues.length, r.sinks.length, 'none is annotated');
});

test('lint: annotations cover the next statement or their own line; stale and malformed ones are reported', () => {
  const src = `import fs from 'node:fs';
// pawtrail: fs.write {tmp}/** -- covers the whole statement below
fs.writeFileSync(
  p,
  fs.readFileSync(q),
);
fs.rmSync(p); // pawtrail: fs.write {tmp}/** -- trailing
// pawtrail: net * -- nothing here connects
fs.mkdirSync(p);
// pawtrail: fs.write {tmp}/**
fs.unlinkSync(p);
`;
  const r = lintFile('/r/x.mts', src);
  assert.deepEqual(
    r.annotations.map((a) => [a.line, a.start, a.end]),
    [
      [2, 3, 6],
      [7, 7, 7],
      [8, 9, 9],
    ],
  );
  assert.deepEqual(
    r.issues.map((i) => `${i.line}: ${i.message}`),
    [
      '10: pawtrail: the reason is missing (write it after " -- ")',
      '9: fs.mkdirSync (fs.write) has no pawtrail annotation',
      '11: fs.unlinkSync (fs.write) has no pawtrail annotation',
      '8: pawtrail: net annotation does not cover any net operation (lines 9-9)',
    ],
  );
});

test('coverage: nested V8 ranges, lines merged across processes, non-code lines skipped', async () => {
  const { collectCoverage, lineRanges } = await import('../src/coverage.mts');
  const fs = await import('node:fs');
  const os = await import('node:os');
  const path = await import('node:path');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'pawtrail-cov-'));
  try {
    const src = path.join(dir, 'a.mts');
    const text = 'function a() {\n  return 1;\n}\n// comment\nfunction b() {\n  return 2;\n}\nfunction c() {\n  return 3;\n}\na();\n';
    fs.writeFileSync(src, text);
    const fn = (name: string, count: number) => {
      const start = text.indexOf(`function ${name}`);
      return { ranges: [{ startOffset: start, endOffset: text.indexOf('}\n', start) + 1, count }] };
    };
    const whole = { ranges: [{ startOffset: 0, endOffset: text.length, count: 1 }] };
    const url = 'file://' + src;
    // Process 1 ran a(); process 2 ran c(); nobody ran b()
    fs.mkdirSync(path.join(dir, 'cov'));
    fs.writeFileSync(path.join(dir, 'cov', '1.json'), JSON.stringify({ result: [{ url, functions: [whole, fn('a', 1), fn('b', 0), fn('c', 0)] }] }));
    fs.writeFileSync(path.join(dir, 'cov', '2.json'), JSON.stringify({ result: [{ url, functions: [whole, fn('a', 0), fn('b', 0), fn('c', 1)] }] }));
    const other = path.join(dir, 'never.mts');
    fs.writeFileSync(other, 'export const x = 1;\n');
    const [a, never] = collectCoverage(path.join(dir, 'cov'), [src, other]);
    assert.deepEqual([a.lines, a.covered, a.uncovered, a.notLoaded], [7, 5, [5, 6], false]);
    assert.deepEqual([never.lines, never.covered, never.notLoaded], [1, 0, true]);
    assert.equal(lineRanges([1, 2, 3, 7, 9, 10]), '1-3, 7, 9-10');
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('coverage: exclusions need a reason and are reported', async () => {
  const { collectCoverage } = await import('../src/coverage.mts');
  const fs = await import('node:fs');
  const os = await import('node:os');
  const path = await import('node:path');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'pawtrail-cov-'));
  try {
    const src = path.join(dir, 'a.mts');
    const text = [
      'export function f(win: boolean) {', // 1
      '  // coverage: ignore next -- Windows only', // 2
      "  if (win) return 'a';", // 3 excluded
      '  // coverage: ignore start -- unreachable here', // 4
      '  const x = 1;', // 5 excluded
      '  const y = 2;', // 6 excluded
      '  // coverage: ignore stop', // 7
      '  // coverage: ignore next', // 8 no reason: not honored
      '  return x + y;', // 9
      '}', // 10
      '',
    ].join('\n');
    fs.writeFileSync(src, text);
    const [c] = collectCoverage(path.join(dir, 'none'), [src]);
    assert.deepEqual(c.ignored, [
      { line: 2, lines: [3], reason: 'Windows only' },
      { line: 4, lines: [5, 6], reason: 'unreachable here' },
    ]);
    assert.deepEqual(c.problems, [{ line: 8, message: 'coverage: ignore needs a reason (after " -- ")' }]);
    assert.deepEqual(c.uncovered, [1, 9]);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('coverage: functions never called and branches never taken, merged across processes', async () => {
  const { collectCoverage } = await import('../src/coverage.mts');
  const fs = await import('node:fs');
  const os = await import('node:os');
  const path = await import('node:path');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'pawtrail-cov-'));
  try {
    const src = path.join(dir, 'a.mts');
    const text = [
      'export function f(x: number) {', // 1
      '  if (x > 0) {', // 2
      "    return 'pos';", // 3
      '  }', // 4
      "  return x < 0 ? 'neg' : 'zero';", // 5
      '}', // 6
      'export const g = (y: number) => y * 2;', // 7
      '// coverage: ignore next -- never in tests', // 8
      'export const h = () => 1;', // 9
      '',
    ].join('\n');
    fs.writeFileSync(src, text);
    const at = (s: string, from = 0) => text.indexOf(s, from);
    const range = (s: string, count: number, from = 0) => ({ startOffset: at(s, from), endOffset: at(s, from) + s.length, count });
    const fBody = text.slice(at('export function f'), at('}\nexport const g') + 1);
    const whole = { ranges: [{ startOffset: 0, endOffset: text.length, count: 1 }] };
    const f = (pos: number, neg: number, zero: number) => ({
      functionName: 'f',
      ranges: [
        range(fBody, pos + neg + zero),
        range("{\n    return 'pos';\n  }", pos),
        range("  return x < 0 ? 'neg' : 'zero';\n", neg + zero), // after the if's return
        range("'neg'", neg),
        range("'zero'", zero),
        range('\n', 0, at("return 'pos';")), // V8's continuation after a return: nothing to run
      ],
    });
    const g = { functionName: 'g', ranges: [range('(y: number) => y * 2', 0)] };
    const h = { functionName: 'h', ranges: [range('() => 1', 0)] };
    const url = 'file://' + src;
    fs.mkdirSync(path.join(dir, 'cov'));
    // Process 1 took the positive branch, process 2 the negative one; nobody the zero one, nobody called g (h is excluded)
    fs.writeFileSync(path.join(dir, 'cov', '1.json'), JSON.stringify({ result: [{ url, functions: [whole, f(1, 0, 0), g, h] }] }));
    fs.writeFileSync(path.join(dir, 'cov', '2.json'), JSON.stringify({ result: [{ url, functions: [whole, f(0, 1, 0), g, h] }] }));
    const [c] = collectCoverage(path.join(dir, 'cov'), [src]);
    assert.deepEqual(c.functions, { total: 2, covered: 1 });
    assert.deepEqual(c.branches, { total: 4, covered: 3 });
    assert.deepEqual(
      c.missed.map((m) => [m.line, m.col, m.kind, m.name, m.code]),
      [
        [5, 26, 'branch', undefined, "'zero';"],
        [7, 18, 'function', 'g', '(y: number) => y * 2;'],
      ],
    );
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('classify: high for external operations, review for calls and state, low for values, control and throws', async () => {
  const { classify } = await import('../src/classify.mts');
  type Missed = import('../src/coverage.mts').Missed;
  const file = '/r/src/x.mts';
  const text = [
    "import fs from 'node:fs';", // 1
    'export function f(a: number, o: { k: number }) {', // 2
    '  if (a === 1) return undefined;', // 3
    "  if (a === 2) throw new Error(`bad ${String(a)}`);", // 4
    '  if (a === 3) fs.writeFileSync(p, a);', // 5
    '  if (a === 4) o.k = a;', // 6
    '  if (a === 5) console.log(a);', // 7
    '  for (;;) { if (a) break; }', // 8
    '  let b = 0; if (a === 6) b = 1;', // 9
    "  return a > 0 ? 'pos' : 'neg';", // 10
    '}', // 11
    'export const g = () => {};', // 12
    '',
  ].join('\n');
  const at = (s: string) => ({ start: text.indexOf(s), end: text.indexOf(s) + s.length });
  const m = (s: string, kind: 'branch' | 'function' = 'branch'): Missed => ({ line: 0, col: 0, kind, code: s, ...at(s) });
  const missed = [
    m('return undefined;'),
    m('throw new Error(`bad ${String(a)}`);'),
    m('fs.writeFileSync(p, a);'),
    m('o.k = a;'),
    m('console.log(a);'),
    m('break;'),
    m('b = 1;'),
    m("'neg'"),
    m('() => {}', 'function'),
  ];
  const coverage = [{ file, lines: 0, covered: 0, uncovered: [], executable: [], notLoaded: false, ignored: [], problems: [], functions: { total: 0, covered: 0 }, branches: { total: 0, covered: 0 }, missed }];
  const lint = { files: [file], sinks: [{ file, line: 5, kind: 'fs.write' as const, api: 'fs.writeFileSync' }], annotations: [], issues: [] };
  classify(coverage, lint, new Map([[file, text]]));
  assert.deepEqual(
    missed.map((x) => `${x.risk!.level} ${x.risk!.rule}`),
    ['low value', 'low throw', 'high external-op', 'review state', 'review call', 'low control', 'low local', 'low value', 'low empty'],
  );
});

test('html: a self-contained page with the data embedded safely', async () => {
  const { renderHtml } = await import('../src/html.mts');
  const fs = await import('node:fs');
  const os = await import('node:os');
  const path = await import('node:path');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'pawtrail-html-'));
  try {
    const src = path.join(dir, 'src', 'a.mts');
    fs.mkdirSync(path.dirname(src));
    fs.writeFileSync(src, "export const x = '</script><script>alert(1)</script>';\n");
    const page = renderHtml({
      root: dir,
      summary: { hookEvents: 0, straceEvents: 0, processes: 0, hookedProcesses: 0, sinks: 0, annotations: 0, covered: 0 },
      findings: [],
      captures: [{ source: 'js', ok: true, basis: 'allow.tests', kind: 'fs.write', ops: ['writeFile'], targets: ['</script>'], tests: [], count: 1, confirmed: 1 }],
      coverage: [
        {
          file: src,
          lines: 1,
          covered: 1,
          uncovered: [],
          executable: [1],
          notLoaded: false,
          ignored: [],
          problems: [],
          functions: { total: 0, covered: 0 },
          branches: { total: 0, covered: 0 },
          missed: [],
        },
      ],
      lint: { files: [src], sinks: [], annotations: [], issues: [] },
      generatedAt: new Date(0),
    });
    assert.ok(page.startsWith('<!doctype html>'));
    assert.ok(!/<script src=|<link /.test(page), 'nothing loaded from elsewhere');
    // Only the page's own two script elements end; the data's "</script>" is escaped
    assert.equal(page.split('</script>').length - 1, 2);
    const json = /<script type="application\/json" id="data">(.*?)<\/script>/s.exec(page)![1];
    const data = JSON.parse(json);
    assert.equal(data.files[0].file, 'src/a.mts');
    assert.match(data.files[0].source, /<\/script><script>alert/);
    assert.equal(data.captures[0].targets[0], '</script>');
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('comment: a short summary with a marker, failures first', async () => {
  const { commentMarkdown, COMMENT_MARKER } = await import('../src/comment.mts');
  const summary = { hookEvents: 1, straceEvents: 1, processes: 1, hookedProcesses: 1, sinks: 2, annotations: 2, covered: 1, lines: { total: 10, covered: 9 } };
  const md = commentMarkdown({
    tool: 'x',
    root: '/r',
    summary,
    findings: [{ rule: 'unannotated', fail: true, kind: 'net', targets: ['1.2.3.4:80'], site: 'src/a.mts:3', tests: ['t1'], count: 2 }],
    captures: [
      { source: 'js', ok: false, rule: 'unannotated', basis: '', kind: 'net', ops: ['fetch'], site: 'src/a.mts:3', targets: [], tests: [], count: 2, confirmed: 0 },
      { source: 'js', ok: true, basis: 'allow.tests', kind: 'fs.write', ops: ['writeFile'], site: 'test/a.test.mts', targets: [], tests: [], count: 1, confirmed: 1 },
    ],
  });
  assert.ok(md.startsWith(COMMENT_MARKER + '\n'));
  assert.match(md, /❌ 失敗 1 件/);
  assert.match(md, /\| 行 \| 90\.0%.9 \/ 10. \|/);
  assert.match(md, /\| 注釈の無い場所から発生 \| net \| `1\.2\.3\.4:80` \| `src\/a\.mts:3` \|  \| t1 \| 2 \|/);
  assert.match(md, /ツール本体の外部操作.1 行/);
  assert.ok(md.length < 60_100);
});
