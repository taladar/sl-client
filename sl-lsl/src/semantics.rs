//! The **semantic pass** over the [`crate::ast`] tree — the checks LSL's type
//! rules make decidable *locally*, without a grid round-trip.
//!
//! [`analyze`] walks a parsed [`Script`] against the grid's library
//! ([`LslSyntax`], from the `LSLSyntax` capability) and returns a list of
//! [`Diagnostic`]s: **undefined symbols** (calls, variables, states, labels,
//! events), **call arity and type** at the call site, **return** correctness
//! (a value where none is wanted, a missing value, a function that can fall off
//! its end), **duplicate definitions**, and **state reachability**.
//!
//! This earns its keep because **SL has no compile-without-save**: compilation
//! happens *as part of* the upload, so every "did I typo that function name?"
//! is a network round-trip that mutates the world (the in-world script is
//! replaced and its state resets). Local checking is the only way to type-check
//! without touching the grid.
//!
//! ## The no-false-positive bar
//!
//! A false *error* on code the grid would happily compile is worse than no
//! error at all, so the pass is deliberately conservative:
//!
//! - Checks that would false-positive without the library table are **gated on
//!   a non-empty table** — an empty [`LslSyntax`] (the grid data not yet
//!   fetched) suppresses undefined-symbol reporting rather than flagging every
//!   `ll*` call and every `PI`.
//! - Type inference returns "unknown" generously — for arithmetic whose result
//!   type is operand-dependent, for a void call used as a value, for anything it
//!   cannot pin down — and an unknown operand **skips** the type check rather
//!   than guessing.
//! - Symbol resolution is **order-insensitive**: a name defined anywhere in the
//!   right scope counts as defined, so LSL's single-pass "defined before use"
//!   rule can only ever cause a *missed* error here, never a false one. The
//!   resolution itself is [`crate::scope`]'s, which the language server's
//!   navigation reads too.
//! - Missing-return-on-a-path is a **warning**, not an error, because the grid's
//!   own tolerance for falling off the end of a value function is not something
//!   this pass claims to speak for authoritatively.
//!
//! Three things stay authoritative on the server and the pass does not claim to
//! speak for them: the Mono/CIL path is only *semantically equivalent* to the
//! legacy bytecode; OpenSim compiles LSL to C# with its own quirks; and several
//! failures are not front-end errors at all (script too large, no modify
//! permission, upload failure). Meeting the bar is *proven* — not asserted — by
//! the differential-testing oracle that diffs this pass against `tailslide`.

use core::ops::Range;
use std::collections::HashMap;
use std::collections::HashSet;

use crate::ast::{Block, EventHandler, Expr, Script, StateDef, StateName, Stmt, TypeName};
use crate::scope::{
    self, Body, Declaration, DeclarationKind, Reference, Scope, Site, Symbol, Visitor,
};
use crate::syntax::{LslEvent, LslSyntax};
use crate::types;

/// How seriously to take a [`Diagnostic`]: a definite compile error the grid
/// would reject, or a warning about dubious-but-legal code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Severity {
    /// The grid's front-end would reject this — a definite compile failure.
    Error,
    /// Legal, but very likely a mistake (dead code, a value function that can
    /// fall off its end). The pass never claims the grid rejects it.
    Warning,
}

