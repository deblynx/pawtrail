// The check: joins the hook records, the strace records, the annotations and the policy, and produces the findings.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import type { Allow, Config } from './config.mts';
import { RISK_TEXT, RULE_TEXT as CLASS_RULE_TEXT } from './classify.mts';
import type { FileCoverage } from './coverage.mts';
import { lineRanges } from './coverage.mts';
import type { Annotation, LintResult } from './lint.mts';
import { expand, type Kind, matchesAny, type Vars } from './patterns.mts';
import { type Frame, isInternal, packageOf, parseStack } from './stack.mts';
import { parseStrace, type Proc, type StraceResult, type SysEvent } from './strace.mts';

export interface HookRecord {
  seq: number;
  pid: number;
  thread: number;
  kind: Kind | 'start';
  op?: string;
  target?: string;
  from?: string;
  test?: string;
  stack?: string;
  via?: { op: string; target: string; stack: string };
  argv?: string[];
  args?: string[];
}

export type Rule =
  | 'unannotated' // 注釈の無い場所から発生
  | 'outside-pattern' // 宛先が注釈のパターン外
  | 'test-not-allowed' // テストコードからの操作が allow.tests の外
  | 'dependency-not-allowed' // 依存パッケージがポリシー外の操作
  | 'runtime-not-allowed' // ランタイム内部からの操作が allow.runtime の外
  | 'strace-only' // strace にだけ出る操作(JS フックの迂回)
  | 'unhooked-not-allowed' // JS フックの無いプロセスの操作が allow.unhooked の外
  | 'sandbox-denied' // サンドボックスが拒否した試み
  | 'tests-failed' // テストのコマンドが失敗した
  | 'coverage-below' // 行カバレッジが coverage.lines 未満
  | 'coverage-ignore-invalid' // 理由の無い除外など
  | 'uncovered' // テストで一度も通らなかった sink(報告のみ)
  | 'executed-unrecorded'; // 行は通ったが記録フックでは見ていない(報告のみ)

export const RULE_TEXT: Record<Rule, string> = {
  unannotated: '注釈の無い場所から発生',
  'outside-pattern': '宛先が注釈のパターン外',
  'test-not-allowed': 'テストコードからの操作が allow.tests の外',
  'dependency-not-allowed': '依存パッケージがポリシー外の操作をした',
  'runtime-not-allowed': 'ランタイム内部からの操作が allow.runtime の外',
  'strace-only': 'strace にだけ出る操作(JS フックの迂回)',
  'unhooked-not-allowed': 'JS フックの無いプロセスの操作が allow.unhooked の外',
  'sandbox-denied': 'サンドボックスが拒否した試み',
  'tests-failed': 'テストのコマンドが失敗した',
  'coverage-below': 'カバレッジが coverage の下限未満',
  'coverage-ignore-invalid': 'カバレッジの除外の書き方が正しくない',
  uncovered: 'テストで一度も通らなかった sink',
  'executed-unrecorded': '行は通ったが記録フックでは見ていない(フックの無いプロセスなど)',
};

export interface Finding {
  rule: Rule;
  fail: boolean;
  kind?: Kind;
  op?: string;
  /** Up to 3 example targets (with {tmp}, {root}, ... put back) */
  targets: string[];
  /** file:line of the tool's own code (relative to the root) */
  site?: string;
  pkg?: string;
  process?: string;
  /** For operations of a process without the JS hook: the code that started that process (file:line) */
  origin?: string;
  tests: string[];
  count: number;
  detail?: string;
}

export interface VerifyInput {
  config: Config;
  lint: LintResult;
  hook: HookRecord[];
  strace?: StraceResult;
  vars: Vars;
  /** Paths written by the audit itself (logs), not by the tool */
  ownPaths: string[];
  exitCode?: number;
  /** Line coverage of the sources (from the run) */
  coverage?: FileCoverage[];
}

export interface Summary {
  hookEvents: number;
  straceEvents: number;
  processes: number;
  hookedProcesses: number;
  sinks: number;
  annotations: number;
  covered: number;
  /** Coverage of the sources, when measured */
  lines?: { total: number; covered: number };
  functions?: { total: number; covered: number };
  branches?: { total: number; covered: number };
}

/** String order by UTF-16 code units: the same on every machine (localeCompare depends on the locale and the ICU data) */
export const cmp = (a: string, b: string): number => (a < b ? -1 : a > b ? 1 : 0);

