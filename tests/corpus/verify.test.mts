import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import type { Config } from '../src/config.mts';
import type { LintResult } from '../src/lint.mts';
import { parseStrace } from '../src/strace.mts';
import { type HookRecord, verify } from '../src/verify.mts';

const ROOT = '/r';
const config: Config = {
  root: ROOT,
  sources: ['src'],
  tests: ['test'],
  command: ['true'],
  env: {},
  writable: [],
  vars: {},
  allow: { tests: { 'fs.write': ['{tmp}/**'] }, runtime: { exec: ['{node}'] }, unhooked: { exec: ['{node}'] }, dependencies: { undici: { net: ['*'] } } },
  ignore: { 'fs.write': ['/dev/**'] },
  coverage: {},
};
const vars = { tmp: '/tmp-x', cwd: ROOT, root: ROOT, home: '/home/u', node: '/usr/bin/node', hosttmp: '/tmp' };
const lintResult: LintResult = {
  files: ['/r/src/a.mts'],
  sinks: [{ file: '/r/src/a.mts', line: 10, kind: 'fs.write', api: 'fs.writeFileSync' }],
  annotations: [
    { file: '/r/src/a.mts', line: 9, kind: 'fs.write', patterns: ['{tmp}/out/**'], reason: 'r', start: 10, end: 10 },
    { file: '/r/src/a.mts', line: 19, kind: 'net', patterns: ['*'], reason: 'r', start: 20, end: 20 },
    { file: '/r/src/a.mts', line: 29, kind: 'exec', patterns: ['git'], reason: 'r', start: 30, end: 30 },
  ],
  issues: [],
};
const stack = (...frames: string[]) => frames.map((f) => `    at ${f}`).join('\n');
let seq = 0;
const rec = (r: Partial<HookRecord>): HookRecord => ({ seq: seq++, pid: 1, thread: 0, kind: 'fs.write', ...r }) as HookRecord;

function rules(hook: HookRecord[], straceLog?: string): string[] {
  const { findings } = verify({
    config,
    lint: lintResult,
    hook: [rec({ kind: 'start' }), ...hook],
    strace: straceLog ? parseStrace(straceLog, ROOT) : undefined,
    vars,
    ownPaths: [],
  });
  return findings.map((f) => `${f.rule}${f.site ? ' ' + f.site : ''}${f.origin ? ' <- ' + f.origin : ''}`);
}

test('annotated, inside the pattern: only the uncovered annotations are reported', () => {
  assert.deepEqual(rules([rec({ op: 'writeFile', target: '/tmp-x/out/a', stack: stack('w (/r/src/a.mts:10:3)') })]), [
    'uncovered src/a.mts:19',
    'uncovered src/a.mts:29',
  ]);
});

test('each rule', () => {
  const r = rules([
    rec({ op: 'writeFile', target: '/tmp-x/elsewhere', stack: stack('w (/r/src/a.mts:10:3)') }), // outside-pattern
    rec({ op: 'writeFile', target: '/tmp-x/out/a', stack: stack('w (/r/src/b.mts:5:1)') }), // unannotated
    rec({ op: 'writeFile', target: '/home/u/x', stack: stack('t (/r/test/a.test.mts:3:1)') }), // test-not-allowed
    rec({ kind: 'net', op: 'connect', target: '1.2.3.4:443', stack: stack('c (/r/node_modules/undici/x.js:1:1)', 'f (/r/src/a.mts:20:5)') }), // allowed dep, covered
    rec({ kind: 'net', op: 'connect', target: '1.2.3.4:443', stack: stack('c (/r/node_modules/evil/x.js:1:1)', 'f (/r/src/c.mts:1:1)') }), // dependency-not-allowed
    rec({ op: 'unlink', target: '/tmp-x/out/a/child', stack: stack('rimraf (node:internal/fs/rimraf:79:5)') }), // follow-up of the write above: ignored
    rec({ op: 'unlink', target: '/elsewhere', stack: stack('x (node:internal/x:1:1)') }), // runtime-not-allowed
  ]);
  assert.deepEqual(r, [
    'unannotated src/b.mts:5',
    'outside-pattern src/a.mts:10',
    'test-not-allowed test/a.test.mts:3',
    'dependency-not-allowed src/c.mts:1',
    'runtime-not-allowed',
    'uncovered src/a.mts:29',
  ]);
});

