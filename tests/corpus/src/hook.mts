// The recording hook. Loaded into every audited Node process with NODE_OPTIONS=--import=<this file>; writes one JSON line per
// external operation to $PAWTRAIL_LOG_DIR/hook-<pid>.jsonl.
//
// It wraps the public APIs (fs writes, net/tls connections, child processes, workers, native addons, fetch) and records the
// operation, its target and the JS stack at the call. It is for attribution only and can be bypassed (process.binding,
// native code, child processes started with an empty environment): the sandbox enforces, strace catches what this misses.
// It must not change behavior: every wrapper calls the original with the same arguments and returns its result.
import { AsyncLocalStorage } from 'node:async_hooks';
import childProcess from 'node:child_process';
import fs from 'node:fs';
import { createRequire, syncBuiltinESMExports } from 'node:module';
import net from 'node:net';
import path from 'node:path';
import tls from 'node:tls';
import workerThreads from 'node:worker_threads';

const dir = process.env.PAWTRAIL_LOG_DIR;
const SELF = new URL(import.meta.url).pathname;
const SELF_DIR = path.dirname(SELF);

type Kind = 'fs.write' | 'net' | 'exec' | 'worker' | 'addon';

/** The current test's name (set by the node:test wrapper below) and the call site of an enclosing fetch() */
const ctx = new AsyncLocalStorage<{ test?: string; via?: { op: string; target: string; stack: string } }>();

// Originals, captured before patching (the hook's own writes must not be recorded)
// pawtrail: fs.write ** -- the hook's own log in $PAWTRAIL_LOG_DIR (the originals, so its writes are not recorded)
const openSync = fs.openSync;
const writeSync = fs.writeSync;
// pawtrail: fs.write ** -- see openSync
const mkdirSync = fs.mkdirSync;

/** The test that started this process (set by the parent's hook around spawn) */
const inheritedTest = process.env.PAWTRAIL_TEST || undefined;

let fd = -1;
let busy = false;
let seq = 0;

function out(rec: Record<string, unknown>): void {
  if (!dir) return;
  if (fd < 0) {
    mkdirSync(dir, { recursive: true });
    fd = openSync(path.join(dir, `hook-${process.pid}-${workerThreads.threadId}.jsonl`), 'a');
  }
  writeSync(fd, JSON.stringify(rec) + '\n');
}

function stackNow(): string {
  const limit = Error.stackTraceLimit;
  Error.stackTraceLimit = 64;
  const s = new Error().stack ?? '';
  Error.stackTraceLimit = limit;
  // Drop the "Error" line and the hook's own frames
  return s
    .split('\n')
    .slice(1)
    .filter((l) => !l.includes(SELF_DIR))
    .join('\n');
}

function record(kind: Kind, op: string, target: string, extra?: Record<string, unknown>): void {
  if (busy) return;
  busy = true;
  try {
    const c = ctx.getStore();
    out({
      seq: seq++,
      t: Date.now(),
      pid: process.pid,
      thread: workerThreads.threadId,
      kind,
      op,
      target,
      cwd: process.cwd(),
      test: c?.test ?? inheritedTest,
      stack: stackNow(),
      via: c?.via,
      ...extra,
    });
  } catch {
    // Never break the audited program
  } finally {
    busy = false;
  }
}

/**
 * The path as the kernel will see it: absolute, but NOT normalized (`link/..` must stay, since the kernel follows the link
 * before going up); verify resolves it the way the kernel does
 */
function abs(p: unknown): string {
  if (p instanceof URL) return decodeURIComponent(p.pathname);
  if (Buffer.isBuffer(p)) p = p.toString();
  if (typeof p === 'number') return `fd:${p}`;
  if (typeof p !== 'string') return String(p);
  return p.startsWith('/') ? p : `${process.cwd()}/${p}`;
}

