// Static part: finds the external-operation sinks in the source and the pawtrail annotations, and reports sinks without an
// annotation, annotations without a sink, and malformed annotations.
//
// It reads each file on its own (no type checker): sinks are references to the operations of node:fs, node:child_process,
// node:net, ... and undici through their imports (`import fs from 'node:fs'`, `import { spawn } ...`, `require('fs')`),
// the global fetch, and the escape hatches (eval, new Function, require/import of a computed name, vm, process.binding).
// Passing a module object around (`f(fs)`) hides its uses; that is a limit of the lint, and why the runtime check exists.
import fs from 'node:fs';
import path from 'node:path';
import ts from 'typescript';
import { type Kind, KINDS } from './patterns.mts';

export interface Annotation {
  file: string;
  /** Line of the comment (1-based) */
  line: number;
  kind: Kind;
  patterns: string[];
  reason: string;
  /** Lines of the statement the annotation covers */
  start: number;
  end: number;
}

export interface Sink {
  file: string;
  line: number;
  kind: Kind;
  api: string;
}

export interface Issue {
  file: string;
  line: number;
  message: string;
}

export interface LintResult {
  files: string[];
  sinks: Sink[];
  annotations: Annotation[];
  issues: Issue[];
}

const FS_WRITE = [
  'writeFile', 'appendFile', 'mkdir', 'mkdtemp', 'rm', 'rmdir', 'unlink', 'truncate', 'chmod', 'chown', 'utimes', 'lchown',
  'lutimes', 'rename', 'copyFile', 'cp', 'link', 'symlink', 'createWriteStream', 'ftruncate', 'fchmod', 'fchown',
];
function fsTable(): Record<string, Kind> {
  const t: Record<string, Kind> = {};
  for (const n of FS_WRITE) {
    t[n] = 'fs.write';
    t[n + 'Sync'] = 'fs.write';
  }
  t.open = t.openSync = 'fs.write'; // only with write flags (see isReadOnlyOpen)
  return t;
}
const all = (kind: Kind, names: string[]) => Object.fromEntries(names.map((n) => [n, kind])) as Record<string, Kind>;

const SINKS: Record<string, Record<string, Kind>> = {
  fs: fsTable(),
  'fs/promises': fsTable(),
  child_process: all('exec', ['spawn', 'spawnSync', 'exec', 'execSync', 'execFile', 'execFileSync', 'fork']),
  net: all('net', ['connect', 'createConnection', 'Socket']),
  tls: all('net', ['connect', 'TLSSocket']),
  http: all('net', ['request', 'get', 'Agent']),
  https: all('net', ['request', 'get', 'Agent']),
  http2: all('net', ['connect']),
  dgram: all('net', ['createSocket']),
  undici: all('net', ['fetch', 'request', 'stream', 'pipeline', 'connect', 'upgrade']),
  worker_threads: all('worker', ['Worker']),
  vm: all('dynamic', ['Script', 'runInContext', 'runInNewContext', 'runInThisContext', 'compileFunction', 'SourceTextModule']),
  module: all('dynamic', ['createRequire']),
};

function moduleName(spec: string): string | undefined {
  const m = spec.startsWith('node:') ? spec.slice(5) : spec;
  return m in SINKS ? m : undefined;
}

const ANNOTATION = /pawtrail:(.*)$/;

export function parseAnnotationText(text: string): { kind: Kind; patterns: string[]; reason: string } | string {
  const [spec, ...reasonParts] = text.split(' -- ');
  const reason = reasonParts.join(' -- ').trim();
  const m = /^\s*(\S+)\s*(.*)$/.exec(spec);
  if (!m) return 'pawtrail: the kind is missing';
  const kind = m[1] as Kind;
  if (!KINDS.includes(kind)) return `pawtrail: unknown kind "${m[1]}" (one of ${KINDS.join(', ')})`;
  const patterns = m[2].split(',').map((p) => p.trim()).filter(Boolean);
  if (!reason) return 'pawtrail: the reason is missing (write it after " -- ")';
  if (kind !== 'dynamic' && patterns.length === 0) return `pawtrail: ${kind} needs target patterns`;
  return { kind, patterns, reason };
}

function lineOf(sf: ts.SourceFile, pos: number): number {
  return sf.getLineAndCharacterOfPosition(pos).line + 1;
}