test('strace: explained by the hook, strace-only, unhooked (with the code that started it), sandbox-denied', () => {
  const hook = [
    rec({ op: 'writeFile', target: '/tmp-x/out/a', stack: stack('w (/r/src/a.mts:10:3)') }),
    rec({ kind: 'exec', op: 'spawn', target: '/usr/bin/git', args: ['status'], stack: stack('s (/r/src/a.mts:30:3)') }),
  ];
  const log = [
    '1  execve("/usr/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0',
    '1  openat(AT_FDCWD</r>, "/tmp-x/out/a", O_WRONLY|O_CREAT, 0666) = 3</tmp-x/out/a>', // explained
    '1  openat(AT_FDCWD</r>, "/tmp-x/hidden", O_WRONLY|O_CREAT, 0666) = 3</tmp-x/hidden>', // strace-only
    '1  openat(AT_FDCWD</r>, "/home/u/.x", O_WRONLY|O_CREAT, 0666) = -1 EROFS (Read-only file system)', // sandbox-denied
    '1  openat(AT_FDCWD</r>, "/dev/null", O_WRONLY|O_CLOEXEC) = 4</dev/null>', // ignored
    '1  connect(5<socket:[1]>, {sa_family=AF_INET, sin_port=htons(9), sin_addr=inet_addr("127.0.0.1")}, 16) = -1 EINPROGRESS (Operation now in progress)', // strace-only: a loopback connection the hook did not see
    '1  vfork() = 2',
    '2  execve("/usr/bin/git", ["git", "status"], 0x0 /* 3 vars */) = 0', // explained by the hook's exec
    '2  openat(AT_FDCWD</r>, ".git/index.lock", O_WRONLY|O_CREAT|O_EXCL, 0666) = 3</r/.git/index.lock>', // unhooked
  ].join('\n');
  assert.deepEqual(rules(hook, log), [
    'strace-only',
    'strace-only',
    'unhooked-not-allowed <- src/a.mts:30',
    'sandbox-denied',
    'uncovered src/a.mts:19',
  ]);
});

// --- the whole run, in the real sandbox (needs bubblewrap with user namespaces, and strace) ---

const CLI = new URL('../src/cli.mts', import.meta.url).pathname;
const FIXTURES = new URL('./fixtures/', import.meta.url).pathname;
const sandboxOk =
  spawnSync('bwrap', ['--ro-bind', '/', '/', '--unshare-net', 'true'], { stdio: 'ignore' }).status === 0 &&
  spawnSync('strace', ['-V'], { stdio: 'ignore' }).status === 0;
const skip = sandboxOk ? false : 'needs bwrap (with user namespaces) and strace';

function audit(name: string): {
  code: number | null;
  report: { findings: { rule: string; site?: string; tests: string[] }[]; coverage?: { file: string; lines: number; covered: number }[] };
  stdout: string;
} {
  const dir = path.join(FIXTURES, name);
  const out = fs.mkdtempSync(path.join(fs.realpathSync(process.env.TMPDIR ?? '/tmp'), 'pawtrail-test-'));
  try {
    const r = spawnSync(process.execPath, [CLI, 'run', dir, '--out', out], { encoding: 'utf8', env: { ...process.env, NODE_OPTIONS: '' } });
    const report = JSON.parse(fs.readFileSync(path.join(out, 'report.json'), 'utf8'));
    return { code: r.status, report, stdout: r.stdout + r.stderr };
  } finally {
    fs.rmSync(out, { recursive: true, force: true });
  }
}

test('run: a clean project passes, with the line coverage of every process', { skip }, () => {
  const r = audit('good');
  assert.equal(r.code, 0, r.stdout);
  assert.deepEqual(r.report.findings, []);
  assert.deepEqual(r.report.coverage!.map((c) => [c.file, c.lines, c.covered]), [['src/app.mts', 4, 4]]);
});

