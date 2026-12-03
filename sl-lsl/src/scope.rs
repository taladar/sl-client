//! LSL's **scope rules**, implemented once: the walk that knows which
//! declaration every identifier in a [`Script`] names.
//!
//! The rules are these. Globals, functions and states are file-scoped and
//! order-insensitive — a name defined anywhere in the file counts, so LSL's
//! single-pass "defined before use" rule can only ever cause a *missed* error,
//! never a false one. Parameters and locals are block-scoped, the innermost
//! frame winning; a global initialiser sees no locals at all. Labels are scoped
//! to the function or event handler that declares them, so a `jump` may target
//! one further down or in a sibling block. Where a namespace declares one name
//! twice, the **first** declaration owns it and the later one is reported as a
//! redeclaration ([`Declaration::previous`]).
//!
//! [`walk`] applies those rules and tells a [`Visitor`] what it finds: every
//! [`Declaration`], every [`Reference`] already resolved to the [`Symbol`] it
//! names (or to nothing), and the bodies, statements and expressions it passes
//! through, each with the live [`Scope`] so a visitor can ask its own questions
//! of the bindings in force at that point (an expression's type, whether a name
//! is only a library constant).
//!
//! The semantic pass ([`crate::analyze`]) and the language server's navigation
//! are both visitors of this one walk, so a shadowing or scoping fix lands in
//! both at once.

use core::ops::Range;
use std::collections::HashMap;

use crate::ast::{
    Block, EventHandler, Expr, FunctionDef, GlobalItem, GlobalVar, Ident, Param, Script, StateDef,
    StateName, Stmt, TypeName, TypeRef,
};
use crate::syntax::{LslConstant, LslEvent, LslFunction, LslSyntax};