function wrap<T extends object>(obj: T, name: string, fn: (args: unknown[]) => void): void {
  const orig = (obj as Record<string, unknown>)[name];
  if (typeof orig !== 'function') return;
  const wrapped = function (this: unknown, ...args: unknown[]) {
    fn(args);
    return (orig as (...a: unknown[]) => unknown).apply(this, args);
  };
  Object.defineProperties(wrapped, Object.getOwnPropertyDescriptors(orig));
  (obj as Record<string, unknown>)[name] = wrapped;
}

// --- fs: operations that create, change or remove files ---
const WRITE_FLAGS = /[wa+]/;
function isWriteFlags(flags: unknown): boolean {
  if (flags === undefined) return false;
  if (typeof flags === 'number') return (flags & (fs.constants.O_WRONLY | fs.constants.O_RDWR | fs.constants.O_CREAT)) !== 0;
  return typeof flags === 'string' && WRITE_FLAGS.test(flags);
}

const FS_ONE = ['writeFile', 'appendFile', 'mkdir', 'mkdtemp', 'rm', 'rmdir', 'unlink', 'truncate', 'chmod', 'chown', 'utimes', 'lchown', 'lutimes'];
const FS_TWO = ['rename', 'copyFile', 'cp', 'link', 'symlink'];

function patchFs(api: Record<string, unknown>, suffixes: string[]): void {
  for (const s of suffixes) {
    for (const name of FS_ONE) wrap(api, name + s, (a) => record('fs.write', name, abs(a[0])));
    // symlink(target, path): the created file is the second argument; the others write to the second one too
    for (const name of FS_TWO) wrap(api, name + s, (a) => record('fs.write', name, abs(a[1]), { from: abs(a[0]) }));
    wrap(api, 'open' + s, (a) => {
      if (isWriteFlags(a[1])) record('fs.write', 'open', abs(a[0]), { flags: a[1] });
    });
  }
}
patchFs(fs as unknown as Record<string, unknown>, ['', 'Sync']);
patchFs(fs.promises as unknown as Record<string, unknown>, ['']);
wrap(fs, 'createWriteStream', (a) => record('fs.write', 'createWriteStream', abs(a[0])));

// --- net / tls: outgoing connections (http, https, undici and fetch all end up here) ---
function connTarget(args: unknown[]): string {
  const a0 = args[0];
  if (Array.isArray(a0)) return connTarget(a0); // normalized args from net internals
  if (a0 && typeof a0 === 'object') {
    const o = a0 as { path?: string; host?: string; port?: number | string };
    if (o.path) return `unix:${o.path}`;
    return `${o.host ?? 'localhost'}:${o.port}`;
  }
  if (typeof a0 === 'string' && !/^\d+$/.test(a0)) return `unix:${a0}`;
  return `${typeof args[1] === 'string' ? args[1] : 'localhost'}:${a0}`;
}
// pawtrail: net * -- wraps connect to record it (does not connect by itself)
wrap(net.Socket.prototype, 'connect', (a) => record('net', 'connect', connTarget(a)));
wrap(tls, 'connect', (a) => record('net', 'tls.connect', connTarget(a)));

// fetch: record at the call (the connection itself happens later, after the caller's stack is gone), and carry the call
// site to the connection through AsyncLocalStorage
// pawtrail: net * -- wraps the global fetch to record it (does not fetch by itself)
const origFetch = globalThis.fetch;
if (typeof origFetch === 'function') {
  // pawtrail: net * -- see origFetch
  globalThis.fetch = function (this: unknown, input: unknown, init?: unknown) {
    const url = input instanceof Request ? input.url : String(input);
    let target = url;
    try {
      const u = new URL(url);
      target = `${u.hostname}:${u.port || (u.protocol === 'https:' ? 443 : 80)}`;
    } catch {}
    record('net', 'fetch', target, { url });
    const store = { ...ctx.getStore(), via: { op: 'fetch', target, stack: stackNow() } };
    return ctx.run(store, () => (origFetch as (...a: unknown[]) => unknown).call(this, input, init));
  } as typeof fetch;
}

