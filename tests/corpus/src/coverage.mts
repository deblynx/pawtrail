// Line coverage from V8's coverage output (NODE_V8_COVERAGE): every process of the run writes its own file; a line counts
// as covered when any process executed code on it.
//
// V8 reports byte ranges of the source with execution counts; inner ranges (blocks, functions) override outer ones. TypeScript
// run with type stripping keeps the positions of the original source, so the ranges apply to the file as written.
//
// Lines that tests cannot reach can be excluded, with a reason (all exclusions are listed in the report):
//   // coverage: ignore next [N] -- reason      the next N lines (default 1)
//   // coverage: ignore start -- reason  ...  // coverage: ignore stop
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';

export interface FileCoverage {
  file: string;
  /** Executable lines (not blank, comment or bracket-only) */
  lines: number;
  covered: number;
  /** Uncovered executable lines (1-based) */
  uncovered: number[];
  /** All executable lines (not excluded), for the HTML report's source view */
  executable: number[];
  /** The file was not loaded by any process */
  notLoaded: boolean;
  /** Excluded lines, by exclusion comment (risk: set by classify) */
  ignored: { line: number; lines: number[]; reason: string; risk?: Risk }[];
  /** Malformed exclusion comments (no reason, stop without start, start without stop) */
  problems: { line: number; message: string }[];
  /** Functions and branches (blocks: if/else, ?:, &&/||/??, catch, loop bodies, ...) that some process compiled */
  functions: { total: number; covered: number };
  branches: { total: number; covered: number };
  /** Functions never called and branches never taken, in any process */
  missed: Missed[];
}

export interface Missed {
  line: number;
  col: number;
  kind: 'function' | 'branch';
  /** The function's name, if any */
  name?: string;
  /** The first line of its code */
  code: string;
  /** Offsets of the block in the file (for classify) */
  start: number;
  end: number;
  /** Set by classify: how risky the code that never ran looks */
  risk?: Risk;
}

export interface Risk {
  level: 'high' | 'review' | 'low';
  /** The rule that decided it */
  rule: string;
}

interface Block {
  start: number;
  end: number;
  kind: 'function' | 'branch';
  name?: string;
}

/** The offset of the first code in [start, end): past whitespace, braces, semicolons and comments; -1 if none */
function firstCode(text: string, start: number, end: number): number {
  let i = start;
  while (i < end) {
    const c = text[i];
    if (/[\s{}();,]/.test(c)) i++;
    else if (c === '/' && text[i + 1] === '/') {
      const nl = text.indexOf('\n', i);
      i = nl < 0 ? end : nl + 1;
    } else if (c === '/' && text[i + 1] === '*') {
      const e = text.indexOf('*/', i + 2);
      i = e < 0 ? end : e + 2;
    } else return i;
  }
  return -1;
}

