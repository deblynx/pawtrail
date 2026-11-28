// Runs the audited command inside the sandbox (bubblewrap: read-only file system except its own temporary directory, no
// network except loopback) under strace, with the JS hook in every Node process that inherits the environment.
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import type { Config } from './config.mts';
import { expand, type Vars } from './patterns.mts';
import { STRACE_SYSCALLS } from './strace.mts';

export const HOOK = new URL('./hook.mts', import.meta.url).pathname;

export interface RunPaths {
  out: string;
  tmp: string;
  hook: string;
  strace: string;
  /** V8 coverage of every process (NODE_V8_COVERAGE) */
  coverage: string;
}

/**
 * The sandbox's temporary directory (TMPDIR) is a fresh directory under the OS temp directory, not under --out: --out is
 * usually inside the audited repository, and tests that create "repositories" in TMPDIR would find the real one around it.
 * Its path is kept in <out>/tmpdir for verify.
 */
export function runPaths(out: string): RunPaths {
  const f = path.join(out, 'tmpdir');
  const tmp = fs.existsSync(f) ? fs.readFileSync(f, 'utf8').trim() : path.join(os.tmpdir(), 'pawtrail-tmp');
  return { out, tmp, hook: path.join(out, 'hook'), strace: path.join(out, 'strace.log'), coverage: path.join(out, 'coverage') };
}

/**
 * Removes the temporary directory of an earlier run. Tests may leave trees deeper than PATH_MAX there, which fs.rmSync can't
 * remove (ENAMETOOLONG); rm(1) walks them with openat. A failure is only a warning.
 */
function removeTree(dir: string): void {
  if (!dir.startsWith(os.tmpdir()) || !path.basename(dir).startsWith('pawtrail-tmp-')) return;
  // pawtrail: exec rm -- removes the temporary directory of the earlier run (see above)
  const r = spawnSync('rm', ['-rf', '--', dir], { stdio: 'ignore' });
  if (r.status !== 0) console.warn(`pawtrail: could not remove ${dir} (exit ${r.status})`);
}

/** Clears the output of an earlier run and creates the directories of a new one */
export function prepareRun(p: RunPaths): RunPaths {
  const f = path.join(p.out, 'tmpdir');
  if (fs.existsSync(f)) removeTree(fs.readFileSync(f, 'utf8').trim());
  // pawtrail: fs.write ** -- the output directory given with --out (logs, coverage)
  fs.rmSync(p.out, { recursive: true, force: true });
  // pawtrail: fs.write ** -- the output directory given with --out
  fs.mkdirSync(p.hook, { recursive: true });
  // pawtrail: fs.write ** -- the output directory given with --out
  fs.mkdirSync(p.coverage, { recursive: true });
  // pawtrail: fs.write {hosttmp}/pawtrail-tmp-* -- the sandbox's temporary directory
  const tmp = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'pawtrail-tmp-')));
  // pawtrail: fs.write ** -- the output directory given with --out
  fs.writeFileSync(f, tmp);
  return { ...p, tmp };
}

function have(cmd: string): boolean {
  // pawtrail: exec sh -- checks that bwrap and strace are installed
  return spawnSync('sh', ['-c', `command -v ${cmd}`], { stdio: 'ignore' }).status === 0;
}

export function sandboxArgs(config: Config, p: RunPaths, vars: Vars): string[] {
  const nodeOptions = [process.env.NODE_OPTIONS ?? '', `--import="${HOOK}"`].join(' ').trim();
  const args = ['--ro-bind', '/', '/', '--dev', '/dev', '--proc', '/proc', '--bind', p.out, p.out, '--bind', p.tmp, p.tmp];
  for (const w of config.writable) {
    const d = expand(w, vars);
    args.push('--bind', d, d);
  }
  args.push('--unshare-net', '--die-with-parent', '--chdir', config.root);
  // A node:test runner around the audit (its own tests) would turn the audited `node --test` into a silent child
  args.push('--unsetenv', 'NODE_TEST_CONTEXT');
  args.push('--setenv', 'NODE_V8_COVERAGE', p.coverage);
  args.push('--setenv', 'TMPDIR', p.tmp, '--setenv', 'PAWTRAIL_LOG_DIR', p.hook, '--setenv', 'NODE_OPTIONS', nodeOptions);
  for (const [k, v] of Object.entries(config.env)) args.push('--setenv', k, expand(v, vars));
  args.push('--', 'strace', '-f', '-qq', '-y', '-s', '4096', '-e', 'signal=none', '-e', `trace=${STRACE_SYSCALLS.join(',')}`, '-o', p.strace);
  args.push(...config.command);
  return args;
}

/** Runs the tests in the sandbox; returns the exit code of the command */
export function runSandboxed(config: Config, p: RunPaths, vars: Vars): number {
  for (const cmd of ['bwrap', 'strace'])
    if (!have(cmd)) throw new Error(`${cmd} is not installed (on Debian/Ubuntu: sudo apt-get install bubblewrap strace)`);
  // pawtrail: exec bwrap -- the sandbox that runs the audited tests
  const r = spawnSync('bwrap', sandboxArgs(config, p, vars), { stdio: 'inherit' });
  if (r.error) throw r.error;
  return r.status ?? 1;
}