test('run: violations are found, with the site and the test', { skip }, () => {
  const r = audit('bad');
  assert.equal(r.code, 1);
  const got = r.report.findings.map((f) => `${f.rule} ${f.site ?? ''} ${f.tests.join('|')}`.trim());
  assert.deepEqual(got.sort(), [
    'outside-pattern src/app.mts:7 saves into a temporary directory',
    'sandbox-denied src/app.mts:12 does something sneaky', // EROFS: the home directory is read-only
    'sandbox-denied src/app.mts:15 does something sneaky', // ENETUNREACH: no network
    'unannotated src/app.mts:12 does something sneaky',
    'unannotated src/app.mts:15 does something sneaky', // the fetch the lint can't see
  ]);
  assert.match(r.stdout, /src\/app\.mts:12: fs\.writeFileSync \(fs\.write\) has no pawtrail annotation/);
});

test('strace: an operation on a link that still exists matches the link, not its target', () => {
  const dir = fs.realpathSync(fs.mkdtempSync(path.join(fs.realpathSync(process.env.TMPDIR ?? '/tmp'), 'pawtrail-link-')));
  try {
    fs.mkdirSync(path.join(dir, 'target'));
    fs.symlinkSync(path.join(dir, 'target'), path.join(dir, 'link'));
    const hook = [rec({ op: 'symlink', target: path.join(dir, 'link'), stack: stack('t (/r/test/a.test.mts:1:1)') })];
    const log = [
      '1  execve("/usr/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0',
      `1  symlinkat("${dir}/target", AT_FDCWD</r>, "${dir}/link") = 0`,
    ].join('\n');
    const { findings } = verify({
      config: { ...config, allow: { ...config.allow, tests: { 'fs.write': ['**'] } } },
      lint: lintResult,
      hook: [rec({ kind: 'start' }), ...hook],
      strace: parseStrace(log, ROOT),
      vars,
      ownPaths: [],
    });
    assert.deepEqual(findings.filter((f) => f.fail), []);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('strace: a path with .. after a link is resolved like the kernel does, on both sides', () => {
  const dir = fs.realpathSync(fs.mkdtempSync(path.join(fs.realpathSync(process.env.TMPDIR ?? '/tmp'), 'pawtrail-dotdot-')));
  try {
    fs.mkdirSync(path.join(dir, 'real', 'sub'), { recursive: true });
    fs.symlinkSync(path.join(dir, 'real', 'sub'), path.join(dir, 'link'));
    fs.writeFileSync(path.join(dir, 'real', 'x.txt'), 'x'); // link/../x.txt is real/x.txt for the kernel, x.txt for path.resolve
    const given = `${dir}/link/../x.txt`;
    const hook = [
      rec({ op: 'writeFile', target: given, stack: stack('t (/r/test/a.test.mts:1:1)') }),
      rec({ op: 'rename', target: given, from: `${dir}/link/../y.tmp`, stack: stack('t (/r/test/a.test.mts:2:1)') }),
    ];
    const log = [
      '1  execve("/usr/bin/node", ["node", "t.mts"], 0x0 /* 3 vars */) = 0',
      `1  openat(AT_FDCWD</r>, "${given}", O_WRONLY|O_CREAT|O_TRUNC, 0666) = 3<${dir}/real/x.txt>`,
      `1  renameat2(AT_FDCWD</r>, "${dir}/link/../y.tmp", AT_FDCWD</r>, "${given}", 0) = 0`,
    ].join('\n');
    const { findings, captures } = verify({
      config: { ...config, allow: { ...config.allow, tests: { 'fs.write': [`${dir}/real/**`] } } },
      lint: lintResult,
      hook: [rec({ kind: 'start' }), ...hook],
      strace: parseStrace(log, ROOT),
      vars,
      ownPaths: [],
    });
    assert.deepEqual(findings.filter((f) => f.fail), []);
    // One row (the write and the rename both land on real/x.txt), both confirmed by strace
    assert.deepEqual(captures.map((c) => [c.targets.map((t) => t.replace('{hosttmp}', vars.hosttmp)), c.confirmed]), [[[`${dir}/real/x.txt`], 2]]);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