/** A range with nothing to run: V8 adds them after return/throw/break (only braces, semicolons and comments) */
function trivial(code: string): boolean {
  return code.replace(/\/\/[^\n]*|\/\*[\s\S]*?\*\//g, '').replace(/[\s{}();,]/g, '') === '';
}

const IGNORE = /\/\/\s*coverage:\s*ignore\s+(next(?:\s+(\d+))?|start|stop)\b\s*(?:--\s*(.*))?$/;

function exclusions(text: string): Pick<FileCoverage, 'ignored' | 'problems'> {
  const ignored: FileCoverage['ignored'] = [];
  const problems: FileCoverage['problems'] = [];
  const lines = text.split('\n');
  let open: { line: number; reason: string } | undefined;
  for (let i = 0; i < lines.length; i++) {
    const m = IGNORE.exec(lines[i]);
    if (!m) continue;
    const [, what, n, reason] = m;
    if (what !== 'stop' && !reason?.trim()) {
      problems.push({ line: i + 1, message: 'coverage: ignore needs a reason (after " -- ")' });
      continue;
    }
    if (what.startsWith('next')) {
      const count = n ? Number(n) : 1;
      ignored.push({ line: i + 1, lines: Array.from({ length: count }, (_, k) => i + 2 + k), reason: reason.trim() });
    } else if (what === 'start') {
      if (open) problems.push({ line: open.line, message: 'coverage: ignore start without stop' });
      open = { line: i + 1, reason: reason.trim() };
    } else if (!open) problems.push({ line: i + 1, message: 'coverage: ignore stop without start' });
    else {
      ignored.push({ line: open.line, lines: Array.from({ length: i - open.line }, (_, k) => open!.line + 1 + k), reason: open.reason });
      open = undefined;
    }
  }
  if (open) problems.push({ line: open.line, message: 'coverage: ignore start without stop' });
  return { ignored, problems };
}

interface Range {
  startOffset: number;
  endOffset: number;
  count: number;
}
interface ScriptCoverage {
  url: string;
  functions: { functionName?: string; ranges: Range[] }[];
}

function pathOf(url: string): string | undefined {
  if (url.startsWith('file://')) {
    try {
      return fileURLToPath(url);
    } catch {
      return undefined;
    }
  }
  return url.startsWith('/') ? url : undefined;
}

/** Lines that hold code: not blank, not a comment, not only brackets and punctuation */
function executableLines(text: string): { start: number; end: number; line: number }[] {
  const out: { start: number; end: number; line: number }[] = [];
  let pos = 0;
  let inBlockComment = false;
  const lines = text.split('\n');
  for (let i = 0; i < lines.length; i++) {
    const l = lines[i];
    const start = pos;
    pos += l.length + 1;
    let t = l.trim();
    if (inBlockComment) {
      const e = t.indexOf('*/');
      if (e < 0) continue;
      inBlockComment = false;
      t = t.slice(e + 2).trim();
    }
    if (t.startsWith('/*') && !t.includes('*/')) {
      inBlockComment = true;
      continue;
    }
    if (t === '' || t.startsWith('//') || (t.startsWith('/*') && t.endsWith('*/')) || /^[\s{}()[\];,]*$/.test(t)) continue;
    out.push({ start, end: start + l.length, line: i + 1 });
  }
  return out;
}

export function collectCoverage(dir: string, files: string[]): FileCoverage[] {
  const wanted = new Map(
    files.map((f) => [f, { text: fs.readFileSync(f, 'utf8'), covered: undefined as Uint8Array | undefined, blocks: new Map<string, Block>() }]),
  );
  if (fs.existsSync(dir)) {
    for (const name of fs.readdirSync(dir)) {
      if (!name.endsWith('.json')) continue;
      let data: { result?: ScriptCoverage[] };
      try {
        data = JSON.parse(fs.readFileSync(`${dir}/${name}`, 'utf8'));
      } catch {
        continue; // a process killed while writing
      }
      for (const script of data.result ?? []) {
        const p = pathOf(script.url);
        const w = p ? wanted.get(p) : undefined;
        if (!w) continue;
        // Per process: apply the ranges from the outermost to the innermost, then add what ran to the file's union
        const counts = new Int32Array(w.text.length).fill(-1);
        const ranges = script.functions.flatMap((f) => f.ranges).sort((a, b) => b.endOffset - b.startOffset - (a.endOffset - a.startOffset));
        for (const r of ranges) counts.fill(r.count, Math.max(0, r.startOffset), Math.min(w.text.length, r.endOffset));
        w.covered ??= new Uint8Array(w.text.length);
        for (let i = 0; i < counts.length; i++) if (counts[i] > 0) w.covered[i] = 1;
        // Every function and block V8 knows of (whether it ran is decided on the union below)
        for (const f of script.functions) {
          f.ranges.forEach((r, i) => {
            if (i === 0 && r.startOffset === 0 && !f.functionName) return; // the module itself
            const key = `${r.startOffset}:${r.endOffset}`;
            if (!w.blocks.has(key))
              w.blocks.set(key, { start: r.startOffset, end: r.endOffset, kind: i === 0 ? 'function' : 'branch', name: i === 0 ? f.functionName || undefined : undefined });
          });
        }
      }
    }
  }
  const out: FileCoverage[] = [];
  for (const [file, w] of wanted) {
    const ex = exclusions(w.text);
    const skip = new Set(ex.ignored.flatMap((g) => g.lines));
    const lines = executableLines(w.text).filter((l) => !skip.has(l.line));
    const uncovered: number[] = [];
    for (const l of lines) {
      let hit = false;
      if (w.covered) for (let i = l.start; i < l.end && !hit; i++) hit = w.covered[i] === 1 && w.text[i] !== ' ';
      if (!hit) uncovered.push(l.line);
    }
    // Functions and branches: one that ran anywhere has a covered character; ranges with nothing to run, and ranges in
    // excluded lines, are not counted
    const lineStarts = [0];
    for (let i = 0; i < w.text.length; i++) if (w.text[i] === '\n') lineStarts.push(i + 1);
    const lineOf = (off: number) => {
      let lo = 0;
      let hi = lineStarts.length - 1;
      while (lo < hi) {
        const mid = (lo + hi + 1) >> 1;
        if (lineStarts[mid] <= off) lo = mid;
        else hi = mid - 1;
      }
      return lo + 1;
    };
    const fns = { total: 0, covered: 0 };
    const brs = { total: 0, covered: 0 };
    const missedBlocks: Block[] = [];
    for (const b of w.blocks.values()) {
      const code = w.text.slice(b.start, b.end);
      if (trivial(code)) continue;
      // The first code (a range often starts at whitespace, a brace or a comment)
      const first = firstCode(w.text, b.start, b.end);
      if (first < 0 || skip.has(lineOf(first))) continue;
      let ran = false;
      if (w.covered) for (let i = b.start; i < b.end && !ran; i++) ran = w.covered[i] === 1 && !/\s/.test(w.text[i]);
      const n = b.kind === 'function' ? fns : brs;
      n.total++;
      if (ran) n.covered++;
      else missedBlocks.push(b);
    }
    // Report the outermost: a branch inside a function (or branch) that never ran says nothing more
    missedBlocks.sort((a, b) => a.start - b.start || b.end - a.end);
    const missed: Missed[] = [];
    let until = -1;
    for (const b of missedBlocks) {
      if (b.end <= until) continue;
      until = b.end;
      let first = Math.max(b.start, firstCode(w.text, b.start, b.end));
      if (b.kind === 'function' && w.text[first - 1] === '(') first--; // keep the parameter list's parenthesis
      const line = lineOf(first);
      const text = w.text.slice(first, w.text.indexOf('\n', first) < 0 ? undefined : w.text.indexOf('\n', first)).trim();
      missed.push({
        line,
        col: first - lineStarts[line - 1] + 1,
        kind: b.kind,
        name: b.name,
        code: text.length > 100 ? text.slice(0, 99) + '…' : text,
        start: b.start,
        end: b.end,
      });
    }
    out.push({
      file,
      lines: lines.length,
      covered: lines.length - uncovered.length,
      uncovered,
      executable: lines.map((l) => l.line),
      notLoaded: !w.covered,
      ...ex,
      functions: fns,
      branches: brs,
      missed,
    });
  }
  return out;
}

/** "3-5, 9, 12-20" */
export function lineRanges(lines: number[], max = 12): string {
  const parts: string[] = [];
  for (let i = 0; i < lines.length; i++) {
    let j = i;
    while (j + 1 < lines.length && lines[j + 1] === lines[j] + 1) j++;
    parts.push(i === j ? `${lines[i]}` : `${lines[i]}-${lines[j]}`);
    i = j;
  }
  return parts.length > max ? `${parts.slice(0, max).join(', ')}, …(ほか ${parts.length - max} 箇所)` : parts.join(', ');
}
