// pawtrail.json: what to lint, how to run the tests, and what is allowed besides the annotated sites.
import fs from 'node:fs';
import path from 'node:path';
import { type Kind, KINDS } from './patterns.mts';

export type Allow = Partial<Record<Kind, string[]>>;

export interface Config {
  /** Directory of pawtrail.json (the audited tool) */
  root: string;
  /** Files and directories whose sinks need pawtrail annotations */
  sources: string[];
  /** Directories of test code: operations whose site is here are checked against allow.tests instead of annotations */
  tests: string[];
  /** The command that runs the tests (run in root, inside the sandbox) */
  command: string[];
  /** Extra environment for the command (values may use pattern variables, e.g. {hosttmp}) */
  env: Record<string, string>;
  /** Extra writable directories inside the sandbox (besides its own temporary directory) */
  writable: string[];
  /**
   * Named targets for the annotations, bound for the test run: an annotation says `fs.write {repo}/**` (the intent), and the
   * config says what {repo} is while the tests run (e.g. `{tmp}/*`, the repositories the tests create). Values may use the
   * built-in variables and globs.
   */
  vars: Record<string, string>;
  allow: {
    /** Operations from test code */
    tests: Allow;
    /** Operations the runtime does by itself (no JS frame of the tool or a package, or only seen by strace) */
    runtime: Allow;
    /** Operations of processes without the JS hook (started with an empty environment, or not Node) */
    unhooked: Allow;
    /** Operations started inside a dependency package, by package name */
    dependencies: Record<string, Allow>;
  };
  /** Operations that are not reported at all (e.g. /dev/null) */
  ignore: Allow;
  /** Minimum coverage of the sources, in percent (below it the run fails); none by default */
  coverage: Coverage;
}

export const CONFIG_FILE = 'pawtrail.json';

function strings(v: unknown, what: string): string[] {
  if (v === undefined) return [];
  if (!Array.isArray(v) || v.some((x) => typeof x !== 'string')) throw new Error(`${CONFIG_FILE}: ${what} must be an array of strings`);
  return v;
}

function allow(v: unknown, what: string): Allow {
  if (v === undefined) return {};
  if (typeof v !== 'object' || v === null || Array.isArray(v)) throw new Error(`${CONFIG_FILE}: ${what} must be an object`);
  const out: Allow = {};
  for (const [k, p] of Object.entries(v)) {
    if (!KINDS.includes(k as Kind)) throw new Error(`${CONFIG_FILE}: ${what}: unknown kind "${k}" (one of ${KINDS.join(', ')})`);
    out[k as Kind] = strings(p, `${what}.${k}`);
  }
  return out;
}

export type Coverage = { lines?: number; functions?: number; branches?: number };

function coverageOf(v: unknown): Coverage {
  if (v === undefined) return {};
  const bad = () => new Error(`${CONFIG_FILE}: coverage must be { "lines"?, "functions"?, "branches"? } with percents 0-100`);
  if (typeof v !== 'object' || v === null || Array.isArray(v)) throw bad();
  const out: Coverage = {};
  for (const [k, n] of Object.entries(v)) {
    if (!['lines', 'functions', 'branches'].includes(k) || typeof n !== 'number' || n < 0 || n > 100) throw bad();
    out[k as keyof Coverage] = n;
  }
  return out;
}

export function loadConfig(dir: string): Config {
  const root = path.resolve(dir);
  const file = path.join(root, CONFIG_FILE);
  const raw = JSON.parse(fs.readFileSync(file, 'utf8')) as Record<string, unknown>;
  const known = ['$comment', 'sources', 'tests', 'command', 'env', 'writable', 'vars', 'allow', 'ignore', 'coverage'];
  for (const k of Object.keys(raw)) if (!known.includes(k)) throw new Error(`${CONFIG_FILE}: unknown field "${k}"`);
  const a = (raw.allow ?? {}) as Record<string, unknown>;
  for (const k of Object.keys(a)) if (!['tests', 'runtime', 'unhooked', 'dependencies'].includes(k)) throw new Error(`${CONFIG_FILE}: unknown field "allow.${k}"`);
  const deps: Record<string, Allow> = {};
  for (const [pkg, v] of Object.entries((a.dependencies ?? {}) as Record<string, unknown>)) deps[pkg] = allow(v, `allow.dependencies.${pkg}`);
  const command = strings(raw.command, 'command');
  if (command.length === 0) throw new Error(`${CONFIG_FILE}: command is required`);
  const env = (raw.env ?? {}) as Record<string, string>;
  for (const [k, v] of Object.entries(env)) if (typeof v !== 'string') throw new Error(`${CONFIG_FILE}: env.${k} must be a string`);
  const vars = (raw.vars ?? {}) as Record<string, string>;
  for (const [k, v] of Object.entries(vars)) if (typeof v !== 'string') throw new Error(`${CONFIG_FILE}: vars.${k} must be a string`);
  return {
    root,
    sources: strings(raw.sources, 'sources'),
    tests: strings(raw.tests, 'tests'),
    command,
    env,
    writable: strings(raw.writable, 'writable'),
    vars,
    allow: {
      tests: allow(a.tests, 'allow.tests'),
      runtime: allow(a.runtime, 'allow.runtime'),
      unhooked: allow(a.unhooked, 'allow.unhooked'),
      dependencies: deps,
    },
    ignore: allow(raw.ignore, 'ignore'),
    coverage: coverageOf(raw.coverage),
  };
}
