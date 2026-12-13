//! A static, general classification of code that the tests never ran (functions never called, branches never taken) and of
//! code excluded from coverage: how much risk it carries, by its shape only:
//!
//!   high    contains an external operation (a pawtrail sink) or an escape hatch                     rule: external-op
//!   review  a function call (other than inside a throw), a write to state outside the block, a loop, await/yield, or a
//!           `new` (other than of an Error)                                                  rule: call / state / loop / await / new
//!   low     anything else                                                 rule: value / control / throw / local / empty

use crate::ast::{build_tree, Tag, Tree};
use crate::coverage::{FileCoverage, Risk};
use crate::lang::Lang;
use crate::lint::LintResult;
use std::collections::{HashMap, HashSet};

fn level(r: &Risk) -> u8 {
    match r.level {
        "low" => 0,
        "review" => 1,
        _ => 2,
    }
}

const fn risk(level: &'static str, rule: &'static str) -> Risk {
    Risk { level, rule }
}

/// The outermost nodes that lie inside [start, end)
fn nodes_in(tree: &Tree, start: usize, end: usize) -> Vec<usize> {
    fn visit(tree: &Tree, i: usize, start: usize, end: usize, out: &mut Vec<usize>) {
        let n = &tree.nodes[i];
        if n.start >= start && n.end <= end {
            out.push(i);
            return;
        }
        if n.end <= start || n.start >= end {
            return;
        }
        for &c in &n.children {
            visit(tree, c, start, end, out);
        }
    }
    let mut out = vec![];
    for &r in &tree.roots {
        visit(tree, r, start, end, &mut out);
    }
    out
}

struct Classifier<'t> {
    tree: &'t Tree,
    sink_lines: &'t HashSet<usize>,
    risk: Option<Risk>,
    in_throw: usize,
}

impl Classifier<'_> {
    fn raise(&mut self, r: Risk) {
        self.risk = Some(match self.risk.take() {
            Some(cur) if level(&r) > level(&cur) => r,
            Some(cur) => cur,
            None => r,
        });
    }

    fn visit(&mut self, i: usize) {
        let n = &self.tree.nodes[i];
        // Sinks are known from the lint by line; the escape hatches are sinks too (kind dynamic). (A member, `fs.write`,
        // holds an identifier, its property name)
        if self.sink_lines.contains(&self.tree.line_of(n.start)) && matches!(n.tag, Tag::Call | Tag::New { .. } | Tag::Ident) {
            self.raise(risk("high", "external-op"));
        }
        if n.tag == Tag::Throw {
            self.in_throw += 1;
            for &c in &n.children {
                self.visit(c);
            }
            self.in_throw -= 1;
            self.raise(risk("low", "throw"));
            return;
        }
        match n.tag {
            Tag::Call if self.in_throw == 0 => self.raise(risk("review", "call")),
            Tag::New { error: false } if self.in_throw == 0 => self.raise(risk("review", "new")),
            Tag::Await => self.raise(risk("review", "await")),
            Tag::Loop => self.raise(risk("review", "loop")),
            Tag::Delete => self.raise(risk("review", "state")),
            Tag::Assign { local } | Tag::Update { local } => self.raise(if local { risk("low", "local") } else { risk("review", "state") }),
            Tag::Control => self.raise(risk("low", "control")),
            Tag::Local => self.raise(risk("low", "local")),
            _ => {}
        }
        for &c in &n.children {
            self.visit(c);
        }
    }
}

/// The risk of the code in the nodes
fn classify_nodes(tree: &Tree, nodes: &[usize], sink_lines: &HashSet<usize>) -> Risk {
    let mut c = Classifier { tree, sink_lines, risk: None, in_throw: 0 };
    for &n in nodes {
        c.visit(n);
    }
    if let Some(r) = c.risk {
        return r;
    }
    let empty = nodes.iter().all(|&n| tree.nodes[n].tag == Tag::Block { empty: true });
    if empty {
        risk("low", "empty")
    } else {
        risk("low", "value")
    }
}

