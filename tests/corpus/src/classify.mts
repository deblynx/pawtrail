// A static, general classification of code that the tests never ran (functions never called, branches never taken) and of
// code excluded from coverage: how much risk it carries, by its shape only. The rules are applied in order:
//
//   high    contains an external operation (an pawtrail sink: fs writes, network, processes, workers, addons) or an escape
//           hatch (eval, vm, computed require/import, ...)                                           rule: external-op
//   review  contains a function call (other than inside a throw), a write to state outside the block (this.x =, obj.k =,
//           obj[k] =, delete), a loop, await/yield, or a `new` (other than of an Error)              rule: call / state / loop / await / new
//   low     anything else: returns or yields a value (`return undefined`, `? 'a' : 'b'`, `?? 0`), control only (break,
//           continue, return), throws an error, assigns plain values to local variables, or is empty rule: value / control / throw / local / empty
//
// It reads the AST of the whole file and looks at the nodes inside the block's range.
import ts from 'typescript';
import type { FileCoverage, Risk } from './coverage.mts';
import type { LintResult } from './lint.mts';

const LEVEL: Record<Risk['level'], number> = { low: 0, review: 1, high: 2 };

function worst(a: Risk, b: Risk): Risk {
  return LEVEL[b.level] > LEVEL[a.level] ? b : a;
}

/** The outermost nodes that lie inside [start, end) */
function nodesIn(sf: ts.SourceFile, start: number, end: number): ts.Node[] {
  const out: ts.Node[] = [];
  const visit = (n: ts.Node) => {
    const s = n.getStart(sf);
    if (s >= start && n.getEnd() <= end) {
      out.push(n);
      return;
    }
    if (n.getEnd() <= start || s >= end) return;
    n.forEachChild(visit);
  };
  sf.forEachChild(visit);
  return out;
}

function isErrorNew(n: ts.NewExpression): boolean {
  return ts.isIdentifier(n.expression) && /Error$/.test(n.expression.text);
}

/** The risk of the code in the nodes */
export function classifyNodes(nodes: ts.Node[], sinkLines: Set<number>, lineOf: (pos: number) => number, sf: ts.SourceFile): Risk {
  let risk: Risk | undefined;
  const raise = (r: Risk) => (risk = risk ? worst(risk, r) : r);
  let inThrow = 0;
  const visit = (n: ts.Node) => {
    // Sinks are known from the lint by line; the escape hatches are sinks too (kind dynamic)
    if (sinkLines.has(lineOf(n.getStart(sf))) && (ts.isCallExpression(n) || ts.isNewExpression(n) || ts.isPropertyAccessExpression(n) || ts.isIdentifier(n)))
      raise({ level: 'high', rule: 'external-op' });
    if (ts.isThrowStatement(n)) {
      inThrow++;
      n.forEachChild(visit);
      inThrow--;
      raise({ level: 'low', rule: 'throw' });
      return;
    }
    if (ts.isCallExpression(n) && !inThrow) raise({ level: 'review', rule: 'call' });
    else if (ts.isNewExpression(n) && !inThrow && !isErrorNew(n)) raise({ level: 'review', rule: 'new' });
    else if (ts.isAwaitExpression(n) || ts.isYieldExpression(n)) raise({ level: 'review', rule: 'await' });
    else if (ts.isIterationStatement(n, false)) raise({ level: 'review', rule: 'loop' });
    else if (ts.isDeleteExpression(n)) raise({ level: 'review', rule: 'state' });
    else if (ts.isBinaryExpression(n) && n.operatorToken.kind >= ts.SyntaxKind.FirstAssignment && n.operatorToken.kind <= ts.SyntaxKind.LastAssignment) {
      const left = n.left;
      raise(ts.isIdentifier(left) ? { level: 'low', rule: 'local' } : { level: 'review', rule: 'state' });
    } else if ((ts.isPrefixUnaryExpression(n) || ts.isPostfixUnaryExpression(n)) && (n.operator === ts.SyntaxKind.PlusPlusToken || n.operator === ts.SyntaxKind.MinusMinusToken))
      raise(ts.isIdentifier(n.operand) ? { level: 'low', rule: 'local' } : { level: 'review', rule: 'state' });
    else if (ts.isBreakOrContinueStatement(n) || (ts.isReturnStatement(n) && !n.expression)) raise({ level: 'low', rule: 'control' });
    else if (ts.isVariableDeclaration(n)) raise({ level: 'low', rule: 'local' });
    n.forEachChild(visit);
  };
  for (const n of nodes) visit(n);
  if (risk) return risk;
  const empty = nodes.every((n) => ts.isBlock(n) && n.statements.length === 0);
  return empty ? { level: 'low', rule: 'empty' } : { level: 'low', rule: 'value' };
}

/** Sets `risk` on the missed functions and branches and on the exclusions of each file */
export function classify(coverage: FileCoverage[], lint: LintResult, texts: Map<string, string>): void {
  for (const c of coverage) {
    const text = texts.get(c.file);
    if (!text) continue;
    const sf = ts.createSourceFile(c.file, text, ts.ScriptTarget.Latest, true);
    const lineOf = (pos: number) => sf.getLineAndCharacterOfPosition(pos).line + 1;
    const sinkLines = new Set(lint.sinks.filter((k) => k.file === c.file).map((k) => k.line));
    for (const m of c.missed) {
      // A function: its body (the parameters and the name are not code that runs)
      let nodes = nodesIn(sf, m.start, m.end);
      if (m.kind === 'function') nodes = nodes.flatMap((n) => (ts.isFunctionLike(n) && 'body' in n && n.body ? [n.body as ts.Node] : [n]));
      m.risk = classifyNodes(nodes, sinkLines, lineOf, sf);
    }
    for (const g of c.ignored) {
      if (!g.lines.length) continue;
      const start = sf.getPositionOfLineAndCharacter(g.lines[0] - 1, 0);
      const lastLine = Math.min(g.lines[g.lines.length - 1], sf.getLineStarts().length);
      const end = sf.getLineEndOfPosition(sf.getPositionOfLineAndCharacter(lastLine - 1, 0));
      // The statements that start on the excluded lines (a line can hold the head of a larger statement)
      const nodes: ts.Node[] = [];
      const visit = (n: ts.Node) => {
        const s = n.getStart(sf);
        if (s >= start && s <= end && (ts.isStatement(n) || ts.isExpression(n))) {
          nodes.push(n);
          return;
        }
        if (n.getEnd() < start || s > end) return;
        n.forEachChild(visit);
      };
      sf.forEachChild(visit);
      g.risk = classifyNodes(nodes, sinkLines, lineOf, sf);
    }
  }
}

export const RISK_TEXT: Record<Risk['level'], string> = { high: '高', review: '要確認', low: '低' };
export const RULE_TEXT: Record<string, string> = {
  'external-op': '外部操作を含む',
  call: '関数を呼ぶ',
  new: 'オブジェクトを作る',
  await: 'await / yield',
  loop: 'ループ',
  state: '外の状態を書き換える',
  throw: '例外を投げるだけ',
  control: '制御だけ(break・continue・return)',
  local: 'ローカル変数だけ',
  value: '値だけ',
  empty: '空',
};