/// What a name resolves to: a declaration in the script or a symbol of the
/// grid's library.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Symbol<'a> {
    /// A user function.
    Function(&'a FunctionDef),
    /// A global variable.
    Global(&'a GlobalVar),
    /// A state (`default` or a named `state`).
    State(&'a StateDef),
    /// A parameter of the enclosing function or event handler.
    Param(&'a Param),
    /// A local variable of an enclosing block.
    Local {
        /// The local's name, as declared.
        name: &'a Ident,
        /// Its declared type.
        ty: &'a TypeRef,
    },
    /// A jump label of the enclosing function or event handler.
    Label(&'a Ident),
    /// A library function (`ll*`, `os*`).
    LibraryFunction(&'a LslFunction),
    /// A library constant (`TRUE`, `PI`, …).
    LibraryConstant(&'a LslConstant),
    /// A library event (`state_entry`, `touch_start`, …).
    Event(&'a LslEvent),
}

impl Symbol<'_> {
    /// The byte span of the declaring name, for a symbol the script declares;
    /// [`None`] for a library symbol, which has no definition in the source.
    #[must_use]
    pub fn declaration(&self) -> Option<Range<usize>> {
        match self {
            Self::Function(func) => Some(func.name.span.clone()),
            Self::Global(var) => Some(var.name.span.clone()),
            Self::State(state) => Some(state.name.span()),
            Self::Param(param) => Some(param.name.span.clone()),
            Self::Local { name, .. } | Self::Label(name) => Some(name.span.clone()),
            Self::LibraryFunction(_) | Self::LibraryConstant(_) | Self::Event(_) => None,
        }
    }

    /// The type of the value the symbol names, for a variable, parameter or
    /// constant whose type is known; [`None`] for anything else.
    #[must_use]
    pub const fn value_type(&self) -> Option<TypeName> {
        match self {
            Self::Global(var) => Some(var.ty.kind),
            Self::Param(param) => Some(param.ty.kind),
            Self::Local { ty, .. } => Some(ty.kind),
            Self::LibraryConstant(constant) => constant.constant_type,
            Self::Function(_)
            | Self::State(_)
            | Self::Label(_)
            | Self::LibraryFunction(_)
            | Self::Event(_) => None,
        }
    }
}

/// What a [`Declaration`] declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclarationKind<'a> {
    /// A user function.
    Function(&'a FunctionDef),
    /// A global variable.
    Global(&'a GlobalVar),
    /// A state.
    State(&'a StateDef),
    /// A parameter of a function or event handler.
    Param(&'a Param),
    /// A local variable, with its declared type.
    Local(&'a TypeRef),
    /// A jump label (`@label;`).
    Label,
}

/// One declaration the walk meets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declaration<'a> {
    /// The declared name.
    pub name: &'a str,
    /// The byte span of the declaring name.
    pub span: Range<usize>,
    /// What is declared.
    pub kind: DeclarationKind<'a>,
    /// The span of an earlier declaration of the same name in the same
    /// namespace and scope, which keeps the name: this one is a redeclaration
    /// nothing can refer to. [`None`] for the declaration that owns the name.
    pub previous: Option<Range<usize>>,
}

/// Where a [`Reference`] stands, which decides the namespace it resolves in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Site<'a> {
    /// A name used as a value — a variable, or the base of a member access
    /// (`v` in `v.x`). Resolves to a local, parameter, global or constant.
    Value,
    /// The callee of a call. Resolves to a user or library function.
    Call {
        /// The call's arguments.
        args: &'a [Expr],
        /// The byte span of the whole call.
        span: &'a Range<usize>,
    },
    /// The target of a `jump`. Resolves to a label of the enclosing body.
    Jump,
    /// The target of a `state` change. Resolves to a state.
    StateChange(&'a StateName),
    /// The name of an event handler. Resolves to a library event.
    EventHandler(&'a EventHandler),
}

/// One mention of a name, resolved.
#[derive(Debug, Clone, PartialEq)]
pub struct Reference<'a> {
    /// The name mentioned.
    pub name: &'a str,
    /// The byte span of the mention.
    pub span: Range<usize>,
    /// Where it stands.
    pub site: Site<'a>,
    /// What it resolves to, or [`None`] when nothing in its namespace bears the
    /// name.
    pub symbol: Option<Symbol<'a>>,
}

/// A function or event handler body, the unit labels and parameters are
/// scoped to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Body<'a> {
    /// A user function.
    Function(&'a FunctionDef),
    /// An event handler of a state.
    Event(&'a EventHandler),
}

/// The bindings in force at one point of the walk, for a [`Visitor`] to query.
#[derive(Debug)]
pub struct Scope<'a> {
    /// The grid library the names resolve against.
    syntax: &'a LslSyntax,
    /// User functions by name (the first declaration of each).
    functions: HashMap<&'a str, &'a FunctionDef>,
    /// Global variables by name (the first declaration of each).
    globals: HashMap<&'a str, &'a GlobalVar>,
    /// States by name, `default` included (the first declaration of each).
    states: HashMap<&'a str, &'a StateDef>,
    /// The parameter and local frames, innermost last; each holds the first
    /// declaration of every name in it.
    frames: Vec<HashMap<&'a str, Symbol<'a>>>,
    /// The labels of the body being walked (the first declaration of each).
    labels: HashMap<&'a str, &'a Ident>,
}

impl<'a> Scope<'a> {
    /// The grid library the names resolve against.
    #[must_use]
    pub const fn syntax(&self) -> &'a LslSyntax {
        self.syntax
    }

    /// What `name` names when used as a value: a parameter or local (innermost
    /// first), else a global, else a library constant.
    #[must_use]
    pub fn value(&self, name: &str) -> Option<Symbol<'a>> {
        self.frames
            .iter()
            .rev()
            .find_map(|frame| frame.get(name).copied())
            .or_else(|| self.globals.get(name).map(|var| Symbol::Global(var)))
            .or_else(|| self.syntax.constant(name).map(Symbol::LibraryConstant))
    }

    /// What `name` names when called: a user function, else a library function.
    #[must_use]
    pub fn callee(&self, name: &str) -> Option<Symbol<'a>> {
        self.functions
            .get(name)
            .map(|func| Symbol::Function(func))
            .or_else(|| self.syntax.function(name).map(Symbol::LibraryFunction))
    }

    /// The state called `name`, if the script declares one.
    #[must_use]
    pub fn state(&self, name: &str) -> Option<&'a StateDef> {
        self.states.get(name).copied()
    }

    /// The label called `name` in the body being walked, if it declares one.
    #[must_use]
    pub fn label(&self, name: &str) -> Option<&'a Ident> {
        self.labels.get(name).copied()
    }
}

/// What [`walk`] reports. Every method defaults to doing nothing, so a visitor
/// implements only what it reads.
pub trait Visitor<'a> {
    /// A declaration: the file-scoped ones (globals, functions, states) first,
    /// before anything else is walked, then each parameter, local and label as
    /// the walk reaches it.
    fn declaration(&mut self, _scope: &Scope<'a>, _declaration: Declaration<'a>) {}

    /// A mention of a name, resolved against the bindings in force.
    fn reference(&mut self, _scope: &Scope<'a>, _reference: Reference<'a>) {}

    /// Entering a state, before its event handlers.
    fn enter_state(&mut self, _scope: &Scope<'a>, _state: &'a StateDef) {}

    /// Entering a function or event handler body, before its parameters are
    /// declared.
    fn enter_body(&mut self, _scope: &Scope<'a>, _body: Body<'a>) {}

    /// Leaving a function or event handler body.
    fn leave_body(&mut self, _scope: &Scope<'a>, _body: Body<'a>) {}

    /// Entering a statement, before anything inside it.
    fn enter_stmt(&mut self, _scope: &Scope<'a>, _stmt: &'a Stmt) {}

    /// Leaving a statement, after everything inside it.
    fn leave_stmt(&mut self, _scope: &Scope<'a>, _stmt: &'a Stmt) {}

    /// An expression, before anything inside it.
    fn expr(&mut self, _scope: &Scope<'a>, _expr: &'a Expr) {}
}

/// Walk `script` under LSL's scope rules against the grid library `syntax`,
/// telling `visitor` what it finds, and return the file-scoped bindings for
/// any question that needs the whole file (which states exist, for instance).
///
/// Global initialisers and function bodies are walked in source order, then
/// the states.
pub fn walk<'a, V: Visitor<'a>>(
    script: &'a Script,
    syntax: &'a LslSyntax,
    visitor: &mut V,
) -> Scope<'a> {
    let mut walker = Walker {
        scope: Scope {
            syntax,
            functions: HashMap::new(),
            globals: HashMap::new(),
            states: HashMap::new(),
            frames: Vec::new(),
            labels: HashMap::new(),
        },
        visitor,
    };
    walker.collect(script);
    walker.declare_file_scope(script);
    for item in &script.globals {
        match item {
            GlobalItem::Variable(var) => {
                if let Some(init) = &var.init {
                    walker.walk_expr(init);
                }
            }
            GlobalItem::Function(func) => walker.walk_body(Body::Function(func)),
        }
    }
    for state in &script.states {
        walker.visitor.enter_state(&walker.scope, state);
        for handler in &state.events {
            walker.walk_body(Body::Event(handler));
        }
    }
    walker.scope
}

/// The walk's state: the scope and the visitor it reports to.
struct Walker<'a, 'v, V> {
    /// The bindings in force.
    scope: Scope<'a>,
    /// Whom to tell.
    visitor: &'v mut V,
}

impl<'a, V: Visitor<'a>> Walker<'a, '_, V> {
    /// Fill the file-scoped tables, the first declaration of each name winning.
    fn collect(&mut self, script: &'a Script) {
        for item in &script.globals {
            match item {
                GlobalItem::Function(func) => {
                    let _first = self
                        .scope
                        .functions
                        .entry(func.name.name.as_str())
                        .or_insert(func);
                }
                GlobalItem::Variable(var) => {
                    let _first = self
                        .scope
                        .globals
                        .entry(var.name.name.as_str())
                        .or_insert(var);
                }
            }
        }
        for state in &script.states {
            let _first = self.scope.states.entry(state.name.name()).or_insert(state);
        }
    }

    /// Report the file-scoped declarations, once the tables are complete.
    fn declare_file_scope(&mut self, script: &'a Script) {
        for item in &script.globals {
            let declaration = match item {
                GlobalItem::Function(func) => {
                    let owner = self.scope.functions.get(func.name.name.as_str());
                    Declaration {
                        name: &func.name.name,
                        span: func.name.span.clone(),
                        kind: DeclarationKind::Function(func),
                        previous: owner.map(|first| first.name.span.clone()),
                    }
                }
                GlobalItem::Variable(var) => {
                    let owner = self.scope.globals.get(var.name.name.as_str());
                    Declaration {
                        name: &var.name.name,
                        span: var.name.span.clone(),
                        kind: DeclarationKind::Global(var),
                        previous: owner.map(|first| first.name.span.clone()),
                    }
                }
            };
            self.declare(declaration);
        }
        for state in &script.states {
            let owner = self.scope.states.get(state.name.name());
            let declaration = Declaration {
                name: state.name.name(),
                span: state.name.span(),
                kind: DeclarationKind::State(state),
                previous: owner.map(|first| first.name.span()),
            };
            self.declare(declaration);
        }
    }

    /// Report `declaration`, clearing [`Declaration::previous`] when the
    /// earlier declaration it names is this one.
    fn declare(&mut self, mut declaration: Declaration<'a>) {
        if declaration.previous.as_ref() == Some(&declaration.span) {
            declaration.previous = None;
        }
        self.visitor.declaration(&self.scope, declaration);
    }

    /// Report a mention of `name`, resolved to `symbol`.
    fn refer(&mut self, ident: &'a Ident, site: Site<'a>, symbol: Option<Symbol<'a>>) {
        let reference = Reference {
            name: &ident.name,
            span: ident.span.clone(),
            site,
            symbol,
        };
        self.visitor.reference(&self.scope, reference);
    }

    /// Walk a function or event handler: its labels and parameters are in
    /// scope for exactly its body.
    fn walk_body(&mut self, body: Body<'a>) {
        let (params, block) = match body {
            Body::Function(func) => (&func.params, &func.body),
            Body::Event(handler) => (&handler.params, &handler.body),
        };
        let mut labels = HashMap::new();
        collect_labels(block, &mut labels);
        self.scope.labels = labels;
        self.scope.frames = vec![HashMap::new()];
        self.visitor.enter_body(&self.scope, body);
        if let Body::Event(handler) = body {
            let event = self
                .scope
                .syntax
                .event(&handler.name.name)
                .map(Symbol::Event);
            self.refer(&handler.name, Site::EventHandler(handler), event);
        }
        for param in params {
            self.bind(
                &param.name,
                Symbol::Param(param),
                DeclarationKind::Param(param),
            );
        }
        self.walk_block(block);
        self.visitor.leave_body(&self.scope, body);
        self.scope.frames.clear();
        self.scope.labels.clear();
    }

    /// Bind `name` to `symbol` in the innermost frame (unless the frame already
    /// binds it) and report the declaration.
    fn bind(&mut self, name: &'a Ident, symbol: Symbol<'a>, kind: DeclarationKind<'a>) {
        let previous = self.scope.frames.last_mut().and_then(|frame| {
            let owner = frame.entry(name.name.as_str()).or_insert(symbol);
            owner.declaration()
        });
        self.declare(Declaration {
            name: &name.name,
            span: name.span.clone(),
            kind,
            previous,
        });
    }

    /// Walk a braced block in a frame of its own.
    fn walk_block(&mut self, block: &'a Block) {
        self.scope.frames.push(HashMap::new());
        for stmt in &block.statements {
            self.walk_stmt(stmt);
        }
        let _frame = self.scope.frames.pop();
    }

    /// Walk one statement.
    fn walk_stmt(&mut self, stmt: &'a Stmt) {
        self.visitor.enter_stmt(&self.scope, stmt);
        match stmt {
            Stmt::Empty(_) | Stmt::Error(_) => {}
            Stmt::Local { ty, name, init, .. } => {
                // Bound before the initialiser is walked, so `integer x = x;`
                // refers to the new local.
                self.bind(name, Symbol::Local { name, ty }, DeclarationKind::Local(ty));
                if let Some(init) = init {
                    self.walk_expr(init);
                }
            }
            Stmt::Expr { expr, .. } => self.walk_expr(expr),
            Stmt::Block(block) => self.walk_block(block),
            Stmt::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                self.walk_expr(cond);
                self.walk_stmt(then_branch);
                if let Some(else_branch) = else_branch {
                    self.walk_stmt(else_branch);
                }
            }
            Stmt::While { cond, body, .. } => {
                self.walk_expr(cond);
                self.walk_stmt(body);
            }
            Stmt::DoWhile { body, cond, .. } => {
                self.walk_stmt(body);
                self.walk_expr(cond);
            }
            Stmt::For {
                init,
                cond,
                incr,
                body,
                ..
            } => {
                for expr in init {
                    self.walk_expr(expr);
                }
                if let Some(cond) = cond {
                    self.walk_expr(cond);
                }
                for expr in incr {
                    self.walk_expr(expr);
                }
                self.walk_stmt(body);
            }
            Stmt::Return { value, .. } => {
                if let Some(value) = value {
                    self.walk_expr(value);
                }
            }
            Stmt::Jump { label, .. } => {
                let target = self.scope.label(&label.name).map(Symbol::Label);
                self.refer(label, Site::Jump, target);
            }
            Stmt::Label { name, .. } => {
                let previous = self.scope.label(&name.name).map(|first| first.span.clone());
                self.declare(Declaration {
                    name: &name.name,
                    span: name.span.clone(),
                    kind: DeclarationKind::Label,
                    previous,
                });
            }
            Stmt::StateChange { target, .. } => {
                let state = self.scope.state(target.name()).map(Symbol::State);
                let reference = Reference {
                    name: target.name(),
                    span: target.span(),
                    site: Site::StateChange(target),
                    symbol: state,
                };
                self.visitor.reference(&self.scope, reference);
            }
        }
        self.visitor.leave_stmt(&self.scope, stmt);
    }

    /// Walk one expression, in source order.
    fn walk_expr(&mut self, expr: &'a Expr) {
        self.visitor.expr(&self.scope, expr);
        match expr {
            Expr::Integer { .. } | Expr::Float { .. } | Expr::Str { .. } | Expr::Error(_) => {}
            Expr::Variable(id) | Expr::Member { base: id, .. } => {
                let symbol = self.scope.value(&id.name);
                self.refer(id, Site::Value, symbol);
            }
            Expr::Call { callee, args, span } => {
                let symbol = self.scope.callee(&callee.name);
                self.refer(callee, Site::Call { args, span }, symbol);
                for arg in args {
                    self.walk_expr(arg);
                }
            }
            Expr::List { elements, .. } => {
                for element in elements {
                    self.walk_expr(element);
                }
            }
            Expr::Vector { x, y, z, .. } => {
                self.walk_expr(x);
                self.walk_expr(y);
                self.walk_expr(z);
            }
            Expr::Rotation { x, y, z, s, .. } => {
                self.walk_expr(x);
                self.walk_expr(y);
                self.walk_expr(z);
                self.walk_expr(s);
            }
            Expr::Prefix { operand, .. }
            | Expr::Postfix { operand, .. }
            | Expr::Cast { operand, .. }
            | Expr::Paren { inner: operand, .. }
            | Expr::Print { arg: operand, .. } => self.walk_expr(operand),
            Expr::Binary { lhs, rhs, .. } => {
                self.walk_expr(lhs);
                self.walk_expr(rhs);
            }
            Expr::Assign { target, value, .. } => {
                self.walk_expr(target);
                self.walk_expr(value);
            }
        }
    }
}

/// Collect the labels a body declares, nested blocks included, the first
/// declaration of each name winning.
fn collect_labels<'a>(block: &'a Block, out: &mut HashMap<&'a str, &'a Ident>) {
    for stmt in &block.statements {
        collect_labels_stmt(stmt, out);
    }
}

