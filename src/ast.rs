//! A flat syntax tree of a JavaScript / TypeScript file, shaped like the TypeScript compiler's tree (the first implementation
//! of pawtrail used the TypeScript compiler; its results are the golden files of tests/golden.rs): parsed with oxc, then
//! adjusted where the two trees differ:
//!
//! - `export function f` / `export const x`: TypeScript has no export node; the declaration starts at `export`
//! - methods, getters, setters, constructors: TypeScript has one function-like node from the name on; oxc has a method
//!   node around a function node that starts at `(` (the function node is dropped here)
//! - arrow functions with an expression body: the body is the expression
//!
//! Offsets are UTF-8 bytes (oxc's spans).

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast::AstKind;
use oxc_ast_visit::Visit;
use oxc_parser::{Parser, ParserReturn};
use oxc_span::{GetSpan, SourceType};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tag {
    /// TypeScript's Identifier (references, names, bindings, labels)
    Ident,
    /// TypeScript's PropertyAccessExpression (`a.b`, `a.#b`)
    Member,
    /// TypeScript's CallExpression (including `import(...)` and `super(...)`)
    Call,
    New {
        error: bool,
    },
    /// await or yield
    Await,
    Loop,
    Delete,
    Assign {
        local: bool,
    },
    Update {
        local: bool,
    },
    /// break, continue, return without a value
    Control,
    /// A variable declaration (also the catch clause's)
    Local,
    Throw,
    Block {
        empty: bool,
    },
    FunctionLike,
    Other,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub tag: Tag,
    pub start: usize,
    pub end: usize,
    pub children: Vec<usize>,
    /// ts.isStatement(node) || ts.isExpression(node)
    pub stmt_or_expr: bool,
    /// For function-like nodes: the body (a block, or an arrow function's expression)
    pub body: Option<usize>,
}

pub struct Tree {
    pub nodes: Vec<Node>,
    pub roots: Vec<usize>,
    line_starts: Vec<usize>,
    pub text_len: usize,
}

impl Tree {
    /// 1-based line of a byte offset
    pub fn line_of(&self, off: usize) -> usize {
        self.line_starts.partition_point(|&s| s <= off)
    }
    pub fn line_start(&self, line: usize) -> usize {
        self.line_starts[(line - 1).min(self.line_starts.len() - 1)]
    }
    /// The offset of the end of the line (its line break, or the end of the text)
    pub fn line_end(&self, line: usize) -> usize {
        self.line_starts.get(line).map_or(self.text_len, |&s| s - 1)
    }
    pub fn lines(&self) -> usize {
        self.line_starts.len()
    }
}

pub fn line_starts(text: &str) -> Vec<usize> {
    let mut v = vec![0];
    v.extend(text.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i + 1));
    v
}

pub fn source_type(file: &str) -> SourceType {
    let st = SourceType::from_path(file).unwrap_or_default();
    // TypeScript reads .js files with JSX allowed, .ts without
    if file.ends_with(".js") || file.ends_with(".mjs") || file.ends_with(".cjs") {
        st.with_jsx(true)
    } else {
        st
    }
}

pub fn parse<'a>(alloc: &'a Allocator, file: &str, text: &'a str) -> ParserReturn<'a> {
    Parser::new(alloc, text, source_type(file)).parse()
}

/// Where a node goes in the tree: a node of its own, or dropped (its children go to the parent)
#[derive(Clone, Copy)]
enum Entry {
    Node(usize),
    Dropped,
}

struct Builder<'a> {
    nodes: Vec<Node>,
    roots: Vec<usize>,
    stack: Vec<(Entry, AstKind<'a>)>,
    /// The start of a declaration after `export` (TypeScript puts the modifier in the declaration)
    pending_start: Option<usize>,
    /// The function-like node whose body is the next node (arrow functions)
    pending_body: Option<usize>,
}

fn is_error_new(n: &NewExpression) -> bool {
    matches!(&n.callee, Expression::Identifier(id) if id.name.ends_with("Error"))
}