export const BUILTIN_VARS = ['tmp', 'cwd', 'root', 'home', 'node', 'hosttmp', 'coverage'];

export function defaultVars(config: Config, p: { tmp: string; coverage: string }): Vars {
  const vars: Vars = {
    tmp: canon(p.tmp),
    coverage: canon(p.coverage),
    cwd: config.root,
    root: config.root,
    home: os.homedir(),
    node: process.execPath,
    hosttmp: canon(os.tmpdir()),
  };
  for (const [k, v] of Object.entries(config.vars)) {
    if (BUILTIN_VARS.includes(k)) throw new Error(`pawtrail.json: vars.${k} is a built-in variable`);
    vars[k] = expand(v, vars);
  }
  return vars;
}

/** Resolves symbolic links in the existing part of a path (strace reports kernel paths) */
export function canon(p: string): string {
  let head = p;
  const tail: string[] = [];
  while (head !== '/' && !fs.existsSync(head)) {
    tail.unshift(path.basename(head));
    head = path.dirname(head);
  }
  try {
    head = fs.realpathSync(head);
  } catch {}
  return path.join(head, ...tail);
}

/** Resolves a path the way the kernel does: links followed in order, `..` after them (realpath(3)); a missing tail is kept */
export function realPath(p: string): string {
  try {
    return fs.realpathSync.native(p);
  } catch {
    const d = path.dirname(p);
    if (d === p) return p;
    const base = path.basename(p);
    const head = realPath(d);
    return base === '..' ? path.dirname(head) : base === '.' ? head : path.join(head, base);
  }
}

/** The directory resolved, the last part as given (operations on the entry itself: create, remove, rename, link) */
export function realDir(p: string): string {
  const base = path.basename(p);
  if (base === '..' || base === '.') return realPath(p);
  return path.join(realPath(path.dirname(p)), base);
}

/** Hook operations that open the file (strace reports them by the opened file's real path) */
const OPENS = new Set(['open', 'writeFile', 'appendFile', 'createWriteStream', 'copyFile']);
const DENIED_FS = new Set(['EROFS', 'EACCES', 'EPERM']);
const DENIED_NET = new Set(['ENETUNREACH', 'EHOSTUNREACH', 'EACCES', 'EPERM']);
const IP = /^(\d+\.\d+\.\d+\.\d+|\[?[0-9a-f:]+\]?)$/i;

/** One row of the list of everything captured: what happened, and why it passed or failed */
export interface Capture {
  /** Where it was seen: the JS hook (with the stack) or only strace (a syscall) */
  source: 'js' | 'strace';
  ok: boolean;
  rule?: Rule;
  /** Why it passed: the annotation (file:line), allow.tests, allow.dependencies.<pkg>, allow.runtime, allow.unhooked, ignore, ... */
  basis: string;
  kind: Kind;
  /** The operations (writeFile, connect, openat, ...) */
  ops: string[];
  /** file:line, or the file only for the rows of test code (grouped by file) */
  site?: string;
  origin?: string;
  pkg?: string;
  process?: string;
  /** Up to 3 example targets */
  targets: string[];
  tests: string[];
  count: number;
  /** How many of them strace also saw (the syscall behind the JS call) */
  confirmed: number;
}

