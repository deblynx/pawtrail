// Parsing `strace -f -y` output into external operations, attributed to processes (thread ids are mapped to their thread
// group through clone(CLONE_THREAD)).

export const STRACE_SYSCALLS = [
  'open', 'openat', 'openat2', 'creat',
  'mkdir', 'mkdirat', 'unlink', 'unlinkat', 'rmdir', 'rename', 'renameat', 'renameat2',
  'link', 'linkat', 'symlink', 'symlinkat', 'truncate', 'chmod', 'fchmodat',
  'chdir', 'fchdir',
  'connect', 'sendto',
  'execve', 'execveat', 'clone', 'clone3', 'fork', 'vfork',
];

export interface SysEvent {
  tid: number;
  pid: number; // thread group (process) id
  kind: 'fs.write' | 'net' | 'exec';
  syscall: string;
  /** Absolute path, `ip:port`, `[ipv6]:port` or `unix:/path` */
  target: string;
  /** Second path (rename source, link source) */
  other?: string;
  ok: boolean;
  errno?: string;
  line: number;
}

export interface Proc {
  pid: number;
  parent?: number;
  exe?: string;
  argv?: string[];
  cwd?: string;
}

export interface StraceResult {
  events: SysEvent[];
  procs: Map<number, Proc>;
  /** The first traced process (the audited command) */
  root?: number;
}

/** Decodes a C string literal as printed by strace (octal and hex escapes are raw bytes) */
export function cstring(s: string): string {
  const bytes: number[] = [];
  for (let i = 0; i < s.length; i++) {
    const c = s[i];
    if (c !== '\\') {
      bytes.push(...Buffer.from(c));
      continue;
    }
    const n = s[++i];
    if (n === 'x') {
      bytes.push(parseInt(s.slice(i + 1, i + 3), 16));
      i += 2;
    } else if (n >= '0' && n <= '7') {
      let j = i;
      while (j < i + 3 && s[j] >= '0' && s[j] <= '7') j++;
      bytes.push(parseInt(s.slice(i, j), 8));
      i = j - 1;
    } else bytes.push(({ n: 10, t: 9, r: 13, v: 11, f: 12, '"': 34, '\\': 92 } as Record<string, number>)[n] ?? n.charCodeAt(0));
  }
  return Buffer.from(bytes).toString('utf8');
}

/** Splits the argument list at top-level commas (outside strings, braces and brackets) */
function splitArgs(s: string): string[] {
  const out: string[] = [];
  let depth = 0;
  let inStr = false;
  let cur = '';
  for (let i = 0; i < s.length; i++) {
    const c = s[i];
    if (inStr) {
      cur += c;
      if (c === '\\') cur += s[++i] ?? '';
      else if (c === '"') inStr = false;
      continue;
    }
    if (c === '"') inStr = true;
    else if (c === '{' || c === '[' || c === '(') depth++;
    else if (c === '}' || c === ']' || c === ')') depth--;
    if (c === ',' && depth === 0) {
      out.push(cur.trim());
      cur = '';
    } else cur += c;
  }
  if (cur.trim()) out.push(cur.trim());
  return out;
}

const STR = /^"((?:[^"\\]|\\.)*)"(\.\.\.)?$/;
function str(arg: string | undefined): string | undefined {
  const m = arg ? STR.exec(arg) : null;
  return m ? cstring(m[1]) : undefined;
}

/** The directory an `*at` dirfd argument refers to (`AT_FDCWD</cwd>`, `5</dir>`), as decoded by -y */
function dirfd(arg: string | undefined): string | undefined {
  const m = arg ? /<(.*)>$/.exec(arg) : null;
  return m ? cstring(m[1]) : undefined; // -y escapes non-ASCII bytes like strings
}

function join(dir: string | undefined, p: string): string {
  if (p.startsWith('/')) return normalize(p);
  return normalize(`${dir ?? '.'}/${p}`);
}

/** Drops empty and `.` segments only: `..` stays, because the kernel resolves it after following links (verify does it) */
function normalize(p: string): string {
  const parts = p.split('/').filter((seg) => seg !== '' && seg !== '.');
  return '/' + parts.join('/');
}

function sockaddr(arg: string | undefined): string | undefined {
  if (!arg) return undefined;
  let m = /sa_family=AF_UNIX, sun_path=@?"((?:[^"\\]|\\.)*)"/.exec(arg);
  if (m) return `unix:${cstring(m[1])}`;
  m = /sa_family=AF_INET, sin_port=htons\((\d+)\), sin_addr=inet_addr\("([^"]+)"\)/.exec(arg);
  if (m) return `${m[2]}:${m[1]}`;
  m = /sa_family=AF_INET6, sin6_port=htons\((\d+)\).*inet_pton\(AF_INET6, "([^"]+)"/.exec(arg);
  if (m) return `[${m[2]}]:${m[1]}`;
  return undefined;
}

const WRITE_OPEN = /O_WRONLY|O_RDWR|O_CREAT|O_TRUNC|O_APPEND/;