/// UTF-16 offset -> UTF-8 offset
fn utf16_to_utf8(text: &str) -> Vec<usize> {
    let mut v = Vec::with_capacity(text.len() + 1);
    for (b, ch) in text.char_indices() {
        for _ in 0..ch.len_utf16() {
            v.push(b);
        }
    }
    v.push(text.len());
    v
}

/// Sets `risk` on the missed functions and branches and on the exclusions of each file
pub fn classify(coverage: &mut [FileCoverage], lint: &LintResult, texts: &HashMap<String, String>) {
    for c in coverage.iter_mut() {
        let Some(text) = texts.get(&c.file) else { continue };
        if text.is_empty() {
            continue;
        }
        let tree = build_tree(&c.file, text);
        let pos = utf16_to_utf8(text);
        let at = |u: usize| pos[u.min(pos.len() - 1)];
        let sink_lines: HashSet<usize> = lint.sinks.iter().filter(|k| k.file == c.file).map(|k| k.line).collect();
        for m in c.missed.iter_mut() {
            // A function: its body (the parameters and the name are not code that runs)
            let mut nodes = nodes_in(&tree, at(m.start), at(m.end));
            if m.kind == "function" {
                nodes = nodes
                    .into_iter()
                    .map(|n| match (tree.nodes[n].tag, tree.nodes[n].body) {
                        (Tag::FunctionLike, Some(b)) => b,
                        _ => n,
                    })
                    .collect();
            }
            m.risk = Some(classify_nodes(&tree, &nodes, &sink_lines));
        }
        for g in c.ignored.iter_mut() {
            let (Some(&first), Some(&last)) = (g.lines.first(), g.lines.last()) else { continue };
            let start = tree.line_start(first);
            let end = tree.line_end(last.min(tree.lines()));
            // The statements that start on the excluded lines (a line can hold the head of a larger statement)
            fn visit(tree: &Tree, i: usize, start: usize, end: usize, out: &mut Vec<usize>) {
                let n = &tree.nodes[i];
                if n.start >= start && n.start <= end && n.stmt_or_expr {
                    out.push(i);
                    return;
                }
                if n.end < start || n.start > end {
                    return;
                }
                for &c in &n.children {
                    visit(tree, c, start, end, out);
                }
            }
            let mut nodes = vec![];
            for &r in &tree.roots {
                visit(&tree, r, start, end, &mut nodes);
            }
            g.risk = Some(classify_nodes(&tree, &nodes, &sink_lines));
        }
    }
}

pub fn risk_text(level: &str, lang: Lang) -> &'static str {
    match level {
        "high" => lang.pick("high", "高"),
        "review" => lang.pick("check", "要確認"),
        _ => lang.pick("low", "低"),
    }
}

/// The reasons for a classification: the id, and the text in English and in Japanese
pub const RULE_TEXT: [(&str, &str, &str); 11] = [
    ("external-op", "contains an external operation", "外部操作を含む"),
    ("call", "calls a function", "関数を呼ぶ"),
    ("new", "creates an object", "オブジェクトを作る"),
    ("await", "await / yield", "await / yield"),
    ("loop", "a loop", "ループ"),
    ("state", "changes outer state", "外の状態を書き換える"),
    ("throw", "only throws", "例外を投げるだけ"),
    ("control", "only controls flow (break, continue, return)", "制御だけ(break・continue・return)"),
    ("local", "only local variables", "ローカル変数だけ"),
    ("value", "only a value", "値だけ"),
    ("empty", "empty", "空"),
];

pub fn rule_text(rule: &str, lang: Lang) -> &str {
    RULE_TEXT.iter().find(|(k, _, _)| *k == rule).map_or(rule, |&(_, en, ja)| lang.pick(en, ja))
}