export function verify(input: VerifyInput): { findings: Finding[]; captures: Capture[]; summary: Summary } {
  const { config, lint, vars } = input;
  const findings = new Map<string, Finding>();
  const captures = new Map<string, Capture>();
  const shortVars = Object.entries(vars).filter(([k]) => k !== 'cwd' && k !== 'node').sort((a, b) => b[1].length - a[1].length);
  const short = (t: string) => {
    for (const [k, v] of shortVars) if (v.length > 1 && (t === v || t.startsWith(v + '/'))) return `{${k}}${t.slice(v.length)}`;
    return t;
  };
  const addExample = (list: string[], v: string | undefined) => {
    if (v !== undefined && !list.includes(v) && list.length < 3) list.push(v);
  };
  const report = (f: Omit<Finding, 'tests' | 'count' | 'targets'> & { target?: string }, test?: string) => {
    const { target, ...rest } = f;
    // Grouped by where it happened; the targets are examples
    const key = [f.rule, f.kind, f.op, f.site, f.pkg, f.origin, f.site ? '' : f.process, f.site || f.process ? '' : target].join('\u0000');
    let cur = findings.get(key);
    if (!cur) findings.set(key, (cur = { ...rest, targets: [], tests: [], count: 0 }));
    cur.count++;
    addExample(cur.targets, target === undefined ? undefined : short(target));
    addExample(cur.tests, test);
  };
  /** Adds the operation to the list of captures (grouped like the findings); returns the row */
  const capture = (
    c: Omit<Capture, 'targets' | 'tests' | 'count' | 'confirmed' | 'ok' | 'ops'> & { target: string; op?: string },
    test: string | undefined,
  ): Capture => {
    const { target, op, ...rest } = c;
    // Test code is grouped by file (what the tests set up is not what is reviewed); the tool's own code by line and operation
    const byFile = c.basis === 'allow.tests';
    if (byFile && rest.site) rest.site = rest.site.replace(/:\d+$/, '');
    const key = [c.source, c.rule ?? '', c.basis, c.kind, byFile ? '' : op, rest.site, c.pkg, c.origin, rest.site ? '' : c.process].join('\u0000');
    let cur = captures.get(key);
    if (!cur) captures.set(key, (cur = { ...rest, ok: !c.rule, ops: [], targets: [], tests: [], count: 0, confirmed: 0 }));
    cur.count++;
    if (op && !cur.ops.includes(op)) cur.ops.push(op);
    addExample(cur.targets, short(target));
    addExample(cur.tests, test);
    return cur;
  };
  const rel = (f: Frame) => `${path.relative(config.root, f.file)}:${f.line}`;
  const testDirs = config.tests.map((t) => path.resolve(config.root, t) + path.sep);
  const isTest = (file: string) => testDirs.some((d) => file.startsWith(d));
  const allowed = (a: Allow, kind: Kind, target: string) => matchesAny(kind, a[kind], target, vars);
  const own = (target: string) => input.ownPaths.some((p) => target === p || target.startsWith(p + '/'));

  const covered = new Set<Annotation>();
  const annotationAt = (f: Frame, kind: Kind) =>
    lint.annotations.find((a) => a.kind === kind && a.file === f.file && f.line >= a.start && f.line <= a.end);
  const annotationName = (a: Annotation) => `注釈 ${path.relative(config.root, a.file)}:${a.line}`;

  // --- JS hook records ---
  const hooked = new Set<number>();
  const byPid = new Map<number, HookRecord[]>();
  for (const r of input.hook) {
    if (r.kind === 'start') {
      hooked.add(r.pid);
      continue;
    }
    // strace shows what the kernel saw: an opened file by its real path (links resolved, from -y), the other operations
    // (create, remove, rename, link) by the path as given with only the directory resolved. Resolve the hook's path alike
    if (r.target?.startsWith('/') && r.kind === 'fs.write') r.target = OPENS.has(r.op ?? '') ? realPath(r.target) : realDir(r.target);
    if (r.from?.startsWith('/')) r.from = realDir(r.from);
    if (!byPid.has(r.pid)) byPid.set(r.pid, []);
    byPid.get(r.pid)!.push(r);
  }
  /** The capture row of each hook record (strace marks it confirmed) */
  const rowOf = new Map<HookRecord, Capture>();
  let hookEvents = 0;
  for (const records of byPid.values()) {
    records.sort((a, b) => a.seq - b.seq);
    for (let i = 0; i < records.length; i++) {
      const r = records[i];
      const kind = r.kind as Kind;
      const target = r.target ?? '';
      if (kind === 'fs.write' && own(target)) continue; // the audit's own logs
      // The single removals and copies inside rm -r / cp -r belong to that call (recorded with the directory)
      if (kind === 'fs.write' && /node:internal\/fs\/(rimraf|cp\/)/.test(r.stack ?? '')) continue;
      hookEvents++;
      const frames = [...parseStack(r.stack ?? ''), ...(r.via ? parseStack(r.via.stack) : [])].filter((f) => !isInternal(f.file));
      const first = frames[0];
      const owns = frames.filter((f) => !packageOf(f.file) && !isTest(f.file));
      // Several frames of the tool can be on the stack (callbacks it passes to a package): the annotated one is the site
      const ownFrame = owns.find((f) => annotationAt(f, kind)) ?? frames.find((f) => !packageOf(f.file));
      const pkg = first ? packageOf(first.file) : undefined;
      const site = pkg ? ownFrame && rel(ownFrame) : first && rel(first);
      const base = { kind, op: r.op, target };
      // Decide: the rule it broke (if any) and what it passed by
      let rule: Rule | undefined;
      let basis: string;
      if (allowed(config.ignore, kind, target)) basis = 'ignore';
      else if (r.via && kind === 'net') basis = `${r.via.op} の中の接続(${r.via.op} の呼び出しで判定)`;
      else if (!first) {
        // Only runtime frames: a follow-up of an earlier operation (rm -r removing the children) or the runtime itself
        const followUp =
          kind === 'fs.write' && records.slice(0, i).some((p) => p.kind === 'fs.write' && p.target && (target === p.target || target.startsWith(p.target + '/')));
        if (followUp) basis = '前の操作の続き(rm -r など)';
        else if (allowed(config.allow.runtime, kind, target)) basis = 'allow.runtime';
        else (rule = 'runtime-not-allowed'), (basis = '');
      } else if (pkg) {
        const a = ownFrame ? annotationAt(ownFrame, kind) : undefined;
        if (a) covered.add(a);
        const policy = config.allow.dependencies[pkg];
        if (!policy || !allowed(policy, kind, target)) (rule = 'dependency-not-allowed'), (basis = '');
        else if (a && !matchesAny(kind, a.patterns, target, vars)) (rule = 'outside-pattern'), (basis = annotationName(a));
        else basis = `allow.dependencies.${pkg}` + (a ? ` + ${annotationName(a)}` : '');
      } else if (isTest(first.file)) {
        if (allowed(config.allow.tests, kind, target)) basis = 'allow.tests';
        else (rule = 'test-not-allowed'), (basis = '');
      } else {
        const a = annotationAt(first, kind);
        if (!a) (rule = 'unannotated'), (basis = '');
        else {
          covered.add(a);
          basis = annotationName(a);
          if (!matchesAny(kind, a.patterns, target, vars)) rule = 'outside-pattern';
        }
      }
      if (rule) report({ rule, fail: true, ...base, site, pkg }, r.test);
      rowOf.set(r, capture({ source: 'js', rule, basis, ...base, site, pkg }, r.test));
    }
  }

  // --- strace records ---
  let straceEvents = 0;
  const st = input.strace;
  if (st) {
    // The program and its script (not the pid or the varying arguments), so the rows group by what ran
    const describe = (p: Proc | undefined) => {
      if (!p) return '?';
      const argv = p.argv ?? [p.exe ?? '?'];
      let script = argv.slice(1).find((a) => !a.startsWith('-'));
      if (argv.includes('-e')) script = '-e ' + argv[argv.indexOf('-e') + 1];
      return short(`${path.basename(p.exe ?? argv[0])}${script ? ' ' + script : ''}`).slice(0, 120);
    };
    const startTest = new Map<number, string | undefined>();
    for (const r of input.hook) if (r.kind === 'start') startTest.set(r.pid, r.test);
    const hookOf = (pid: number) => byPid.get(pid) ?? [];
    /** The hook record of the parent that started process p (matched by program and arguments) */
    const originOf = (p: Proc | undefined): HookRecord | undefined => {
      if (!p?.parent || !p.exe) return undefined;
      const cands = hookOf(p.parent).filter((r) => r.kind === 'exec' && r.target && path.basename(r.target) === path.basename(p.exe!));
      return cands.find((r) => r.args && p.argv && r.args.join('\u0000') === p.argv.slice(1).join('\u0000')) ?? cands[0];
    };
    const confirmedRecs = new Set<HookRecord>();
    /** The hook record behind a syscall: one not matched yet if there is one (repeated writes to the same path) */
    const explains = (e: SysEvent, owner: number): HookRecord | undefined => {
      const all = matchingRecords(e, owner);
      return all.find((r) => !confirmedRecs.has(r)) ?? all[0];
    };
    const matchingRecords = (e: SysEvent, owner: number): HookRecord[] => {
      const recs = hookOf(owner);
      if (e.kind === 'fs.write') {
        // What a call may touch: the path itself; mkdtemp the directory it creates; rm/cp -r what is below; mkdir -p the parents
        const covers = (r: HookRecord) => {
          const t = r.target;
          if (r.kind !== 'fs.write' || !t) return false;
          if (e.target === t) return true;
          if (r.op === 'mkdtemp') return e.syscall.startsWith('mkdir') && e.target.startsWith(t) && e.target.length === t.length + 6;
          if (r.op === 'rm' || r.op === 'rmdir' || r.op === 'cp') return e.target.startsWith(t + '/');
          if (r.op === 'mkdir') return e.syscall.startsWith('mkdir') && t.startsWith(e.target + '/');
          return false;
        };
        return recs.filter(covers);
      }
      if (e.kind === 'net')
        return recs.filter((r) => {
          if (r.kind !== 'net' || !r.target) return false;
          if (e.target.startsWith('unix:') || r.target.startsWith('unix:')) return e.target === r.target;
          const [host, port] = [r.target.slice(0, r.target.lastIndexOf(':')), r.target.slice(r.target.lastIndexOf(':') + 1)];
          const ePort = e.target.slice(e.target.lastIndexOf(':') + 1);
          const eHost = e.target.slice(0, e.target.lastIndexOf(':')).replace(/^\[|\]$/g, '');
          return port === ePort && (!IP.test(host) || host.replace(/^\[|\]$/g, '') === eHost || host === 'localhost');
        });
      const base = path.basename(e.target);
      return recs.filter((r) => r.kind === 'exec' && r.target && path.basename(r.target) === base);
    };
    for (const e of st.events) {
      // Paths as the kernel resolved them: an opened file was decoded by -y (already real); the rest is resolved here
      if (e.kind === 'fs.write' && !(e.syscall.startsWith('open') && e.ok)) e.target = realDir(e.target);
      if (e.kind === 'fs.write' && own(e.target)) continue;
      // exec belongs to the parent (the process that started the program)
      const owner = e.kind === 'exec' ? (st.procs.get(e.pid)?.parent ?? e.pid) : e.pid;
      const denied = !e.ok && (e.kind === 'fs.write' ? DENIED_FS : DENIED_NET).has(e.errno ?? '');
      if (!e.ok && !denied) continue; // failed without effect (ENOENT, EEXIST, ...)
      straceEvents++;
      const p = st.procs.get(owner);
      const proc = describe(p);
      const match = hooked.has(owner) ? explains(e, owner) : undefined;
      const site = match ? siteOf(match, config.root) : undefined;
      const origin = hooked.has(owner) ? undefined : originOf(p);
      const originSite = origin ? siteOf(origin, config.root).site : undefined;
      const test = match?.test ?? startTest.get(owner) ?? origin?.test ?? (p?.parent !== undefined ? startTest.get(p.parent) : undefined);
      const base = { source: 'strace' as const, kind: e.kind, op: e.syscall, target: e.target, process: proc };
      if (denied) {
        report({ rule: 'sandbox-denied', fail: true, ...base, origin: originSite, detail: e.errno, ...site }, test);
        capture({ ...base, rule: 'sandbox-denied', basis: '', origin: originSite, ...site }, test);
        continue;
      }
      if (allowed(config.ignore, e.kind, e.target)) {
        capture({ ...base, basis: 'ignore', origin: originSite }, test);
      } else if (match) {
        // Seen by the JS hook too: counted on that row
        const row = rowOf.get(match);
        if (row && !confirmedRecs.has(match)) row.confirmed++;
        confirmedRecs.add(match);
      } else if (hooked.has(owner)) {
        if (allowed(config.allow.runtime, e.kind, e.target)) capture({ ...base, basis: 'allow.runtime(strace のみ)' }, test);
        else {
          report({ rule: 'strace-only', fail: true, ...base }, test);
          capture({ ...base, rule: 'strace-only', basis: '' }, test);
        }
      } else if (allowed(config.allow.unhooked, e.kind, e.target)) {
        capture({ ...base, basis: 'allow.unhooked', origin: originSite }, test);
      } else {
        report({ rule: 'unhooked-not-allowed', fail: true, ...base, origin: originSite }, test);
        capture({ ...base, rule: 'unhooked-not-allowed', basis: '', origin: originSite }, test);
      }
    }
  }

  if (input.exitCode !== undefined && input.exitCode !== 0)
    report({ rule: 'tests-failed', fail: true, detail: `exit code ${input.exitCode}` });

  let lines: Summary['lines'];
  let functions: Summary['functions'];
  let branches: Summary['branches'];
  if (input.coverage) {
    const total = input.coverage.reduce((n, c) => n + c.lines, 0);
    const cov = input.coverage.reduce((n, c) => n + c.covered, 0);
    lines = { total, covered: cov };
    const sum = (k: 'functions' | 'branches') => ({
      total: input.coverage!.reduce((n, c) => n + c[k].total, 0),
      covered: input.coverage!.reduce((n, c) => n + c[k].covered, 0),
    });
    functions = sum('functions');
    branches = sum('branches');
    for (const [name, got] of [['functions', functions], ['branches', branches]] as const) {
      const want = config.coverage[name];
      if (want !== undefined && got.total > 0 && (got.covered / got.total) * 100 < want)
        report({ rule: 'coverage-below', fail: true, detail: `${name} ${((got.covered / got.total) * 100).toFixed(1)}% < ${want}%` });
    }
    for (const c of input.coverage)
      for (const pr of c.problems) report({ rule: 'coverage-ignore-invalid', fail: true, site: `${path.relative(config.root, c.file)}:${pr.line}`, detail: pr.message });
    const min = config.coverage.lines;
    if (min !== undefined && total > 0 && (cov / total) * 100 < min)
      report({ rule: 'coverage-below', fail: true, detail: `lines ${((cov / total) * 100).toFixed(1)}% < ${min}%` });
  }

  // Annotations not seen by the hook. With line coverage: were their lines run at all? (dynamic: only coverage can tell)
  const byFile = new Map((input.coverage ?? []).map((c) => [c.file, c]));
  const executed = (a: Annotation): boolean | undefined => {
    const c = byFile.get(a.file);
    if (!c) return undefined;
    const lines = lint.sinks.filter((k) => k.file === a.file && k.kind === a.kind && k.line >= a.start && k.line <= a.end).map((k) => k.line);
    return !c.notLoaded && lines.some((l) => !c.uncovered.includes(l));
  };
  for (const a of lint.annotations) {
    if (covered.has(a)) continue;
    const run = executed(a);
    if (a.kind === 'dynamic' && run !== false) continue; // not recorded at run time; without coverage, unknown
    const site = `${path.relative(config.root, a.file)}:${a.line}`;
    report({ rule: run ? 'executed-unrecorded' : 'uncovered', fail: false, kind: a.kind, site, detail: a.patterns.join(', ') });
  }

  const order: Rule[] = Object.keys(RULE_TEXT) as Rule[];
  const list = [...findings.values()].sort((a, b) => order.indexOf(a.rule) - order.indexOf(b.rule) || cmp(a.site ?? '', b.site ?? ''));
  // Failures first, then by what allowed them (annotations, tests, dependencies, runtime, ...)
  const basisOrder = (c: Capture) => (c.rule ? 0 : c.basis.startsWith('注釈') ? 1 : c.basis.startsWith('allow.dependencies') ? 2 : c.basis === 'allow.tests' ? 3 : 4);
  const capList = [...captures.values()].sort(
    (a, b) => basisOrder(a) - basisOrder(b) || cmp(a.basis, b.basis) || cmp(a.site ?? a.process ?? '', b.site ?? b.process ?? '') || cmp(a.kind, b.kind),
  );
  return {
    findings: list,
    captures: capList,
    summary: {
      hookEvents,
      straceEvents,
      processes: st?.procs.size ?? 0,
      hookedProcesses: hooked.size,
      sinks: lint.sinks.length,
      annotations: lint.annotations.filter((a) => a.kind !== 'dynamic').length,
      covered: covered.size,
      lines,
      functions,
      branches,
    },
  };
}

