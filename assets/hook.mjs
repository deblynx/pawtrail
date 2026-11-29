// The recording hook (plain JavaScript: it runs inside the audited Node processes, any Node version with --import). Loaded into every audited Node process with NODE_OPTIONS=--import=<this file>; writes one JSON line per
// external operation to $PAWTRAIL_LOG_DIR/hook-<pid>.jsonl.
//
// It wraps the public APIs (fs writes, net/tls connections, UDP, child processes, workers, native addons, fetch) and records the
// operation, its target and the JS stack at the call. It is for attribution only and can be bypassed (process.binding,
// native code, child processes started with an empty environment): the sandbox enforces, strace catches what this misses.
// It must not change behavior: every wrapper calls the original with the same arguments and returns its result.
import { AsyncLocalStorage } from 'node:async_hooks';
import childProcess from 'node:child_process';
import dgram from 'node:dgram';
import fs from 'node:fs';
import { createRequire, syncBuiltinESMExports } from 'node:module';
import net from 'node:net';
import path from 'node:path';
import tls from 'node:tls';
import workerThreads from 'node:worker_threads';

const dir = process.env.PAWTRAIL_LOG_DIR;
const SELF = new URL(import.meta.url).pathname;
const SELF_DIR = path.dirname(SELF);

/** The current test's name (set by the node:test wrapper below) and the call site of an enclosing fetch() */
const ctx = new AsyncLocalStorage();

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

function out(rec) {
  if (!dir) return;
  if (fd < 0) {
    mkdirSync(dir, { recursive: true });
    fd = openSync(path.join(dir, `hook-${process.pid}-${workerThreads.threadId}.jsonl`), 'a');
  }
  writeSync(fd, JSON.stringify(rec) + '\n');
}