impl<'a> Builder<'a> {
    fn parent_node(&self) -> Option<usize> {
        self.stack.iter().rev().find_map(|(e, _)| if let Entry::Node(i) = e { Some(*i) } else { None })
    }
    fn parent_kind(&self) -> Option<AstKind<'a>> {
        self.stack.last().map(|(_, k)| *k)
    }

    fn tag_of(&self, kind: &AstKind<'a>) -> Tag {
        match kind {
            AstKind::IdentifierReference(_) | AstKind::IdentifierName(_) | AstKind::BindingIdentifier(_) | AstKind::LabelIdentifier(_) => Tag::Ident,
            AstKind::StaticMemberExpression(_) | AstKind::PrivateFieldExpression(_) => Tag::Member,
            AstKind::CallExpression(_) | AstKind::ImportExpression(_) => Tag::Call,
            AstKind::NewExpression(n) => Tag::New { error: is_error_new(n) },
            AstKind::AwaitExpression(_) | AstKind::YieldExpression(_) => Tag::Await,
            AstKind::ForStatement(_) | AstKind::ForInStatement(_) | AstKind::ForOfStatement(_) | AstKind::WhileStatement(_) | AstKind::DoWhileStatement(_) => {
                Tag::Loop
            }
            AstKind::UnaryExpression(u) if u.operator == UnaryOperator::Delete => Tag::Delete,
            AstKind::AssignmentExpression(a) => Tag::Assign { local: matches!(a.left, AssignmentTarget::AssignmentTargetIdentifier(_)) },
            AstKind::UpdateExpression(u) => Tag::Update { local: matches!(u.argument, SimpleAssignmentTarget::AssignmentTargetIdentifier(_)) },
            AstKind::BreakStatement(_) | AstKind::ContinueStatement(_) => Tag::Control,
            AstKind::ReturnStatement(r) if r.argument.is_none() => Tag::Control,
            AstKind::VariableDeclarator(_) | AstKind::CatchParameter(_) => Tag::Local,
            AstKind::ThrowStatement(_) => Tag::Throw,
            AstKind::BlockStatement(b) => Tag::Block { empty: b.body.is_empty() },
            AstKind::FunctionBody(b) => Tag::Block { empty: b.statements.is_empty() && b.directives.is_empty() },
            AstKind::Function(_) | AstKind::ArrowFunctionExpression(_) | AstKind::MethodDefinition(_) => Tag::FunctionLike,
            AstKind::ObjectProperty(p) if p.method || p.kind != PropertyKind::Init => Tag::FunctionLike,
            _ => Tag::Other,
        }
    }

    /// ts.isStatement || ts.isExpression, for the node as TypeScript would have it
    fn stmt_or_expr(&self, kind: &AstKind<'a>) -> bool {
        let parent = self.parent_kind();
        match kind {
            // Statements
            AstKind::BlockStatement(_) => !matches!(parent, Some(AstKind::TryStatement(_) | AstKind::CatchClause(_))),
            AstKind::VariableDeclaration(_) => !matches!(parent, Some(AstKind::ForStatement(_) | AstKind::ForInStatement(_) | AstKind::ForOfStatement(_))),
            AstKind::Directive(_)
            | AstKind::EmptyStatement(_)
            | AstKind::ExpressionStatement(_)
            | AstKind::IfStatement(_)
            | AstKind::DoWhileStatement(_)
            | AstKind::WhileStatement(_)
            | AstKind::ForStatement(_)
            | AstKind::ForInStatement(_)
            | AstKind::ForOfStatement(_)
            | AstKind::ContinueStatement(_)
            | AstKind::BreakStatement(_)
            | AstKind::ReturnStatement(_)
            | AstKind::WithStatement(_)
            | AstKind::SwitchStatement(_)
            | AstKind::LabeledStatement(_)
            | AstKind::ThrowStatement(_)
            | AstKind::TryStatement(_)
            | AstKind::DebuggerStatement(_)
            | AstKind::ImportDeclaration(_)
            | AstKind::ExportNamedDeclaration(_)
            | AstKind::ExportFromDeclaration(_)
            | AstKind::ExportAllDeclaration(_)
            | AstKind::ExportDefaultDeclaration(_)
            | AstKind::TSExportAssignment(_)
            | AstKind::TSNamespaceExportDeclaration(_)
            | AstKind::TSImportEqualsDeclaration(_)
            | AstKind::TSTypeAliasDeclaration(_)
            | AstKind::TSInterfaceDeclaration(_)
            | AstKind::TSEnumDeclaration(_)
            | AstKind::TSExternalModuleDeclaration(_)
            | AstKind::TSNamespaceDeclaration(_)
            | AstKind::TSGlobalDeclaration(_) => true,
            AstKind::Function(_) | AstKind::Class(_) => true, // declarations are statements, the others expressions
            // Expressions (TypeScript counts every identifier as one)
            AstKind::IdentifierReference(_)
            | AstKind::IdentifierName(_)
            | AstKind::BindingIdentifier(_)
            | AstKind::LabelIdentifier(_)
            | AstKind::PrivateIdentifier(_)
            | AstKind::ThisExpression(_)
            | AstKind::Super(_)
            | AstKind::ArrayExpression(_)
            | AstKind::ArrayAssignmentTarget(_)
            | AstKind::ObjectExpression(_)
            | AstKind::ObjectAssignmentTarget(_)
            | AstKind::TemplateLiteral(_)
            | AstKind::TaggedTemplateExpression(_)
            | AstKind::ComputedMemberExpression(_)
            | AstKind::StaticMemberExpression(_)
            | AstKind::PrivateFieldExpression(_)
            | AstKind::CallExpression(_)
            | AstKind::NewExpression(_)
            | AstKind::ImportMeta(_)
            | AstKind::NewTarget(_)
            | AstKind::SpreadElement(_)
            | AstKind::UpdateExpression(_)
            | AstKind::UnaryExpression(_)
            | AstKind::BinaryExpression(_)
            | AstKind::PrivateInExpression(_)
            | AstKind::LogicalExpression(_)
            | AstKind::ConditionalExpression(_)
            | AstKind::AssignmentExpression(_)
            | AstKind::SequenceExpression(_)
            | AstKind::AwaitExpression(_)
            | AstKind::ChainExpression(_)
            | AstKind::ParenthesizedExpression(_)
            | AstKind::ArrowFunctionExpression(_)
            | AstKind::YieldExpression(_)
            | AstKind::ImportExpression(_)
            | AstKind::BooleanLiteral(_)
            | AstKind::NullLiteral(_)
            | AstKind::NumericLiteral(_)
            | AstKind::StringLiteral(_)
            | AstKind::BigIntLiteral(_)
            | AstKind::RegExpLiteral(_)
            | AstKind::Elision(_)
            | AstKind::JSXElement(_)
            | AstKind::JSXFragment(_)
            | AstKind::TSAsExpression(_)
            | AstKind::TSSatisfiesExpression(_)
            | AstKind::TSTypeAssertion(_)
            | AstKind::TSNonNullExpression(_)
            | AstKind::TSInstantiationExpression(_) => true,
            _ => false,
        }
    }

    /// Nodes that TypeScript does not have
    fn dropped(&self, kind: &AstKind<'a>) -> bool {
        match kind {
            AstKind::Program(_) | AstKind::ExportDeclaration(_) | AstKind::FormalParameters(_) | AstKind::ClassBody(_) => true,
            AstKind::ExportDefaultDeclaration(d) => {
                matches!(d.declaration, ExportDefaultDeclarationKind::FunctionDeclaration(_) | ExportDefaultDeclarationKind::ClassDeclaration(_))
            }
            // A constructor's `constructor` is a keyword to TypeScript, not a name
            AstKind::IdentifierName(_) => matches!(self.parent_kind(), Some(AstKind::MethodDefinition(m)) if m.kind == MethodDefinitionKind::Constructor),
            AstKind::Function(_) => match self.parent_kind() {
                Some(AstKind::MethodDefinition(_)) => true,
                Some(AstKind::ObjectProperty(p)) => p.method || p.kind != PropertyKind::Init,
                _ => false,
            },
            _ => false,
        }
    }
}