function siteOf(r: HookRecord, root: string): { site?: string; pkg?: string } {
  const frames = [...parseStack(r.stack ?? ''), ...(r.via ? parseStack(r.via.stack) : [])].filter((f) => !isInternal(f.file));
  const own = frames.find((f) => !packageOf(f.file));
  const pkg = frames[0] ? packageOf(frames[0].file) : undefined;
  return { site: own ? `${path.relative(root, own.file)}:${own.line}` : undefined, pkg };
}

export function readHookLogs(dir: string): HookRecord[] {
  if (!fs.existsSync(dir)) return [];
  const out: HookRecord[] = [];
  for (const f of fs.readdirSync(dir).sort()) {
    if (!f.endsWith('.jsonl')) continue;
    for (const line of fs.readFileSync(path.join(dir, f), 'utf8').split('\n')) if (line.trim()) out.push(JSON.parse(line) as HookRecord);
  }
  return out;
}

export function readStrace(file: string, cwd: string): StraceResult | undefined {
  return fs.existsSync(file) ? parseStrace(fs.readFileSync(file, 'utf8'), cwd) : undefined;
}

function pct(n: number, d: number): string {
  return d === 0 ? '-' : `${((n / d) * 100).toFixed(1)}%`;
}

function cell(s: string | undefined): string {
  return (s ?? '').replace(/\|/g, '\\|').replace(/\n/g, ' ');
}