/// The machine-readable kind of a [`Diagnostic`], carrying the identifiers,
/// types and counts a richer renderer (spans, carets, "did you mean…?") needs
/// without re-deriving them from the message text.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum DiagnosticKind {
    /// A call to a name that is neither a user function nor a library function.
    UndefinedFunction {
        /// The called name.
        name: String,
    },
    /// A reference to a variable that resolves to no local, parameter, global
    /// or library constant.
    UndefinedVariable {
        /// The referenced name.
        name: String,
    },
    /// A `state name;` whose target is not a defined state.
    UndefinedState {
        /// The target state name.
        name: String,
    },
    /// A `jump label;` whose target label is not defined in the same function or
    /// event handler.
    UndefinedLabel {
        /// The target label name.
        name: String,
    },
    /// An event handler whose name the grid's event table does not know.
    UnknownEvent {
        /// The handler name.
        name: String,
    },
    /// A script with states but no `default` state (LSL requires one).
    MissingDefaultState,
    /// A state no reachable `state name;` can ever transition to (dead code).
    UnreachableState {
        /// The unreachable state's name.
        name: String,
    },
    /// A call with the wrong number of arguments for its (user or library)
    /// signature. LSL has no overloading, defaults or varargs, so this is exact.
    WrongArgCount {
        /// The called name.
        callee: String,
        /// The number of arguments the signature declares.
        expected: usize,
        /// The number of arguments passed.
        found: usize,
    },
    /// An argument whose type is incompatible with the parameter it fills,
    /// accounting for LSL's implicit conversions (`integer`→`float`,
    /// `string`↔`key`).
    ArgTypeMismatch {
        /// The called name.
        callee: String,
        /// The zero-based argument position.
        index: usize,
        /// The type the parameter declares.
        expected: TypeName,
        /// The type the argument evaluates to.
        found: TypeName,
    },
    /// An event handler declared with the wrong number of parameters for its
    /// grid signature.
    WrongEventArgCount {
        /// The event name.
        event: String,
        /// The number of parameters the grid signature declares.
        expected: usize,
        /// The number of parameters declared.
        found: usize,
    },
    /// An event-handler parameter whose declared type does not match the grid's
    /// event signature (event parameters require an exact type, no implicit
    /// conversion).
    EventArgTypeMismatch {
        /// The event name.
        event: String,
        /// The zero-based parameter position.
        index: usize,
        /// The type the grid signature declares.
        expected: TypeName,
        /// The type the handler declared.
        found: TypeName,
    },
    /// A `return value;` inside a `void` function or an event handler, neither
    /// of which yields a value.
    ReturnValueInVoid,
    /// A bare `return;` inside a function declared with a return type.
    MissingReturnValue {
        /// The return type the function declares.
        expected: TypeName,
    },
    /// A returned expression whose type is incompatible with the function's
    /// declared return type.
    ReturnTypeMismatch {
        /// The declared return type.
        expected: TypeName,
        /// The returned expression's type.
        found: TypeName,
    },
    /// A value function whose body can reach its end without returning a value
    /// on every path (a warning — see the module's no-false-positive note).
    MissingReturn {
        /// The function name.
        function: String,
        /// The return type it fails to always produce.
        expected: TypeName,
    },
    /// A second function defined with a name already taken by another function.
    DuplicateFunction {
        /// The repeated name.
        name: String,
    },
    /// A second global variable declared with an already-used name.
    DuplicateGlobal {
        /// The repeated name.
        name: String,
    },
    /// A second `state` block with an already-used name.
    DuplicateState {
        /// The repeated name.
        name: String,
    },
    /// Two parameters of one function or event handler sharing a name.
    DuplicateParam {
        /// The repeated name.
        name: String,
    },
    /// Two handlers for the same event within one state.
    DuplicateEvent {
        /// The repeated event name.
        name: String,
    },
    /// A local variable redeclared in the same block scope.
    DuplicateLocal {
        /// The repeated name.
        name: String,
    },
    /// Two jump labels with the same name in one function or event handler. A
    /// warning: the grid compiles it, and a `jump` then silently lands on
    /// whichever of the two its compiler picks.
    DuplicateLabel {
        /// The repeated label name.
        name: String,
    },
    /// An assignment whose target is a read-only library constant.
    AssignToConstant {
        /// The constant's name.
        name: String,
    },
}

impl DiagnosticKind {
    /// The severity this kind carries. Everything the grid's front-end would
    /// reject is an [`Severity::Error`]; the "legal but suspicious" kinds
    /// ([`Self::MissingReturn`], [`Self::UnreachableState`],
    /// [`Self::DuplicateLabel`]) are [`Severity::Warning`].
    #[must_use]
    pub const fn severity(&self) -> Severity {
        match self {
            Self::MissingReturn { .. }
            | Self::UnreachableState { .. }
            | Self::DuplicateLabel { .. } => Severity::Warning,
            _ => Severity::Error,
        }
    }