impl<'a> Visit<'a> for Builder<'a> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        if self.dropped(&kind) {
            if let AstKind::ExportDeclaration(_) | AstKind::ExportDefaultDeclaration(_) = kind {
                self.pending_start = Some(kind.span().start as usize);
            }
            self.stack.push((Entry::Dropped, kind));
            return;
        }
        let span = kind.span();
        let mut start = span.start as usize;
        if let Some(s) = self.pending_start.take() {
            start = s;
        }
        let idx = self.nodes.len();
        let tag = self.tag_of(&kind);
        if let AstKind::FunctionBody(_) = kind {
            // The body of the function-like node it belongs to
            // (a method's function node is dropped: the nearest node is the method)
            let owner = match self.parent_kind() {
                Some(AstKind::Function(_) | AstKind::ArrowFunctionExpression(_)) => self.parent_node(),
                _ => None,
            };
            if let Some(o) = owner {
                self.nodes[o].body = Some(idx);
            }
        }
        let stmt_or_expr = self.stmt_or_expr(&kind);
        let node = Node { tag, start, end: span.end as usize, children: vec![], stmt_or_expr, body: None };
        match self.parent_node() {
            Some(p) => self.nodes[p].children.push(idx),
            None => self.roots.push(idx),
        }
        // An arrow function's expression body: the first node after the parameters
        if let Some(owner) = self.pending_body {
            if self.parent_node() == Some(owner) && !matches!(kind, AstKind::TSTypeAnnotation(_)) {
                self.nodes[owner].body = Some(idx);
                self.pending_body = None;
            }
        }
        self.nodes.push(node);
        self.stack.push((Entry::Node(idx), kind));
    }

    fn leave_node(&mut self, kind: AstKind<'a>) {
        self.stack.pop();
        // After an expression-bodied arrow function's parameters, the next child is its body
        if let AstKind::FormalParameters(_) = kind {
            if let Some(AstKind::ArrowFunctionExpression(a)) = self.parent_kind() {
                if !matches!(a.body, ArrowFunctionBody::FunctionBody(_)) {
                    self.pending_body = self.parent_node();
                }
            }
        }
    }
}

pub fn build_tree(file: &str, text: &str) -> Tree {
    let alloc = Allocator::default();
    let ret = parse(&alloc, file, text);
    let mut b = Builder { nodes: vec![], roots: vec![], stack: vec![], pending_start: None, pending_body: None };
    b.visit_program(&ret.program);
    Tree { nodes: b.nodes, roots: b.roots, line_starts: line_starts(text), text_len: text.len() }
}