export function markdown(findings: Finding[], summary: Summary, captures: Capture[] = [], coverage?: FileCoverage[], lint?: LintResult, root = ''): string {
  const fails = findings.filter((f) => f.fail);
  const reports = findings.filter((f) => !f.fail);
  const out: string[] = ['# pawtrail の結果', ''];
  out.push(fails.length ? `**失敗: ${fails.length} 件**` : '**失敗はありません**', '');
  out.push(
    `- 記録: JS フック ${summary.hookEvents} 件、strace ${summary.straceEvents} 件(プロセス ${summary.processes}、うち JS フックあり ${summary.hookedProcesses})`,
    `- sink ${summary.sinks} か所、実行時に確かめられる注釈 ${summary.annotations} 件のうち、テストで通ったもの ${summary.covered} 件`,
    ...(summary.lines ? [`- 行カバレッジ(全プロセス): ${pct(summary.lines.covered, summary.lines.total)}(${summary.lines.covered} / ${summary.lines.total} 行)`] : []),
    ...(summary.functions && summary.branches
      ? [
          `- 関数: ${pct(summary.functions.covered, summary.functions.total)}(${summary.functions.covered} / ${summary.functions.total})、分岐: ${pct(summary.branches.covered, summary.branches.total)}(${summary.branches.covered} / ${summary.branches.total})`,
        ]
      : []),
    '',
  );
  if (fails.length) {
    out.push('## 失敗', '', '| 判定 | 種類 | 操作 | 宛先 | 発生箇所 | パッケージ | プロセス | テスト | 回数 |', '|---|---|---|---|---|---|---|---|---|');
    for (const f of fails)
      out.push(
        `| ${RULE_TEXT[f.rule]}${f.detail ? ` (${cell(f.detail)})` : ''} | ${f.kind ?? ''} | ${cell(f.op)} | ${cell(f.targets.join(' / '))} | ${cell(f.site ?? (f.origin ? `起動元 ${f.origin}` : undefined))} | ${cell(f.pkg)} | ${cell(f.process)} | ${cell(f.tests.join(' / '))} | ${f.count} |`,
      );
    out.push('');
  }
  if (reports.length) {
    out.push('## 報告: 記録で確かめられなかった注釈', '', '| 注釈 | 種類 | パターン | 状態 |', '|---|---|---|---|');
    for (const f of reports) out.push(`| ${cell(f.site)} | ${f.kind} | ${cell(f.detail)} | ${RULE_TEXT[f.rule]} |`);
    out.push('');
  }
  if (coverage?.length) {
    out.push(
      '## カバレッジ',
      '',
      'テストを走らせたすべてのプロセス(子プロセス・Worker を含む)のカバレッジを合わせたものです。「分岐」は V8 のブロック(if/else、?:、&&・||・?? の右側、catch、ループの本体など)。「sink」は外部操作の箇所のうち、通らなかったもの / 全体です。',
      '',
      '| ファイル | 行 | 関数 | 分岐 | sink | 通らなかった行 | 除外した行 |',
      '|---|---|---|---|---|---|---|',
    );
    for (const c of coverage) {
      const sinks = lint?.sinks.filter((k) => k.file === c.file) ?? [];
      const missed = sinks.filter((k) => c.uncovered.includes(k.line));
      const name = path.relative(root, c.file);
      const sinkCell = sinks.length ? `${missed.length ? `**${missed.length}**` : 0} / ${sinks.length}${missed.length ? `(${missed.map((k) => k.line).join(', ')} 行)` : ''}` : '';
      const ignoredCount = c.ignored.reduce((n, g) => n + g.lines.length, 0);
      out.push(
        `| ${cell(name)} | ${c.notLoaded ? '読み込まれていない' : pct(c.covered, c.lines)} | ${pct(c.functions.covered, c.functions.total)} | ${pct(c.branches.covered, c.branches.total)} | ${sinkCell} | ${cell(lineRanges(c.uncovered))} | ${ignoredCount || ''} |`,
      );
    }
    out.push('');
    const order = { high: 0, review: 1, low: 2 } as const;
    const missed = coverage
      .flatMap((c) => c.missed.map((m) => ({ file: path.relative(root, c.file), ...m })))
      .sort((a, b) => order[a.risk?.level ?? 'review'] - order[b.risk?.level ?? 'review'] || cmp(a.file, b.file) || a.line - b.line);
    const count = (lv: keyof typeof order) => missed.filter((m) => (m.risk?.level ?? 'review') === lv).length;
    out.push(`### 通らなかった処理(${missed.length} 件: 高 ${count('high')}、要確認 ${count('review')}、低 ${count('low')})`, '');
    if (missed.length) {
      out.push(
        'どのプロセスでも一度も呼ばれなかった関数と、一度も通らなかった分岐(if/else、?:、&&・||・?? の右側、catch など)です。外側が通らなかったものだけを出します(その中は出さない)。「分類」はコードの形だけで決める汎用の静的ルールです: **高** は外部操作(sink)か抜け道を含む、**要確認** は関数呼び出し・外の状態の書き換え・ループ・await を含む、**低** は値を返すだけ・制御だけ・例外を投げるだけ・ローカル変数だけ・空。',
        '',
        '| 分類 | 場所 | 種類 | 理由 | コード |',
        '|---|---|---|---|---|',
      );
      for (const m of missed)
        out.push(
          `| ${m.risk ? RISK_TEXT[m.risk.level] : ''} | ${cell(`${m.file}:${m.line}:${m.col}`)} | ${m.kind === 'function' ? `関数${m.name ? ` ${cell(m.name)}` : ''}` : '分岐'} | ${m.risk ? (CLASS_RULE_TEXT[m.risk.rule] ?? m.risk.rule) : ''} | \`${cell(m.code.replace(/`/g, "'"))}\` |`,
        );
    } else out.push('ありません。');
    out.push('');
    const ex = coverage.flatMap((c) => c.ignored.map((g) => ({ file: path.relative(root, c.file), ...g })));
    if (ex.length) {
      out.push(`### カバレッジから除外した行(${ex.length} 箇所)`, '', '| 分類 | 場所 | 除外した行 | 除外の理由 | 分類の理由 |', '|---|---|---|---|---|');
      for (const g of ex)
        out.push(
          `| ${g.risk ? RISK_TEXT[g.risk.level] : ''} | ${cell(`${g.file}:${g.line}`)} | ${cell(lineRanges(g.lines))} | ${cell(g.reason)} | ${g.risk ? (CLASS_RULE_TEXT[g.risk.rule] ?? g.risk.rule) : ''} |`,
        );
      out.push('');
    }
  }
  if (captures.length) {
    const ops = captures.reduce((n, c) => n + c.count, 0);
    const tool = captures.filter((c) => c.basis !== 'allow.tests');
    const tests = captures.filter((c) => c.basis === 'allow.tests');
    const head = '| 判定 | 根拠 | 記録 | 種類 | 操作 | 宛先(例) | 発生箇所 | パッケージ | プロセス | テスト(例) | 回数 | strace |\n|---|---|---|---|---|---|---|---|---|---|---|---|';
    const row = (c: Capture) =>
      `| ${c.rule ? `**失敗**: ${RULE_TEXT[c.rule]}` : '許可'} | ${cell(c.basis)} | ${c.source === 'js' ? 'JS' : 'strace'} | ${c.kind} | ${cell(c.ops.join(', '))} | ${cell(c.targets.join(' / '))} | ${cell(c.site ?? (c.origin ? `起動元 ${c.origin}` : undefined))} | ${cell(c.pkg)} | ${cell(c.process)} | ${cell(c.tests.join(' / '))} | ${c.count} | ${c.source === 'js' ? c.confirmed : ''} |`;
    out.push(
      '## 全キャプチャ一覧',
      '',
      `記録した外部操作 ${ops} 件です(許可されたものを含む)。「根拠」はその操作を通した注釈・設定、「strace」は JS の呼び出しの裏の syscall を strace でも確認できた件数です。`,
      '',
      `### ツール本体(${tool.length} 行)`,
      '',
      head,
      ...tool.map(row),
      '',
      `### テストコード(allow.tests、ファイルごと、${tests.length} 行)`,
      '',
      '<details><summary>開く</summary>',
      '',
      head,
      ...tests.map(row),
      '',
      '</details>',
      '',
    );
  }
  return out.join('\n');
}