/// Collect the labels one statement (and the statements inside it) declares.
fn collect_labels_stmt<'a>(stmt: &'a Stmt, out: &mut HashMap<&'a str, &'a Ident>) {
    match stmt {
        Stmt::Label { name, .. } => {
            let _first = out.entry(name.name.as_str()).or_insert(name);
        }
        Stmt::Block(block) => collect_labels(block, out),
        Stmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            collect_labels_stmt(then_branch, out);
            if let Some(else_branch) = else_branch {
                collect_labels_stmt(else_branch, out);
            }
        }
        Stmt::While { body, .. } | Stmt::DoWhile { body, .. } | Stmt::For { body, .. } => {
            collect_labels_stmt(body, out);
        }
        Stmt::Empty(_)
        | Stmt::Error(_)
        | Stmt::Local { .. }
        | Stmt::Expr { .. }
        | Stmt::Return { .. }
        | Stmt::Jump { .. }
        | Stmt::StateChange { .. } => {}
    }
}

#[cfg(test)]
mod tests {
    use core::ops::Range;

    use pretty_assertions::assert_eq;

    use super::{Declaration, Reference, Scope, Site, Visitor, walk};
    use crate::{LslSyntax, parse};

    /// What one mention resolved to, by declaration span: `Some(decl)` for a
    /// user symbol, `None` for nothing.
    type Resolved = (String, Range<usize>, Option<Range<usize>>);