    /// A default human-readable message. A richer renderer (the diagnostics
    /// task) may re-render from the structured fields instead; this is the
    /// plain fallback and what the unit tests read.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::UndefinedFunction { name } => {
                format!("call to undefined function `{name}`")
            }
            Self::UndefinedVariable { name } => format!("undefined variable `{name}`"),
            Self::UndefinedState { name } => format!("undefined state `{name}`"),
            Self::UndefinedLabel { name } => format!("undefined label `{name}`"),
            Self::UnknownEvent { name } => format!("unknown event handler `{name}`"),
            Self::MissingDefaultState => "script has no `default` state".to_owned(),
            Self::UnreachableState { name } => format!("state `{name}` is never reached"),
            Self::WrongArgCount {
                callee,
                expected,
                found,
            } => format!("`{callee}` takes {expected} argument(s) but {found} were supplied"),
            Self::ArgTypeMismatch {
                callee,
                index,
                expected,
                found,
            } => format!(
                "argument {} of `{callee}` expects `{}`, got `{}`",
                index.saturating_add(1),
                expected.keyword(),
                found.keyword()
            ),
            Self::WrongEventArgCount {
                event,
                expected,
                found,
            } => format!("event `{event}` takes {expected} parameter(s) but {found} were declared"),
            Self::EventArgTypeMismatch {
                event,
                index,
                expected,
                found,
            } => format!(
                "parameter {} of event `{event}` must be `{}`, not `{}`",
                index.saturating_add(1),
                expected.keyword(),
                found.keyword()
            ),
            Self::ReturnValueInVoid => {
                "returning a value from a function or event that yields none".to_owned()
            }
            Self::MissingReturnValue { expected } => {
                format!(
                    "`return;` in a function that must return `{}`",
                    expected.keyword()
                )
            }
            Self::ReturnTypeMismatch { expected, found } => format!(
                "returning `{}` from a function declared to return `{}`",
                found.keyword(),
                expected.keyword()
            ),
            Self::MissingReturn { function, expected } => format!(
                "function `{function}` may reach its end without returning `{}`",
                expected.keyword()
            ),
            Self::DuplicateFunction { name } => format!("function `{name}` is already defined"),
            Self::DuplicateGlobal { name } => {
                format!("global variable `{name}` is already defined")
            }
            Self::DuplicateState { name } => format!("state `{name}` is already defined"),
            Self::DuplicateParam { name } => format!("parameter `{name}` is already declared"),
            Self::DuplicateEvent { name } => {
                format!("event `{name}` is already handled in this state")
            }
            Self::DuplicateLocal { name } => {
                format!("variable `{name}` is already declared in this scope")
            }
            Self::DuplicateLabel { name } => format!("label `{name}` is already defined"),
            Self::AssignToConstant { name } => {
                format!("cannot assign to the constant `{name}`")
            }
        }
    }
}

/// One semantic finding: its severity, a human-readable message, the machine
/// readable [`DiagnosticKind`], and the byte span it points at.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Diagnostic {
    /// How seriously to take the finding.
    pub severity: Severity,
    /// The default human-readable message (`kind.message()`).
    pub message: String,
    /// The structured kind, for a richer renderer.
    pub kind: DiagnosticKind,
    /// The byte range in the source the finding points at.
    pub span: Range<usize>,
}

/// Run the semantic pass over `script`, checking it against the grid library
/// `syntax`, and return the findings sorted by source position.
///
/// Total and side-effect-free: it never panics and never touches the grid. Pass
/// the [`LslSyntax`] the grid served for the region the script will run on; an
/// empty table (not yet fetched) suppresses the checks that would otherwise
/// false-positive on library symbols (see the module note).
#[must_use]
pub fn analyze(script: &Script, syntax: &LslSyntax) -> Vec<Diagnostic> {
    let mut analyzer = Analyzer {
        current_ret: None,
        control_depth: 0,
        seen_events: HashSet::new(),
        diagnostics: Vec::new(),
    };
    let scope = scope::walk(script, syntax, &mut analyzer);
    analyzer.check_state_reachability(script, &scope);
    analyzer.diagnostics.sort_by(|a, b| {
        a.span
            .start
            .cmp(&b.span.start)
            .then_with(|| a.span.end.cmp(&b.span.end))
    });
    analyzer.diagnostics
}