// --- child processes and workers ---
for (const name of ['spawn', 'spawnSync', 'exec', 'execSync', 'execFile', 'execFileSync', 'fork']) {
  const orig = (childProcess as unknown as Record<string, (...a: unknown[]) => unknown>)[name];
  const wrapped = function (this: unknown, ...a: unknown[]) {
    const file = String(a[0]);
    const target = name === 'fork' ? process.execPath : name.startsWith('exec') && !name.startsWith('execFile') ? file.split(/\s+/)[0] : file;
    record('exec', name, target, { args: Array.isArray(a[1]) ? a[1].map(String) : undefined });
    // Children that inherit the environment learn the current test (the environment is copied synchronously by spawn)
    const test = ctx.getStore()?.test ?? inheritedTest;
    // An explicit env copied from ours (it has the log directory, so the child is audited too) gets the test in a copy
    const oi = a.findIndex((x, i) => i > 0 && x !== null && typeof x === 'object' && !Array.isArray(x));
    const opts = oi > 0 ? (a[oi] as { env?: Record<string, string> }) : undefined;
    if (test && opts?.env && opts.env.PAWTRAIL_LOG_DIR) a[oi] = { ...opts, env: { ...opts.env, PAWTRAIL_TEST: test } };
    const prev = process.env.PAWTRAIL_TEST;
    if (test) process.env.PAWTRAIL_TEST = test;
    try {
      return orig.apply(this, a);
    } finally {
      if (prev === undefined) delete process.env.PAWTRAIL_TEST;
      else process.env.PAWTRAIL_TEST = prev;
    }
  };
  Object.defineProperties(wrapped, Object.getOwnPropertyDescriptors(orig));
  (childProcess as unknown as Record<string, unknown>)[name] = wrapped;
}
// pawtrail: worker ** -- wraps Worker to record it (starts no worker by itself)
const OrigWorker = workerThreads.Worker;
// pawtrail: worker ** -- see OrigWorker
workerThreads.Worker = class extends OrigWorker {
  constructor(filename: string | URL, options?: workerThreads.WorkerOptions) {
    record('worker', 'Worker', filename instanceof URL ? filename.pathname : options?.eval ? '<eval>' : abs(filename));
    super(filename, options);
  }
} as typeof OrigWorker;

wrap(process, 'dlopen', (a) => record('addon', 'dlopen', abs((a[1] as string) ?? '')));

syncBuiltinESMExports();

// --- test names: wrap node:test's test()/it() so the current test is known to every record ---
try {
  // pawtrail: dynamic -- loads node:test to wrap test() and it()
  const require = createRequire(import.meta.url);
  const nodeTest = require('node:test') as Record<string, unknown> & ((...a: unknown[]) => unknown);
  const wrapTest = (orig: (...a: unknown[]) => unknown) =>
    function (this: unknown, ...args: unknown[]) {
      const i = args.findIndex((x) => typeof x === 'function');
      if (i >= 0) {
        const fn = args[i] as (...a: unknown[]) => unknown;
        const name = typeof args[0] === 'string' ? args[0] : fn.name;
        args[i] = function (this: unknown, ...targs: unknown[]) {
          const t = targs[0] as { fullName?: string; name?: string } | undefined;
          return ctx.run({ ...ctx.getStore(), test: t?.fullName ?? t?.name ?? name }, () => fn.apply(this, targs));
        };
      }
      return orig.apply(this, args);
    };
  for (const name of ['test', 'it']) {
    const orig = nodeTest[name];
    if (typeof orig === 'function') {
      const w = wrapTest(orig as (...a: unknown[]) => unknown);
      Object.defineProperties(w, Object.getOwnPropertyDescriptors(orig));
      nodeTest[name] = w;
    }
  }
  syncBuiltinESMExports();
} catch {}

out({ seq: seq++, t: Date.now(), pid: process.pid, thread: workerThreads.threadId, kind: 'start', argv: process.argv, execArgv: process.execArgv, cwd: process.cwd(), test: inheritedTest });