    /// Records every reference (by its declaration span) and every
    /// declaration (with the redeclared span).
    #[derive(Default)]
    struct Recorder {
        /// The references, in walk order.
        references: Vec<Resolved>,
        /// The declarations as `(name, span, previous)`, in walk order.
        declarations: Vec<(String, Range<usize>, Option<Range<usize>>)>,
    }

    impl<'a> Visitor<'a> for Recorder {
        fn declaration(&mut self, _scope: &Scope<'a>, declaration: Declaration<'a>) {
            self.declarations.push((
                declaration.name.to_owned(),
                declaration.span,
                declaration.previous,
            ));
        }

        fn reference(&mut self, _scope: &Scope<'a>, reference: Reference<'a>) {
            if matches!(reference.site, Site::EventHandler(_)) {
                return;
            }
            let decl = reference.symbol.and_then(|symbol| symbol.declaration());
            self.references
                .push((reference.name.to_owned(), reference.span, decl));
        }
    }

    /// Walk `source` with an empty library and record what it reports.
    fn record(source: &str) -> Recorder {
        let parsed = parse(source);
        let syntax = LslSyntax::default();
        let mut recorder = Recorder::default();
        let _scope = walk(&parsed.script, &syntax, &mut recorder);
        recorder
    }

    /// The byte span of the `nth` (zero-based) whole-word occurrence of
    /// `word` — so `g` does not match inside `integer`.
    fn nth(source: &str, word: &str, nth: usize) -> Result<Range<usize>, String> {
        let is_ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
        source
            .match_indices(word)
            .map(|(start, _)| start..start.saturating_add(word.len()))
            .filter(|span| {
                let before = source.get(..span.start).and_then(|s| s.chars().next_back());
                let after = source.get(span.end..).and_then(|s| s.chars().next());
                !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
            })
            .nth(nth)
            .ok_or_else(|| format!("no occurrence {nth} of `{word}`"))
    }