export function parseStrace(text: string, initialCwd: string): StraceResult {
  const events: SysEvent[] = [];
  const procs = new Map<number, Proc>();
  const tgid = new Map<number, number>();
  const pending = new Map<number, string>();
  let root: number | undefined;

  const pidOf = (tid: number) => tgid.get(tid) ?? tid;
  const proc = (pid: number): Proc => {
    let p = procs.get(pid);
    if (!p) {
      p = { pid, cwd: initialCwd };
      procs.set(pid, p);
    }
    return p;
  };

  const lines = text.split('\n');
  for (let ln = 0; ln < lines.length; ln++) {
    const m = /^(\d+)\s+(.*)$/.exec(lines[ln]);
    if (!m) continue;
    const tid = Number(m[1]);
    let rest = m[2];
    if (root === undefined) {
      root = tid;
      proc(tid);
    }
    if (rest.startsWith('<... ')) {
      const r = /^<\.\.\. \w+ resumed>\s?(.*)$/.exec(rest);
      const head = pending.get(tid);
      pending.delete(tid);
      if (!r || head === undefined) continue;
      rest = head + r[1];
    } else if (rest.endsWith('<unfinished ...>')) {
      pending.set(tid, rest.slice(0, -'<unfinished ...>'.length).trimEnd());
      continue;
    }
    const call = /^(\w+)\((.*)\)\s+=\s+(-?\d+|\?)(.*)$/s.exec(rest);
    if (!call) continue;
    const [, name, argText, retText, after] = call;
    const ret = retText === '?' ? 0 : Number(retText);
    const err = ret >= 0 ? undefined : /^\s*(\w+)/.exec(after)?.[1];
    // A non-blocking connect returns EINPROGRESS: the connection is being made
    const ok = ret >= 0 || err === 'EINPROGRESS';
    const errno = ok ? undefined : err;
    const args = splitArgs(argText);
    const pid = pidOf(tid);
    const p = proc(pid);
    const add = (kind: SysEvent['kind'], target: string, other?: string) =>
      events.push({ tid, pid, kind, syscall: name, target, other, ok, errno, line: ln + 1 });

    switch (name) {
      case 'clone':
      case 'clone3':
      case 'fork':
      case 'vfork': {
        if (!ok || ret === 0) break;
        if (/CLONE_THREAD/.test(argText)) tgid.set(ret, pid);
        else {
          const c = proc(ret);
          c.parent = pid;
          c.cwd = p.cwd;
          c.exe = p.exe;
          c.argv = p.argv;
        }
        break;
      }
      case 'execve':
      case 'execveat': {
        const file = str(args[name === 'execve' ? 0 : 1]);
        if (!file) break;
        const target = join(name === 'execveat' ? dirfd(args[0]) : p.cwd, file);
        if (ok) {
          p.exe = target;
          const av = /^\[(.*)\]$/s.exec(args[name === 'execve' ? 1 : 2] ?? '');
          p.argv = av ? splitArgs(av[1]).map((a) => str(a) ?? a) : undefined;
        }
        // The audited command itself is not an operation of the tool
        if (pid !== root || p.parent !== undefined) add('exec', target);
        break;
      }
      case 'chdir': {
        const d = str(args[0]);
        if (ok && d) p.cwd = join(p.cwd, d);
        break;
      }
      case 'fchdir': {
        const d = dirfd(args[0]);
        if (ok && d) p.cwd = d;
        break;
      }
      case 'open':
      case 'creat':
      case 'openat':
      case 'openat2': {
        const at = name.startsWith('openat');
        const file = str(args[at ? 1 : 0]);
        if (!file) break;
        if (name !== 'creat' && !WRITE_OPEN.test(args[at ? 2 : 1] ?? '')) break;
        const fdPath = ok ? /^<(.*)>/.exec(after.trim())?.[1] : undefined;
        const decoded = fdPath === undefined ? undefined : cstring(fdPath);
        add('fs.write', decoded ?? join(at ? dirfd(args[0]) : p.cwd, file));
        break;
      }
      case 'mkdir':
      case 'unlink':
      case 'rmdir':
      case 'truncate':
      case 'chmod': {
        const file = str(args[0]);
        if (file) add('fs.write', join(p.cwd, file));
        break;
      }
      case 'mkdirat':
      case 'unlinkat':
      case 'fchmodat': {
        const file = str(args[1]);
        if (file) add('fs.write', join(dirfd(args[0]), file));
        break;
      }
      case 'rename':
      case 'link':
      case 'symlink': {
        const a = str(args[0]);
        const b = str(args[1]);
        if (b) add('fs.write', join(p.cwd, b), a && (name === 'symlink' ? a : join(p.cwd, a)));
        break;
      }
      case 'renameat':
      case 'renameat2':
      case 'linkat': {
        const a = str(args[1]);
        const b = str(args[3]);
        if (b) add('fs.write', join(dirfd(args[2]), b), a && join(dirfd(args[0]), a));
        break;
      }
      case 'symlinkat': {
        const a = str(args[0]);
        const b = str(args[2]);
        if (b) add('fs.write', join(dirfd(args[1]), b), a);
        break;
      }
      case 'connect': {
        const t = sockaddr(args[1]);
        if (t) add('net', t);
        break;
      }
      case 'sendto': {
        const t = sockaddr(args[4]);
        if (t) add('net', t);
        break;
      }
    }
  }
  return { events, procs, root };
}
