// Target patterns of pawtrail annotations and of the policy in pawtrail.json.
//
// fs.write: paths. `*` matches within one path segment, `**` any number of segments; `dir/**` also matches `dir` itself.
// net:      `host:port` or `unix:/path`. `*` matches anything.
// exec:     a path pattern as for fs.write, or a bare name (no `/`) matched against the basename.
// worker, addon: path patterns as for fs.write.
// Variables: {tmp} {cwd} {home} {node} {root} {hosttmp} (see Vars).
export type Kind = 'fs.write' | 'net' | 'exec' | 'worker' | 'addon' | 'dynamic';
export const KINDS: readonly Kind[] = ['fs.write', 'net', 'exec', 'worker', 'addon', 'dynamic'];

export type Vars = Record<string, string>;

export function expand(pattern: string, vars: Vars): string {
  return pattern.replace(/\{(\w+)\}/g, (m, name: string) => {
    const v = vars[name];
    if (v === undefined) throw new Error(`unknown variable ${m} in pattern "${pattern}"`);
    return v;
  });
}

function escape(s: string): string {
  return s.replace(/[.+^${}()|[\]\\]/g, '\\$&');
}

function pathRegex(p: string): RegExp {
  let re = '';
  for (let i = 0; i < p.length; i++) {
    const c = p[i];
    if (c === '*' && p[i + 1] === '*') {
      // "/**" at the end also matches the directory itself
      if (re.endsWith('/') && i + 2 === p.length) re = re.slice(0, -1) + '(?:/.*)?';
      else re += '.*';
      i++;
    } else if (c === '*') re += '[^/]*';
    else if (c === '?') re += '[^/]';
    else re += escape(c);
  }
  return new RegExp(`^${re}$`);
}

function looseRegex(p: string): RegExp {
  return new RegExp(`^${p.split('*').map(escape).join('.*')}$`);
}

export function matches(kind: Kind, pattern: string, target: string, vars: Vars): boolean {
  const p = expand(pattern.trim(), vars);
  if (kind === 'net') return p.startsWith('unix:') ? target.startsWith('unix:') && pathRegex(p.slice(5)).test(target.slice(5)) : looseRegex(p).test(target);
  if (kind === 'exec' && !p.includes('/')) return looseRegex(p).test(target.slice(target.lastIndexOf('/') + 1));
  return pathRegex(p).test(target);
}

export function matchesAny(kind: Kind, patterns: readonly string[] | undefined, target: string, vars: Vars): boolean {
  return (patterns ?? []).some((p) => matches(kind, p, target, vars));
}