    /// The declaration span each reference to `name` resolves to, in order.
    fn resolutions(recorder: &Recorder, name: &str) -> Vec<Option<Range<usize>>> {
        recorder
            .references
            .iter()
            .filter(|(reference, _, _)| reference == name)
            .map(|(_, _, decl)| decl.clone())
            .collect()
    }

    /// The innermost binding wins, and a block's local stops shadowing when the
    /// block ends.
    #[test]
    fn innermost_frame_wins_until_its_block_ends() -> Result<(), String> {
        let source = "integer x;\nf(integer x) { { integer x; x; } x; }\ng() { x; }\n";
        let recorder = record(source);
        assert_eq!(
            resolutions(&recorder, "x"),
            vec![
                Some(nth(source, "x", 2)?),
                Some(nth(source, "x", 1)?),
                Some(nth(source, "x", 0)?),
            ]
        );
        Ok(())
    }

    /// A global initialiser sees neither locals nor parameters, only globals.
    #[test]
    fn global_initialiser_sees_only_globals() -> Result<(), String> {
        let source = "integer g = p;\nf(integer p) {}\ninteger h = g;\n";
        let recorder = record(source);
        assert_eq!(resolutions(&recorder, "p"), vec![None]);
        assert_eq!(
            resolutions(&recorder, "g"),
            vec![Some(nth(source, "g", 0)?)]
        );
        Ok(())
    }