/// The semantic pass's own state, as a [`Visitor`] of the scope walk: the
/// return-type context of the body being walked and the accumulating
/// diagnostics. Which declaration a name refers to is the walk's business.
struct Analyzer {
    /// The declared return type of the function currently being walked, or
    /// [`None`] inside a `void` function or an event handler.
    current_ret: Option<TypeName>,
    /// How many `if` statements and loops enclose the statement being walked
    /// — a `return` of a void call is legal only when nested in one.
    control_depth: u32,
    /// The events handled so far in the state being walked, to report a
    /// second handler for one.
    seen_events: HashSet<String>,
    /// The accumulating findings.
    diagnostics: Vec<Diagnostic>,
}

impl<'a> Visitor<'a> for Analyzer {
    /// Report a redeclaration within its namespace and scope.
    fn declaration(&mut self, _scope: &Scope<'a>, declaration: Declaration<'a>) {
        if declaration.previous.is_none() {
            return;
        }
        let name = declaration.name.to_owned();
        let kind = match declaration.kind {
            DeclarationKind::Function(_) => DiagnosticKind::DuplicateFunction { name },
            DeclarationKind::Global(_) => DiagnosticKind::DuplicateGlobal { name },
            DeclarationKind::State(_) => DiagnosticKind::DuplicateState { name },
            DeclarationKind::Param(_) => DiagnosticKind::DuplicateParam { name },
            DeclarationKind::Local(_) => DiagnosticKind::DuplicateLocal { name },
            DeclarationKind::Label => DiagnosticKind::DuplicateLabel { name },
        };
        self.report(kind, declaration.span);
    }