function stackNow() {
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

/**
 * How many wrapped calls are running: a record made inside one is Node calling its own public functions
 * (appendFileSync calls writeFileSync, rmSync rmdirSync, exec execFile), the same operation recorded already
 */
let inside = 0;

function record(kind, op, target, extra) {
  if (busy || inside > 0) return;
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
function abs(p) {
  if (p instanceof URL) return decodeURIComponent(p.pathname);
  if (Buffer.isBuffer(p)) p = p.toString();
  if (typeof p === 'number') return `fd:${p}`;
  if (typeof p !== 'string') return String(p);
  return p.startsWith('/') ? p : `${process.cwd()}/${p}`;
}

/**
 * Options whose values are data or may be secrets (a child's standard input, credentials, keys and certificates): only
 * that they were given is kept
 */
const SECRET_KEY = /^(input|body|data|auth|password|passwd|passphrase|secret|token|cookie|credentials?|key|cert|pfx|ca|crl|psk.*|.*(secret|token|password|apikey|api_key|privatekey|private_key))$/i;

/** The names of options and fields whose value is a secret (the end of the name: `--db-password`, `GITHUB_TOKEN`) */
const SECRET_NAMES = '(?:token|secret|password|passwd|pass|apikey|api_key|api-key|key|auth|credential)';
/** A quoted part of a shell word, or an escaped character; an unterminated quote runs to the end */
const QUOTED = `'[^']*(?:'|$)|"(?:[^"\\\\]|\\\\.)*(?:"|$)|\\\\.`;

/** Secrets written into strings (command lines, URLs): tokens of well-known services, private keys, key=value and Bearer */
const SECRET_TEXT = [
  [/-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(-----END [A-Z ]*PRIVATE KEY-----|$)/g, '<private key>'],
  [/\b(gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|sk-[A-Za-z0-9_-]{20,}|xox[abprs]-[A-Za-z0-9-]{10,}|AKIA[0-9A-Z]{16}|AIza[0-9A-Za-z_-]{30,}|glpat-[A-Za-z0-9_-]{20,})\b/g, '<secret>'],
  [/\b(Bearer|Basic|Token)\s+[A-Za-z0-9._~+\/=-]{8,}/gi, '$1 <secret>'],
  // name=value: the whole value, quoted parts included (`--password='a b'`), up to & or ; in a URL's query
  [new RegExp(`([?&;\\s-]|^)([A-Za-z0-9_-]*?${SECRET_NAMES}s?)([=:])(?:${QUOTED}|[^\\s&;'"\\\\])+`, 'gi'), '$1$2$3<secret>'],
  [/(\/\/[^\/\s:@]+):[^\/\s@]+@/g, '$1:<secret>@'],
  // `--password VALUE` written in one string (a shell command): the whole word as the shell reads it, quotes and escapes
  // included (`--password 'a b'`, `--password a\ b`)
  [new RegExp(`((?:^|\\s)-{1,2}[A-Za-z0-9_.-]*${SECRET_NAMES}s?)\\s+(?:${QUOTED}|[^\\s'"\\\\])+`, 'gi'), '$1 <secret>'],
];

/** An option that takes a secret as the next argument: `--password VALUE`, `--token VALUE`, `-api-key VALUE` */
const SECRET_FLAG = /^-{1,2}[A-Za-z0-9_.-]*(token|secret|password|passwd|pass|apikey|api_key|api-key|key|auth|credential)s?$/i;

function scrub(text) {
  return SECRET_TEXT.reduce((t, [re, to]) => t.replace(re, to), text);
}

/** An argument list (argv, spawn's args): the value after a secret option is masked too, then each argument */
function scrubArgs(args) {
  // the value after a secret option, whatever it starts with (a secret may start with "-"); a value is not an option
  let valueNext = false;
  return args.map((a) => {
    if (valueNext) {
      valueNext = false;
      return '<secret>';
    }
    valueNext = SECRET_FLAG.test(String(a));
    return scrub(String(a));
  });
}

/**
 * The arguments of a call, for the report (JSON-safe, short): functions are left out, data is only its size, environments
 * and headers are only their names, options that may hold data or secrets only that they were given, secrets in strings
 * are masked, long strings are cut
 */
function describe(value, depth = 0) {
  if (value === null || value === undefined || typeof value === 'number' || typeof value === 'boolean') return value;
  if (typeof value === 'string') {
    const t = scrub(value);
    return t.length > 200 ? t.slice(0, 200) + '…' : t;
  }
  if (typeof value === 'bigint') return String(value);
  if (typeof value === 'function' || typeof value === 'symbol') return undefined;
  if (value instanceof URL) return scrub(value.href);
  if (ArrayBuffer.isView(value) || value instanceof ArrayBuffer) return `<${value.byteLength} bytes>`;
  if (depth > 2) return '<…>';
  if (Array.isArray(value)) {
    const list = value.every((v) => typeof v === 'string') ? scrubArgs(value) : value;
    return list.slice(0, 50).map((v) => describe(v, depth + 1));
  }
  const out = {};
  for (const [k, v] of Object.entries(value).slice(0, 50)) {
    if (k === 'env' && v && typeof v === 'object') out[k] = `<${Object.keys(v).length} variables>`;
    else if (k === 'headers' && v && typeof v === 'object') out[k] = typeof v.keys === 'function' ? [...v.keys()] : Object.keys(v);
    else if (SECRET_KEY.test(k) && v != null) out[k] = typeof v === 'string' ? `<${v.length} characters>` : `<${k}>`;
    else {
      const d = describe(v, depth + 1);
      if (d !== undefined) out[k] = d;
    }
  }
  return out;
}

/** The arguments without the ones at the given positions (the target, the data written) */
function params(args, skip) {
  try {
    return args.flatMap((a, i) => {
      const d = skip.includes(i) || typeof a === 'function' ? undefined : describe(a);
      return d === undefined ? [] : [d];
    });
  } catch {
    return undefined;
  }
}

function wrap(obj, name, fn) {
  const orig = obj[name];
  if (typeof orig !== 'function') return;
  const wrapped = function (...args) {
    fn(args, this);
    inside++;
    try {
      return orig.apply(this, args);
    } finally {
      inside--;
    }
  };
  Object.defineProperties(wrapped, Object.getOwnPropertyDescriptors(orig));
  obj[name] = wrapped;
}

// --- fs: operations that create, change or remove files ---
const WRITE_FLAGS = /[wa+]/;
function isWriteFlags(flags) {
  if (flags === undefined) return false;
  if (typeof flags === 'number') return (flags & (fs.constants.O_WRONLY | fs.constants.O_RDWR | fs.constants.O_CREAT)) !== 0;
  return typeof flags === 'string' && WRITE_FLAGS.test(flags);
}

const FS_ONE = ['writeFile', 'appendFile', 'mkdir', 'mkdtemp', 'rm', 'rmdir', 'unlink', 'truncate', 'chmod', 'chown', 'utimes', 'lchown', 'lutimes'];
const FS_TWO = ['rename', 'copyFile', 'cp', 'link', 'symlink'];

function patchFs(api, suffixes) {
  for (const s of suffixes) {
    // writeFile/appendFile: the data is left out (its size is enough)
    const data = (name) => (name === 'writeFile' || name === 'appendFile' ? [0, 1] : [0]);
    for (const name of FS_ONE) wrap(api, name + s, (a) => record('fs.write', name, abs(a[0]), { params: params(a, data(name)) }));
    // symlink(target, path): the created file is the second argument; the others write to the second one too
    for (const name of FS_TWO) wrap(api, name + s, (a) => record('fs.write', name, abs(a[1]), { from: abs(a[0]), params: params(a, [1]) }));
    wrap(api, 'open' + s, (a) => {
      if (isWriteFlags(a[1])) record('fs.write', 'open', abs(a[0]), { flags: a[1], params: params(a, [0]) });
    });
  }
}
patchFs(fs, ['', 'Sync']);
patchFs(fs.promises, ['']);
wrap(fs, 'createWriteStream', (a) => record('fs.write', 'createWriteStream', abs(a[0]), { params: params(a, [0]) }));
// Through a descriptor: a file's metadata can be changed through one opened read-only. The target is the descriptor's path
const readlinkSync = fs.readlinkSync;
function fdPath(fd) {
  try {
    return readlinkSync(`/proc/self/fd/${fd}`);
  } catch {
    return `fd:${fd}`;
  }
}
for (const name of ['fchmod', 'fchown', 'futimes', 'ftruncate']) {
  for (const s of ['', 'Sync']) wrap(fs, name + s, (a) => record('fs.write', name, fdPath(a[0]), { params: params(a, [0]) }));
}

// --- net / tls: outgoing connections (http, https, undici and fetch all end up here) ---
function connTarget(args) {
  const a0 = args[0];
  if (Array.isArray(a0)) return connTarget(a0); // normalized args from net internals
  if (a0 && typeof a0 === 'object') {
    const o = a0;
    if (o.path) return `unix:${o.path}`;
    return `${o.host ?? 'localhost'}:${o.port}`;
  }
  if (typeof a0 === 'string' && !/^\d+$/.test(a0)) return `unix:${a0}`;
  return `${typeof args[1] === 'string' ? args[1] : 'localhost'}:${a0}`;
}
// pawtrail: net * -- wraps connect to record it (does not connect by itself)
wrap(net.Socket.prototype, 'connect', (a) => record('net', 'connect', connTarget(a), { params: params(Array.isArray(a[0]) ? a[0] : a, []) }));
wrap(tls, 'connect', (a) => record('net', 'tls.connect', connTarget(a), { params: params(a, []) }));

// --- dgram: UDP. The sink the lint sees (and the annotation it asks for) is createSocket, so a socket keeps the stack of
// its creation, and its connects and sends are recorded with that stack first: they are judged by createSocket's
// annotation. A connected socket's sends go where its connect said (recorded there); the others name their address ---
const CREATED = Symbol('pawtrail.created');
// pawtrail: net * -- wraps createSocket to keep where the socket was created (does not send by itself)
const origCreateSocket = dgram.createSocket;
// pawtrail: net * -- see origCreateSocket
dgram.createSocket = function (...args) {
  const socket = origCreateSocket.apply(this, args);
  try {
    socket[CREATED] = stackNow();
  } catch {}
  return socket;
};
const udpTarget = (port, address) => `${typeof address === 'string' && address ? address : 'localhost'}:${port}`;
const udpStack = (socket) => (socket?.[CREATED] ? { stack: `${socket[CREATED]}\n${stackNow()}` } : {});
wrap(dgram.Socket.prototype, 'connect', (a, socket) =>
  record('net', 'dgram.connect', udpTarget(a[0], a[1]), { params: params(a, []), ...udpStack(socket) }),
);
wrap(dgram.Socket.prototype, 'send', (a, socket) => {
  try {
    socket.remoteAddress(); // throws unless connected
    return;
  } catch {}
  // An unbound socket binds first, then Node calls send again by itself: only the caller's call is recorded
  if (!stackNow().split('\n').some((l) => l.trim() && !/[( ]node:/.test(l))) return;
  // send(msg[, offset, length], port[, address][, callback]), read as Node reads it
  const [port, address] = a[4] || (a[3] && typeof a[3] !== 'function') ? [a[3], a[4]] : [a[1], a[2]];
  if (port === undefined || typeof port === 'function') return;
  record('net', 'dgram.send', udpTarget(port, address), { params: params(a, [0]), ...udpStack(socket) });
});

// fetch: record at the call (the connection itself happens later, after the caller's stack is gone), and carry the call
// site to the connection through AsyncLocalStorage
// pawtrail: net * -- wraps the global fetch to record it (does not fetch by itself)
const origFetch = globalThis.fetch;
if (typeof origFetch === 'function') {
  // pawtrail: net * -- see origFetch
  globalThis.fetch = function (input, init) {
    const url = input instanceof Request ? input.url : String(input);
    let target = url;
    try {
      const u = new URL(url);
      target = `${u.hostname}:${u.port || (u.protocol === 'https:' ? 443 : 80)}`;
    } catch {}
    record('net', 'fetch', target, { url, params: params([url, init], []) });
    const store = { ...ctx.getStore(), via: { op: 'fetch', target, stack: stackNow() } };
    return ctx.run(store, () => origFetch.call(this, input, init));
  };
}

// --- child processes and workers ---
for (const name of ['spawn', 'spawnSync', 'exec', 'execSync', 'execFile', 'execFileSync', 'fork']) {
  const orig = childProcess[name];
  const wrapped = function (...a) {
    const file = String(a[0]);
    const target = name === 'fork' ? process.execPath : name.startsWith('exec') && !name.startsWith('execFile') ? file.split(/\s+/)[0] : file;
    record('exec', name, target, { args: Array.isArray(a[1]) ? scrubArgs(a[1].map(String)) : undefined, params: params(a, [0]) });
    // Children that inherit the environment learn the current test (the environment is copied synchronously by spawn)
    const test = ctx.getStore()?.test ?? inheritedTest;
    // An explicit env copied from ours (it has the log directory, so the child is audited too) gets the test in a copy
    const oi = a.findIndex((x, i) => i > 0 && x !== null && typeof x === 'object' && !Array.isArray(x));
    const opts = oi > 0 ? a[oi] : undefined;
    if (test && opts?.env && opts.env.PAWTRAIL_LOG_DIR) a[oi] = { ...opts, env: { ...opts.env, PAWTRAIL_TEST: test } };
    const prev = process.env.PAWTRAIL_TEST;
    if (test) process.env.PAWTRAIL_TEST = test;
    inside++;
    try {
      return orig.apply(this, a);
    } finally {
      inside--;
      if (prev === undefined) delete process.env.PAWTRAIL_TEST;
      else process.env.PAWTRAIL_TEST = prev;
    }
  };
  Object.defineProperties(wrapped, Object.getOwnPropertyDescriptors(orig));
  childProcess[name] = wrapped;
}
// pawtrail: worker ** -- wraps Worker to record it (starts no worker by itself)
const OrigWorker = workerThreads.Worker;
// pawtrail: worker ** -- see OrigWorker
workerThreads.Worker = class extends OrigWorker {
  constructor(filename, options) {
    record('worker', 'Worker', filename instanceof URL ? filename.pathname : options?.eval ? '<eval>' : abs(filename), { params: params([options], []) });
    super(filename, options);
  }
};

wrap(process, 'dlopen', (a) => record('addon', 'dlopen', abs(a[1] ?? '')));

syncBuiltinESMExports();

// --- test names: wrap node:test's test()/it() so the current test is known to every record ---
try {
  // pawtrail: dynamic -- loads node:test to wrap test() and it()
  const require = createRequire(import.meta.url);
  const nodeTest = require('node:test');
  const wrapTest = (orig) =>
    function (...args) {
      const i = args.findIndex((x) => typeof x === 'function');
      if (i >= 0) {
        const fn = args[i];
        const name = typeof args[0] === 'string' ? args[0] : fn.name;
        args[i] = function (...targs) {
          const t = targs[0];
          return ctx.run({ ...ctx.getStore(), test: t?.fullName ?? t?.name ?? name }, () => fn.apply(this, targs));
        };
      }
      return orig.apply(this, args);
    };
  for (const name of ['test', 'it']) {
    const orig = nodeTest[name];
    if (typeof orig === 'function') {
      const w = wrapTest(orig);
      Object.defineProperties(w, Object.getOwnPropertyDescriptors(orig));
      nodeTest[name] = w;
    }
  }
  syncBuiltinESMExports();
} catch {}

out({ seq: seq++, t: Date.now(), pid: process.pid, thread: workerThreads.threadId, kind: 'start', argv: scrubArgs(process.argv), execArgv: scrubArgs(process.execArgv), cwd: process.cwd(), test: inheritedTest });