    /// File-scoped names resolve order-insensitively: a call before the
    /// function, a state change before the state.
    #[test]
    fn file_scope_is_order_insensitive() -> Result<(), String> {
        let source = "f() { g(); }\ng() {}\ndefault { state_entry() { state later; } }\n\
                      state later { state_entry() {} }\n";
        let recorder = record(source);
        assert_eq!(
            resolutions(&recorder, "g"),
            vec![Some(nth(source, "g", 1)?)]
        );
        assert_eq!(
            resolutions(&recorder, "later"),
            vec![Some(nth(source, "later", 1)?)]
        );
        Ok(())
    }

    /// The first declaration of a name owns it: the second is reported as a
    /// redeclaration of it, and a use resolves to the first.
    #[test]
    fn first_declaration_owns_the_name() -> Result<(), String> {
        let source = "f(integer a, string a) { integer b; string b; a; b; }\n";
        let recorder = record(source);
        let a0 = nth(source, "a", 0)?;
        let b0 = nth(source, "b", 0)?;
        let redeclared: Vec<_> = recorder
            .declarations
            .iter()
            .filter(|(_, _, previous)| previous.is_some())
            .map(|(name, _, previous)| (name.clone(), previous.clone()))
            .collect();
        assert_eq!(
            redeclared,
            vec![
                ("a".to_owned(), Some(a0.clone())),
                ("b".to_owned(), Some(b0.clone())),
            ]
        );
        assert_eq!(resolutions(&recorder, "a"), vec![Some(a0)]);
        assert_eq!(resolutions(&recorder, "b"), vec![Some(b0)]);
        Ok(())
    }

    /// A local in an inner block may reuse an outer name without being a
    /// redeclaration.
    #[test]
    fn shadowing_is_not_redeclaration() {
        let recorder = record("f(integer a) { integer a; { integer a; } }\n");
        assert!(
            recorder
                .declarations
                .iter()
                .all(|(_, _, previous)| previous.is_none())
        );
    }

    /// A local is bound before its initialiser, so `integer x = x;` refers to
    /// itself.
    #[test]
    fn local_initialiser_sees_the_new_local() -> Result<(), String> {
        let source = "integer x;\nf() { integer x = x; }\n";
        let recorder = record(source);
        assert_eq!(
            resolutions(&recorder, "x"),
            vec![Some(nth(source, "x", 1)?)]
        );
        Ok(())
    }

    /// Labels are scoped to their body: a forward jump into a nested block
    /// resolves, a jump to another function's label does not.
    #[test]
    fn labels_are_scoped_to_their_body() -> Result<(), String> {
        let source = "f() { jump out; { @out; } }\ng() { jump out; }\n";
        let recorder = record(source);
        assert_eq!(
            resolutions(&recorder, "out"),
            vec![Some(nth(source, "out", 1)?), None]
        );
        Ok(())
    }
}