    /// Report a name that resolves to nothing, and check a call or an event
    /// handler against the signature its name resolves to.
    fn reference(&mut self, scope: &Scope<'a>, reference: Reference<'a>) {
        let syntax = scope.syntax();
        match (reference.site, reference.symbol) {
            // A bare function name used as a value is the grid's error to
            // report, not ours; and without the constant table every `PI`
            // would read as undefined.
            (Site::Value, None) => {
                if scope.callee(reference.name).is_none() && !syntax.constants.is_empty() {
                    self.report(
                        DiagnosticKind::UndefinedVariable {
                            name: reference.name.to_owned(),
                        },
                        reference.span,
                    );
                }
            }
            (Site::Call { args, span }, Some(Symbol::Function(func))) => {
                let expected: Vec<Option<TypeName>> = func
                    .params
                    .iter()
                    .map(|param| Some(param.ty.kind))
                    .collect();
                self.check_args(scope, reference.name, &expected, args, span.clone());
            }
            (Site::Call { args, span }, Some(Symbol::LibraryFunction(func))) => {
                let expected: Vec<Option<TypeName>> =
                    func.arguments.iter().map(|arg| arg.arg_type).collect();
                self.check_args(scope, reference.name, &expected, args, span.clone());
            }
            (Site::Call { .. }, None) => {
                if !syntax.functions.is_empty() {
                    self.report(
                        DiagnosticKind::UndefinedFunction {
                            name: reference.name.to_owned(),
                        },
                        reference.span,
                    );
                }
            }
            (Site::Jump, None) => self.report(
                DiagnosticKind::UndefinedLabel {
                    name: reference.name.to_owned(),
                },
                reference.span,
            ),
            // `state default;` with no `default` state is reported once, as
            // the missing default state.
            (Site::StateChange(StateName::Named(id)), None) => self.report(
                DiagnosticKind::UndefinedState {
                    name: id.name.clone(),
                },
                id.span.clone(),
            ),
            (Site::EventHandler(handler), event) => {
                if !self.seen_events.insert(reference.name.to_owned()) {
                    self.report(
                        DiagnosticKind::DuplicateEvent {
                            name: reference.name.to_owned(),
                        },
                        reference.span.clone(),
                    );
                }
                match event {
                    Some(Symbol::Event(event)) => self.check_event_signature(handler, event),
                    // An unknown-event report needs a table that lists the
                    // events.
                    _ => {
                        if !syntax.events.is_empty() {
                            self.report(
                                DiagnosticKind::UnknownEvent {
                                    name: reference.name.to_owned(),
                                },
                                reference.span,
                            );
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Start a fresh set of handled events.
    fn enter_state(&mut self, _scope: &Scope<'a>, _state: &'a StateDef) {
        self.seen_events.clear();
    }

    /// Set the return context: a function's declared type, or none for an
    /// event handler (an event yields no value).
    fn enter_body(&mut self, _scope: &Scope<'a>, body: Body<'a>) {
        self.current_ret = match body {
            Body::Function(func) => func.ret.as_ref().map(|ty| ty.kind),
            Body::Event(_) => None,
        };
        self.control_depth = 0;
    }

    /// Warn when a value function can fall off its end.
    fn leave_body(&mut self, _scope: &Scope<'a>, body: Body<'a>) {
        if let Body::Function(func) = body
            && let Some(ret) = self.current_ret
            && !block_diverges(&func.body)
        {
            self.report(
                DiagnosticKind::MissingReturn {
                    function: func.name.name.clone(),
                    expected: ret,
                },
                func.name.span.clone(),
            );
        }
        self.current_ret = None;
    }

    /// Check a `return`, and count the `if` statements and loops the
    /// statements inside one are nested in.
    fn enter_stmt(&mut self, scope: &Scope<'a>, stmt: &'a Stmt) {
        match stmt {
            Stmt::Return { value, span } => self.check_return(scope, value.as_ref(), span.clone()),
            Stmt::If { .. } | Stmt::While { .. } | Stmt::DoWhile { .. } | Stmt::For { .. } => {
                self.control_depth = self.control_depth.saturating_add(1);
            }
            _ => {}
        }
    }

    /// Leave an `if` statement or loop.
    fn leave_stmt(&mut self, _scope: &Scope<'a>, stmt: &'a Stmt) {
        if matches!(
            stmt,
            Stmt::If { .. } | Stmt::While { .. } | Stmt::DoWhile { .. } | Stmt::For { .. }
        ) {
            self.control_depth = self.control_depth.saturating_sub(1);
        }
    }

    /// Report an assignment to a name that is only a library constant (a local
    /// or global of the same name would shadow it and make the assignment
    /// legal).
    fn expr(&mut self, scope: &Scope<'a>, expr: &'a Expr) {
        if let Expr::Assign { target, .. } = expr
            && let Expr::Variable(id) = target.as_ref()
            && matches!(scope.value(&id.name), Some(Symbol::LibraryConstant(_)))
        {
            self.report(
                DiagnosticKind::AssignToConstant {
                    name: id.name.clone(),
                },
                id.span.clone(),
            );
        }
    }
}

impl Analyzer {
    /// Check an event handler's declared parameters against the grid's
    /// signature for its event.
    fn check_event_signature(&mut self, handler: &EventHandler, event: &LslEvent) {
        let name = handler.name.name.as_str();
        if handler.params.len() != event.arguments.len() {
            self.report(
                DiagnosticKind::WrongEventArgCount {
                    event: name.to_owned(),
                    expected: event.arguments.len(),
                    found: handler.params.len(),
                },
                handler.name.span.clone(),
            );
            return;
        }
        for (index, (param, arg)) in handler.params.iter().zip(&event.arguments).enumerate() {
            if let Some(expected) = arg.arg_type
                && param.ty.kind != expected
            {
                self.report(
                    DiagnosticKind::EventArgTypeMismatch {
                        event: name.to_owned(),
                        index,
                        expected,
                        found: param.ty.kind,
                    },
                    param.ty.span.clone(),
                );
            }
        }
    }

    /// Check a `return` against the current return context: a value where none
    /// is wanted, a bare `return;` where a value is required, or a returned
    /// expression whose type is incompatible with the declared return type.
    ///
    /// Returning a *void call* from a void function or an event handler is
    /// legal when the `return` is nested in an `if` or a loop (tailslide's
    /// `void_return.lsl`), so nested, only a return whose value type is known
    /// is reported.
    fn check_return(&mut self, scope: &Scope<'_>, value: Option<&Expr>, span: Range<usize>) {
        match (self.current_ret, value) {
            (None, Some(expr)) => {
                if self.control_depth == 0 || expr_type(scope, expr).is_some() {
                    self.report(DiagnosticKind::ReturnValueInVoid, span);
                }
            }
            (Some(expected), None) => {
                self.report(DiagnosticKind::MissingReturnValue { expected }, span);
            }
            (Some(expected), Some(expr)) => {
                if let Some(found) = expr_type(scope, expr)
                    && !types::implicitly_converts(found, expected)
                {
                    self.report(
                        DiagnosticKind::ReturnTypeMismatch { expected, found },
                        expr.span(),
                    );
                }
            }
            (None, None) => {}
        }
    }

    /// Check `args` against a resolved parameter-type list: arity first, then —
    /// only when the arity matches — each argument's inferred type against its
    /// parameter, skipping any argument or parameter whose type is unknown.
    fn check_args(
        &mut self,
        scope: &Scope<'_>,
        callee: &str,
        expected: &[Option<TypeName>],
        args: &[Expr],
        span: Range<usize>,
    ) {
        if args.len() != expected.len() {
            self.report(
                DiagnosticKind::WrongArgCount {
                    callee: callee.to_owned(),
                    expected: expected.len(),
                    found: args.len(),
                },
                span,
            );
            return;
        }
        for (index, (arg, expected_ty)) in args.iter().zip(expected).enumerate() {
            let (Some(expected_ty), Some(found)) = (*expected_ty, expr_type(scope, arg)) else {
                continue;
            };
            if !types::implicitly_converts(found, expected_ty) {
                self.report(
                    DiagnosticKind::ArgTypeMismatch {
                        callee: callee.to_owned(),
                        index,
                        expected: expected_ty,
                        found,
                    },
                    arg.span(),
                );
            }
        }
    }

    /// After the walk, warn on any state no reachable `state name;` can
    /// transition to (BFS from `default`), and error if a script with states
    /// lacks a `default`.
    fn check_state_reachability(&mut self, script: &Script, scope: &Scope<'_>) {
        if script.states.is_empty() {
            return;
        }
        if scope.state("default").is_none() {
            self.report(
                DiagnosticKind::MissingDefaultState,
                script.span.start..script.span.start,
            );
            return;
        }
        // Adjacency: each state to the set of states it can switch to.
        let mut edges: HashMap<String, HashSet<String>> = HashMap::new();
        for state in &script.states {
            let mut targets = HashSet::new();
            for handler in &state.events {
                collect_state_targets(&handler.body, &mut targets);
            }
            let _prev = edges.insert(state.name.name().to_owned(), targets);
        }
        let mut reachable: HashSet<String> = HashSet::new();
        let mut worklist: Vec<String> = vec!["default".to_owned()];
        while let Some(state) = worklist.pop() {
            if !reachable.insert(state.clone()) {
                continue;
            }
            if let Some(targets) = edges.get(&state) {
                for target in targets {
                    // Only follow edges to states that actually exist; a
                    // `state name;` to an undefined state is reported
                    // separately and contributes no reachability.
                    if scope.state(target).is_some() {
                        worklist.push(target.clone());
                    }
                }
            }
        }
        for state in &script.states {
            let name = state.name.name();
            if !reachable.contains(name) {
                self.report(
                    DiagnosticKind::UnreachableState {
                        name: name.to_owned(),
                    },
                    state.name.span(),
                );
            }
        }
    }

    /// Record a finding, deriving its severity and message from the kind.
    fn report(&mut self, kind: DiagnosticKind, span: Range<usize>) {
        self.diagnostics.push(Diagnostic {
            severity: kind.severity(),
            message: kind.message(),
            kind,
            span,
        });
    }
}

/// The type an expression evaluates to under the bindings of `scope`, or
/// [`None`] when it cannot be pinned down confidently. Unknown is the safe
/// answer: a caller skips the check rather than guessing, so this never
/// manufactures a false type error.
fn expr_type(scope: &Scope<'_>, expr: &Expr) -> Option<TypeName> {
    match expr {
        Expr::Integer { .. } => Some(TypeName::Integer),
        // A float literal and a vector/rotation component (`v.x`, always a
        // float) share the same inferred type.
        Expr::Float { .. } | Expr::Member { .. } => Some(TypeName::Float),
        Expr::Str { .. } => Some(TypeName::String),
        Expr::List { .. } => Some(TypeName::List),
        Expr::Vector { .. } => Some(TypeName::Vector),
        Expr::Rotation { .. } => Some(TypeName::Rotation),
        Expr::Cast { ty, .. } => Some(ty.kind),
        Expr::Paren { inner, .. } => expr_type(scope, inner),
        Expr::Variable(id) => scope.value(&id.name).and_then(|symbol| symbol.value_type()),
        // A `void` function, or one that is unknown, has no type.
        Expr::Call { callee, .. } => match scope.callee(&callee.name) {
            Some(Symbol::Function(func)) => func.ret.as_ref().map(|ty| ty.kind),
            Some(Symbol::LibraryFunction(func)) => func.return_type,
            _ => None,
        },
        Expr::Assign { target, .. } => expr_type(scope, target),
        // `!x` is always an integer; other prefixes and both postfixes keep
        // the operand's type (`-v` is a vector, `++i` an integer).
        Expr::Prefix { op, operand, .. } => match op {
            crate::ast::PrefixOp::Not => Some(TypeName::Integer),
            _ => expr_type(scope, operand),
        },
        Expr::Postfix { operand, .. } => expr_type(scope, operand),
        // With both operand types known the compile-time table answers
        // (`None` for a combination the compiler rejects). With either
        // unknown, only the operators whose result type is fixed regardless
        // of operand types are inferred; arithmetic (`+ - * / %`) is
        // operand-polymorphic (`vector * vector` is a float), so it stays
        // unknown rather than risk a wrong guess.
        Expr::Binary { op, lhs, rhs, .. } => match (expr_type(scope, lhs), expr_type(scope, rhs)) {
            (Some(left), Some(right)) => types::binary_result(*op, left, right),
            _ => binary_result_type(*op),
        },
        // The grid's compiler types `print(x)` inconsistently (as a string
        // in some positions, with nothing on the stack), so it stays
        // unknown rather than feed a type check.
        Expr::Print { .. } | Expr::Error(_) => None,
    }
}

/// The result type of a binary operator whose result type is *fixed*
/// independent of its operands (comparisons, logical and bitwise/shift ops,
/// which all yield `integer`), or [`None`] for the operand-polymorphic
/// arithmetic operators.
const fn binary_result_type(op: crate::ast::BinaryOp) -> Option<TypeName> {
    use crate::ast::BinaryOp;
    match op {
        BinaryOp::Eq
        | BinaryOp::Ne
        | BinaryOp::Lt
        | BinaryOp::Le
        | BinaryOp::Gt
        | BinaryOp::Ge
        | BinaryOp::And
        | BinaryOp::Or
        | BinaryOp::Shl
        | BinaryOp::Shr
        | BinaryOp::BitAnd
        | BinaryOp::BitOr
        | BinaryOp::BitXor => Some(TypeName::Integer),
        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => None,
    }
}

/// Collect the target state names of every `state name;` reachable in a body
/// (used to build the state-reachability graph).
fn collect_state_targets(block: &Block, out: &mut HashSet<String>) {
    for stmt in &block.statements {
        collect_state_targets_stmt(stmt, out);
    }
}

/// Insert the state-change targets of one statement (and its nested statements).
fn collect_state_targets_stmt(stmt: &Stmt, out: &mut HashSet<String>) {
    match stmt {
        Stmt::StateChange { target, .. } => {
            let _present = out.insert(target.name().to_owned());
        }
        Stmt::Block(block) => collect_state_targets(block, out),
        Stmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            collect_state_targets_stmt(then_branch, out);
            if let Some(else_branch) = else_branch {
                collect_state_targets_stmt(else_branch, out);
            }
        }
        Stmt::While { body, .. } | Stmt::DoWhile { body, .. } | Stmt::For { body, .. } => {
            collect_state_targets_stmt(body, out);
        }
        Stmt::Empty(_)
        | Stmt::Error(_)
        | Stmt::Local { .. }
        | Stmt::Expr { .. }
        | Stmt::Return { .. }
        | Stmt::Jump { .. }
        | Stmt::Label { .. } => {}
    }
}

/// Whether a block *always* diverges before its end — every path leaves through
/// a `return`, a `state` change, an unconditional `jump`, or an infinite loop.
/// The first statement that always diverges makes the rest of the block
/// unreachable, so the block diverges. Used only for the missing-return warning,
/// where a *false* "diverges" merely suppresses the warning (conservative).
fn block_diverges(block: &Block) -> bool {
    block.statements.iter().any(stmt_diverges)
}

/// Whether one statement always diverges (never falls through to the statement
/// after it). Conservative on the side of "diverges" — a `jump` or `state`
/// change is treated as diverging so the missing-return warning never fires on
/// code that in fact never falls off the end.
fn stmt_diverges(stmt: &Stmt) -> bool {
    match stmt {
        // A return leaves the function; a state change and an unconditional
        // jump divert control away and are treated as diverging so we never
        // warn on a function that ends in one.
        Stmt::Return { .. } | Stmt::StateChange { .. } | Stmt::Jump { .. } => true,
        Stmt::Block(block) => block_diverges(block),
        // An `if` diverges only when it has an `else` and *both* arms diverge.
        Stmt::If {
            then_branch,
            else_branch: Some(else_branch),
            ..
        } => stmt_diverges(then_branch) && stmt_diverges(else_branch),
        // A loop with a constant-true condition and no way to fall out (LSL has
        // no `break`) never reaches its end. `do` also diverges if its body
        // does (the body always runs at least once).
        Stmt::While { cond, .. } => cond_is_true(cond),
        Stmt::DoWhile { body, cond, .. } => stmt_diverges(body) || cond_is_true(cond),
        Stmt::For { cond, .. } => cond.as_ref().is_none_or(cond_is_true),
        // An `if` without an `else`, and every non-control-flow statement, can
        // fall through to the next statement.
        Stmt::If {
            else_branch: None, ..
        }
        | Stmt::Empty(_)
        | Stmt::Error(_)
        | Stmt::Local { .. }
        | Stmt::Expr { .. }
        | Stmt::Label { .. } => false,
    }
}

/// Whether a loop condition is a compile-time constant truth — a non-zero
/// integer literal or the universal `TRUE` constant (always `1`), through any
/// parentheses. Anything else is treated as possibly-false so a loop over it can
/// fall through.
fn cond_is_true(cond: &Expr) -> bool {
    match cond {
        Expr::Integer { raw, .. } => parse_int_literal(raw).is_some_and(|value| value != 0),
        Expr::Variable(id) => id.name == "TRUE",
        Expr::Paren { inner, .. } => cond_is_true(inner),
        _ => false,
    }
}

/// Parse an LSL integer literal's raw text (decimal or `0x`/`0X` hexadecimal)
/// into a value, or [`None`] if it does not parse.
fn parse_int_literal(raw: &str) -> Option<i64> {
    if let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
        i64::from_str_radix(hex, 16).ok()
    } else {
        raw.parse().ok()
    }
}