export function lintFile(file: string, text: string): { sinks: Sink[]; annotations: Annotation[]; issues: Issue[] } {
  const sf = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true, file.endsWith('x') ? ts.ScriptKind.TSX : undefined);
  const sinks: Sink[] = [];
  const annotations: Annotation[] = [];
  const issues: Issue[] = [];
  const lines = text.split('\n');

  // --- annotations ---
  // The largest node starting on each line: an annotation on its own line covers the statement that starts on the next code line
  const startNode = new Map<number, ts.Node>();
  const visitStart = (n: ts.Node) => {
    const l = lineOf(sf, n.getStart(sf));
    const cur = startNode.get(l);
    if (!cur || n.getEnd() - n.getStart(sf) > cur.getEnd() - cur.getStart(sf)) startNode.set(l, n);
    n.forEachChild(visitStart);
  };
  sf.forEachChild(visitStart);

  const isCommentOnly = (l: string) => /^\s*(\/\/|\/\*|\*)/.test(l) || /^\s*$/.test(l);
  for (let i = 0; i < lines.length; i++) {
    const m = ANNOTATION.exec(lines[i]);
    if (!m) continue;
    const before = lines[i].slice(0, m.index);
    if (!/(\/\/|\/\*|^\s*\*)\s*$/.test(before)) continue; // "pawtrail:" inside a string or in prose
    const parsed = parseAnnotationText(m[1].replace(/\*\/\s*$/, ''));
    if (typeof parsed === 'string') {
      issues.push({ file, line: i + 1, message: parsed });
      continue;
    }
    let start: number;
    let end: number;
    const code = before.replace(/(\/\/|\/\*)\s*$/, '');
    if (!isCommentOnly(code)) {
      start = end = i + 1; // trailing comment: covers its own line
    } else {
      let j = i + 1;
      while (j < lines.length && isCommentOnly(lines[j])) j++;
      const node = startNode.get(j + 1);
      start = j + 1;
      end = node ? lineOf(sf, node.getEnd()) : j + 1;
    }
    annotations.push({ file, line: i + 1, ...parsed, start, end });
  }

  // --- sinks ---
  const ns = new Map<string, string>(); // local name -> module
  const named = new Map<string, { module: string; name: string }>();
  const declared = new Set<string>();

  const bindRequire = (name: ts.BindingName, mod: string) => {
    if (ts.isIdentifier(name)) ns.set(name.text, mod);
    else if (ts.isObjectBindingPattern(name))
      for (const e of name.elements) {
        const prop = e.propertyName && ts.isIdentifier(e.propertyName) ? e.propertyName.text : ts.isIdentifier(e.name) ? e.name.text : undefined;
        if (prop && ts.isIdentifier(e.name)) {
          if (mod === 'fs' && prop === 'promises') ns.set(e.name.text, 'fs/promises');
          else named.set(e.name.text, { module: mod, name: prop });
        }
      }
  };
  const requireOf = (e: ts.Expression | undefined): string | undefined => {
    if (e && ts.isCallExpression(e) && ts.isIdentifier(e.expression) && e.expression.text === 'require' && e.arguments.length === 1) {
      const a = e.arguments[0];
      if (ts.isStringLiteralLike(a)) return moduleName(a.text);
    }
    return undefined;
  };

  // Pass 1: bindings
  const collect = (n: ts.Node) => {
    if (ts.isImportDeclaration(n) && ts.isStringLiteral(n.moduleSpecifier) && n.importClause && !n.importClause.isTypeOnly) {
      const mod = moduleName(n.moduleSpecifier.text);
      const c = n.importClause;
      if (mod) {
        if (c.name) ns.set(c.name.text, mod);
        if (c.namedBindings && ts.isNamespaceImport(c.namedBindings)) ns.set(c.namedBindings.name.text, mod);
        if (c.namedBindings && ts.isNamedImports(c.namedBindings))
          for (const e of c.namedBindings.elements) {
            if (e.isTypeOnly) continue;
            const name = (e.propertyName ?? e.name).text;
            if (mod === 'fs' && name === 'promises') ns.set(e.name.text, 'fs/promises');
            else named.set(e.name.text, { module: mod, name });
          }
      } else {
        // Imported from elsewhere: not a global (an imported `fetch` is not the global fetch)
        if (c.name) declared.add(c.name.text);
        if (c.namedBindings && ts.isNamespaceImport(c.namedBindings)) declared.add(c.namedBindings.name.text);
        if (c.namedBindings && ts.isNamedImports(c.namedBindings)) for (const e of c.namedBindings.elements) declared.add(e.name.text);
      }
    } else if (ts.isVariableDeclaration(n)) {
      const mod = requireOf(n.initializer);
      if (mod) bindRequire(n.name, mod);
      else if (n.initializer && ts.isIdentifier(n.initializer) && ns.has(n.initializer.text) && ts.isObjectBindingPattern(n.name))
        bindRequire(n.name, ns.get(n.initializer.text)!);
      else if (ts.isIdentifier(n.name)) declared.add(n.name.text);
    } else if ((ts.isFunctionDeclaration(n) || ts.isParameter(n)) && n.name && ts.isIdentifier(n.name)) declared.add(n.name.text);
    n.forEachChild(collect);
  };
  sf.forEachChild(collect);

  const add = (node: ts.Node, kind: Kind, api: string) => sinks.push({ file, line: lineOf(sf, node.getStart(sf)), kind, api });

  const callArgs = (ref: ts.Node): readonly ts.Expression[] | undefined => {
    const p = ref.parent;
    return p && (ts.isCallExpression(p) || ts.isNewExpression(p)) && p.expression === ref ? (p.arguments ?? []) : undefined;
  };
  const isReadOnlyOpen = (name: string, ref: ts.Node) => {
    if (name !== 'open' && name !== 'openSync') return false;
    const args = callArgs(ref);
    if (!args) return false;
    const flags = args[1];
    return flags === undefined || (ts.isStringLiteralLike(flags) && !/[wa+]/.test(flags.text));
  };
  const check = (ref: ts.Node, mod: string, name: string) => {
    const kind = SINKS[mod]?.[name];
    if (!kind || isReadOnlyOpen(name, ref)) return;
    add(ref, kind, `${mod}.${name}`);
  };
  const isDeclarationName = (id: ts.Identifier) => {
    const p = id.parent;
    return (
      (ts.isImportSpecifier(p) || ts.isImportClause(p) || ts.isNamespaceImport(p) || ts.isBindingElement(p) || ts.isVariableDeclaration(p) ||
        ts.isParameter(p) || ts.isFunctionDeclaration(p) || ts.isPropertyAssignment(p) || ts.isPropertyDeclaration(p) ||
        ts.isMethodDeclaration(p) || ts.isShorthandPropertyAssignment(p)) &&
      (p as { name?: ts.Node }).name === id
    );
  };

  // Pass 2: references
  const visit = (n: ts.Node) => {
    if (ts.isImportDeclaration(n)) return;
    // Types (`let w: Worker`, `typeof fetch`) are not operations
    if (ts.isTypeNode(n) && !ts.isExpressionWithTypeArguments(n)) return;
    if (ts.isPropertyAccessExpression(n)) {
      const obj = n.expression;
      const name = n.name.text;
      if (ts.isIdentifier(obj) && ns.has(obj.text)) {
        if (!(ns.get(obj.text) === 'fs' && name === 'promises')) check(n, ns.get(obj.text)!, name);
      } else if (ts.isPropertyAccessExpression(obj) && obj.name.text === 'promises' && ts.isIdentifier(obj.expression) && ns.get(obj.expression.text) === 'fs') {
        check(n, 'fs/promises', name);
      } else if (ts.isIdentifier(obj) && obj.text === 'process' && ['binding', '_linkedBinding', 'dlopen'].includes(name)) {
        add(n, name === 'dlopen' ? 'addon' : 'dynamic', `process.${name}`);
      } else if (ts.isIdentifier(obj) && obj.text === 'globalThis' && name === 'fetch') {
        add(n, 'net', 'fetch');
      }
    } else if (ts.isIdentifier(n) && !isDeclarationName(n) && !(ts.isPropertyAccessExpression(n.parent) && n.parent.name === n)) {
      const b = named.get(n.text);
      if (b) check(n, b.module, b.name);
      else if (!declared.has(n.text) && !ns.has(n.text)) {
        const args = callArgs(n);
        if (n.text === 'fetch' && args) add(n, 'net', 'fetch');
        else if (n.text === 'WebSocket' && args) add(n, 'net', 'WebSocket');
        else if ((n.text === 'eval' || n.text === 'Function') && args) add(n, 'dynamic', n.text);
        else if (n.text === 'require' && args && !(args.length === 1 && ts.isStringLiteralLike(args[0]))) add(n, 'dynamic', 'require(computed)');
      }
    } else if (ts.isCallExpression(n) && n.expression.kind === ts.SyntaxKind.ImportKeyword) {
      const a = n.arguments[0];
      if (!a || !ts.isStringLiteralLike(a)) add(n, 'dynamic', 'import(computed)');
    }
    n.forEachChild(visit);
  };
  sf.forEachChild(visit);

  // --- cross-check ---
  const covers = (a: Annotation, s: Sink) => a.kind === s.kind && s.line >= a.start && s.line <= a.end;
  for (const s of sinks)
    if (!annotations.some((a) => covers(a, s)))
      issues.push({ file, line: s.line, message: `${s.api} (${s.kind}) has no pawtrail annotation` });
  for (const a of annotations)
    if (!sinks.some((s) => covers(a, s)))
      issues.push({ file, line: a.line, message: `pawtrail: ${a.kind} annotation does not cover any ${a.kind} operation (lines ${a.start}-${a.end})` });
  return { sinks, annotations, issues };
}

const SOURCE = /\.(m|c)?[jt]sx?$/;

function walk(dir: string, out: string[]): void {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    if (e.name === 'node_modules' || e.name.startsWith('.')) continue;
    const p = path.join(dir, e.name);
    if (e.isDirectory()) walk(p, out);
    else if (SOURCE.test(e.name) && !e.name.endsWith('.d.ts') && !e.name.endsWith('.d.mts')) out.push(p);
  }
}

export function lint(root: string, sources: string[]): LintResult {
  const files: string[] = [];
  for (const s of sources) {
    const p = path.resolve(root, s);
    if (fs.statSync(p).isDirectory()) walk(p, files);
    else files.push(p);
  }
  files.sort();
  const result: LintResult = { files, sinks: [], annotations: [], issues: [] };
  for (const f of files) {
    const r = lintFile(f, fs.readFileSync(f, 'utf8'));
    result.sinks.push(...r.sinks);
    result.annotations.push(...r.annotations);
    result.issues.push(...r.issues);
  }
  return result;
}
