//! **Scope-aware symbol resolution** over a parsed LSL script — the one pass
//! that backs go-to-definition, find-references, rename and document highlight,
//! and feeds hover and the deprecated/god-mode lints.
//!
//! Every navigation request reduces to the same question: *which binding does
//! the identifier under the cursor refer to, and where else is that binding
//! mentioned?* Answering it needs LSL's scope rules, not plain text matching —
//! a local `x` shadows a global `x`, two functions may each have their own
//! parameter `n`, and a `jump` resolves to a label in its own function only.
//! [`resolve`] is a visitor of `sl_lsl::scope::walk`, the same walk the semantic
//! pass reads, so the two cannot disagree on what a name refers to. It emits one
//! [`Occurrence`] per identifier mention, each already resolved to the
//! [`Binding`] it names.
//!
//! With that occurrence list the four navigation requests are trivial and
//! *consistent* — they all read the same resolution, so a rename touches exactly
//! the spans find-references reports and go-to-definition lands on:
//!
//! - **definition** — the [`Binding::User`] declaration span of the occurrence
//!   at the cursor;
//! - **references** — every occurrence sharing that binding
//!   ([`references_of`]);
//! - **rename** — the same set, refused for a [`Binding::Library`] symbol the
//!   editor cannot rewrite;
//! - **highlight** — the references restricted to the one document.
//!
//! A [`Binding::Library`] occurrence (an `ll*` call, a `PI`, a `touch_start`
//! handler) has no editable definition but still groups by name, so
//! find-references over `llSay` or `state_entry` works even though rename does
//! not. An identifier that resolves to nothing (an undefined name, which the
//! semantic pass reports as an error) contributes no occurrence: there is
//! nothing to navigate to.

use core::ops::Range;

use sl_lsl::LslSyntax;
use sl_lsl::ast::{Script, TypeName};
use sl_lsl::scope::{self, Declaration, DeclarationKind, Reference, Scope, Symbol, Visitor};

/// The namespace a resolved identifier lives in — what *kind* of thing the name
/// refers to, which chooses the LSP symbol icon and gates a few behaviours (only
/// a value-shaped binding is a rename candidate the same way, an event name is
/// never renameable).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolClass {
    /// A variable, parameter or global — a value binding.
    Variable,
    /// A function — a user function or a library `ll*`/`os*` call.
    Function,
    /// A state (`default` or a named `state`).
    State,
    /// A jump label (`@label` / `jump label`).
    Label,
    /// An event handler name (`state_entry`, `touch_start`, …).
    Event,
    /// A library constant (`TRUE`, `PI`, `AGENT`, …).
    Constant,
}

/// What an [`Occurrence`] resolves to: a user declaration in this document (with
/// an editable definition span) or a grid library symbol (no local definition,
/// not renameable).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Binding {
    /// A user-defined symbol, identified by the byte span of its declaring
    /// *name* — unique per declaration and shared by every occurrence that
    /// resolves to it, so it is the binding's identity for grouping references.
    User {
        /// The byte span of the declaration's name.
        decl: Range<usize>,
    },
    /// A grid library symbol (function, constant, event). Grouped by name for
    /// find-references; refused for rename.
    Library,
}

/// One resolved mention of an identifier in the source: its byte span, its name,
/// what namespace it is in, the binding it resolves to, and — on a *declaration*
/// occurrence only — a one-line detail string (a variable's type, a function's
/// signature) hover reuses so it need not re-walk the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    /// The byte span of the identifier token this occurrence covers.
    pub span: Range<usize>,
    /// The identifier text.
    pub name: String,
    /// The namespace the name resolves in.
    pub class: SymbolClass,
    /// The binding the name resolves to.
    pub binding: Binding,
    /// A one-line detail (type or signature) for a user declaration occurrence;
    /// [`None`] on a use-site and on library occurrences.
    pub detail: Option<String>,
}

impl Occurrence {
    /// Whether this occurrence is the *declaration* of its binding — a
    /// [`Binding::User`] whose declaration span is this occurrence's own span.
    #[must_use]
    pub fn is_declaration(&self) -> bool {
        matches!(&self.binding, Binding::User { decl } if *decl == self.span)
    }
}

/// Resolve every identifier mention in `script` against the grid library
/// `syntax`, returning the occurrences: the file-scoped declarations first,
/// then the rest in source order. Total and
/// side-effect-free — the single pass all navigation requests read.
#[must_use]
pub fn resolve(script: &Script, syntax: &LslSyntax) -> Vec<Occurrence> {
    let mut collector = Collector {
        occurrences: Vec::new(),
    };
    let _file_scope = scope::walk(script, syntax, &mut collector);
    collector.occurrences
}

/// The occurrence whose span contains `offset`, if any — the identifier under
/// the cursor. Spans do not overlap, so at most one matches; a cursor just past
/// an identifier's last byte (`offset == span.end`) counts as on it, the usual
/// editor convention for a click at a word's trailing edge.
#[must_use]
pub fn occurrence_at(occurrences: &[Occurrence], offset: usize) -> Option<&Occurrence> {
    occurrences
        .iter()
        .find(|occ| occ.span.start <= offset && offset <= occ.span.end)
}

/// The declaration occurrence of `target`'s binding — the one whose span is the
/// binding's declaration — or [`None`] for a [`Binding::Library`] symbol (which
/// has no editable definition in the document). Used by go-to-definition and to
/// recover a use-site's hover detail.
#[must_use]
pub fn declaration_of<'a>(
    occurrences: &'a [Occurrence],
    target: &Occurrence,
) -> Option<&'a Occurrence> {
    match &target.binding {
        Binding::User { decl } => occurrences
            .iter()
            .find(|occ| occ.is_declaration() && occ.span == *decl),
        Binding::Library => None,
    }
}

/// Every occurrence that shares `target`'s binding: for a [`Binding::User`] the
/// occurrences with the same declaration span; for a [`Binding::Library`] the
/// occurrences of the same name and class (a library name is unique within its
/// namespace, so name-plus-class identifies it).
#[must_use]
pub fn references_of<'a>(
    occurrences: &'a [Occurrence],
    target: &Occurrence,
) -> Vec<&'a Occurrence> {
    occurrences
        .iter()
        .filter(|occ| match (&occ.binding, &target.binding) {
            (Binding::User { decl: a }, Binding::User { decl: b }) => a == b,
            (Binding::Library, Binding::Library) => {
                occ.name == target.name && occ.class == target.class
            }
            _ => false,
        })
        .collect()
}

/// Collects the [`Occurrence`]s of the scope walk: one per declaration, and
/// one per reference that resolves to something.
struct Collector {
    /// The occurrences collected so far, in walk order.
    occurrences: Vec<Occurrence>,
}

impl<'a> Visitor<'a> for Collector {
    /// A declaration is its own binding — a redeclaration too, which nothing
    /// can refer to — and carries the detail hover shows.
    fn declaration(&mut self, _scope: &Scope<'a>, declaration: Declaration<'a>) {
        let name = declaration.name;
        let (class, detail) = match declaration.kind {
            DeclarationKind::Function(func) => (SymbolClass::Function, Some(func.signature())),
            DeclarationKind::Global(var) => (
                SymbolClass::Variable,
                Some(variable_detail(var.ty.kind, name)),
            ),
            DeclarationKind::Param(param) => (
                SymbolClass::Variable,
                Some(variable_detail(param.ty.kind, name)),
            ),
            DeclarationKind::Local(ty) => {
                (SymbolClass::Variable, Some(variable_detail(ty.kind, name)))
            }
            DeclarationKind::State(_) => (SymbolClass::State, None),
            DeclarationKind::Label => (SymbolClass::Label, None),
        };
        self.occurrences.push(Occurrence {
            span: declaration.span.clone(),
            name: name.to_owned(),
            class,
            binding: Binding::User {
                decl: declaration.span,
            },
            detail,
        });
    }

    /// A reference that resolves becomes an occurrence of what it names; one
    /// that resolves to nothing has nothing to navigate to.
    fn reference(&mut self, _scope: &Scope<'a>, reference: Reference<'a>) {
        let Some(symbol) = reference.symbol else {
            return;
        };
        let class = match symbol {
            Symbol::Function(_) | Symbol::LibraryFunction(_) => SymbolClass::Function,
            Symbol::Global(_) | Symbol::Param(_) | Symbol::Local { .. } => SymbolClass::Variable,
            Symbol::State(_) => SymbolClass::State,
            Symbol::Label(_) => SymbolClass::Label,
            Symbol::LibraryConstant(_) => SymbolClass::Constant,
            Symbol::Event(_) => SymbolClass::Event,
        };
        let binding = match symbol.declaration() {
            Some(decl) => Binding::User { decl },
            None => Binding::Library,
        };
        self.occurrences.push(Occurrence {
            span: reference.span,
            name: reference.name.to_owned(),
            class,
            binding,
            detail: None,
        });
    }
}

/// The one-line detail for a variable/parameter/local: `type name`.
#[must_use]
fn variable_detail(ty: TypeName, name: &str) -> String {
    format!("{} {name}", ty.keyword())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{Binding, Occurrence, SymbolClass, occurrence_at, references_of, resolve};
    use sl_lsl::ast::TypeName;
    use sl_lsl::{DiagnosticKind, LslConstant, LslEvent, LslFunction, LslSyntax, analyze, parse};

    /// A small library table: `llSay`, the constant `PI`, and the `state_entry`
    /// / `touch_start` events, enough to resolve library mentions in the tests.
    fn library() -> LslSyntax {
        let mut syntax = LslSyntax::default();
        let _prev = syntax
            .functions
            .insert("llSay".to_owned(), LslFunction::default());
        let _prev = syntax.constants.insert(
            "PI".to_owned(),
            LslConstant {
                constant_type: Some(TypeName::Float),
                value: Some("3.14159".to_owned()),
                ..LslConstant::default()
            },
        );
        let _prev = syntax
            .events
            .insert("state_entry".to_owned(), LslEvent::default());
        let _prev = syntax
            .events
            .insert("touch_start".to_owned(), LslEvent::default());
        syntax
    }

    /// Resolve `source` against the test library and return the occurrence at
    /// `offset`, surfacing a miss as an `Err` (the workspace denies `unwrap`).
    fn occurrence_at_offset(
        occurrences: &[Occurrence],
        offset: usize,
    ) -> Result<&Occurrence, String> {
        occurrence_at(occurrences, offset).ok_or_else(|| format!("no occurrence at byte {offset}"))
    }

    /// A local shadows a global of the same name: a use inside the function
    /// resolves to the local, and find-references does not cross into the global.
    #[test]
    fn local_shadows_global() -> Result<(), String> {
        let source = "integer x;\ninteger f()\n{\ninteger x = 1;\nreturn x;\n}\n";
        let occ = resolve(&parse(source).script, &library());
        // The `x` in `return x;` is the last occurrence.
        let use_offset = source.rfind('x').ok_or("no `x`")?;
        let target = occurrence_at_offset(&occ, use_offset)?;
        assert_eq!(target.class, SymbolClass::Variable);
        // Its binding is the local `x` (declared on line 4), not the global.
        let refs = references_of(&occ, target);
        // Two occurrences: the local declaration and the `return x` use.
        assert_eq!(refs.len(), 2);
        let body_start = source.find("integer x = 1").ok_or("no local decl")?;
        for reference in &refs {
            // Every reference is inside the function body, never the global.
            assert!(reference.span.start >= body_start);
        }
        Ok(())
    }

    /// A call to a user function resolves to the function's declaration and
    /// find-references includes the declaration and every call site.
    #[test]
    fn user_function_references() -> Result<(), String> {
        let source = "f() {}\ndefault { state_entry() { f(); f(); } }\n";
        let occ = resolve(&parse(source).script, &library());
        let decl_offset = source.find('f').ok_or("no `f`")?;
        let decl = occurrence_at_offset(&occ, decl_offset)?;
        assert!(decl.is_declaration());
        // The declaration plus two calls.
        assert_eq!(references_of(&occ, decl).len(), 3);
        Ok(())
    }

    /// A library function and constant resolve to [`Binding::Library`]; a library
    /// symbol groups its references by name.
    #[test]
    fn library_symbols_resolve() -> Result<(), String> {
        let source = "default { state_entry() { llSay(0, (string)PI); llSay(1, \"\"); } }\n";
        let occ = resolve(&parse(source).script, &library());
        let say_offset = source.find("llSay").ok_or("no `llSay`")?;
        let say = occurrence_at_offset(&occ, say_offset)?;
        assert_eq!(say.binding, Binding::Library);
        assert_eq!(say.class, SymbolClass::Function);
        // Two `llSay` calls group together.
        assert_eq!(references_of(&occ, say).len(), 2);
        // The `PI` constant resolves to a library constant.
        let pi_offset = source.find("PI").ok_or("no `PI`")?;
        let pi = occurrence_at_offset(&occ, pi_offset)?;
        assert_eq!(pi.class, SymbolClass::Constant);
        assert_eq!(pi.binding, Binding::Library);
        Ok(())
    }

    /// An event handler name resolves to a library event, and two states each
    /// handling `touch_start` group under find-references.
    #[test]
    fn event_handler_references() -> Result<(), String> {
        let source = "default { touch_start(integer n) {} }\n\
                      state other { touch_start(integer n) {} }\n";
        let occ = resolve(&parse(source).script, &library());
        let first = source.find("touch_start").ok_or("no `touch_start`")?;
        let target = occurrence_at_offset(&occ, first)?;
        assert_eq!(target.class, SymbolClass::Event);
        assert_eq!(references_of(&occ, target).len(), 2);
        Ok(())
    }

    /// A `state` change resolves to the named state's declaration.
    #[test]
    fn state_change_navigates() -> Result<(), String> {
        let source = "default { touch_start(integer n) { state other; } }\n\
                      state other { state_entry() {} }\n";
        let occ = resolve(&parse(source).script, &library());
        // The `other` in `state other;` — the change, not the declaration.
        let change_offset = source.find("state other;").ok_or("no state change")? + "state ".len();
        let target = occurrence_at_offset(&occ, change_offset)?;
        assert_eq!(target.class, SymbolClass::State);
        match &target.binding {
            Binding::User { decl } => {
                let decl_offset =
                    source.rfind("state other").ok_or("no state decl")? + "state ".len();
                assert!(decl.start <= decl_offset && decl_offset <= decl.end);
            }
            Binding::Library => return Err("state should be user-defined".to_owned()),
        }
        Ok(())
    }

    /// A `jump` resolves to its label's declaration within the same function.
    #[test]
    fn jump_resolves_to_label() -> Result<(), String> {
        let source = "f() { @top; jump top; }\n";
        let occ = resolve(&parse(source).script, &library());
        let jump_offset = source.find("jump top").ok_or("no jump")? + "jump ".len();
        let target = occurrence_at_offset(&occ, jump_offset)?;
        assert_eq!(target.class, SymbolClass::Label);
        // The label declaration plus the jump reference.
        assert_eq!(references_of(&occ, target).len(), 2);
        Ok(())
    }

    /// The semantic pass and navigation read one scope walk, so they agree: a
    /// name the pass reports undefined has no occurrence, and a redeclaration
    /// it reports is a declaration nothing refers to.
    #[test]
    fn agrees_with_the_semantic_pass() -> Result<(), String> {
        let source = "integer g;\ninteger g;\n\
                      f(integer a, string a) { integer b; string b; a; b; jump nowhere; }\n\
                      default { state_entry() { llSay(0, \"\"); missing; state gone; } }\n";
        let script = parse(source).script;
        let syntax = library();
        let occ = resolve(&script, &syntax);
        let diagnostics = analyze(&script, &syntax);
        let mut undefined = 0_usize;
        let mut redeclared = 0_usize;
        for diagnostic in &diagnostics {
            let at = occ.iter().find(|o| o.span == diagnostic.span);
            match &diagnostic.kind {
                DiagnosticKind::UndefinedVariable { .. }
                | DiagnosticKind::UndefinedLabel { .. }
                | DiagnosticKind::UndefinedState { .. } => {
                    undefined = undefined.saturating_add(1);
                    assert_eq!(at, None, "{}", diagnostic.message);
                }
                DiagnosticKind::DuplicateGlobal { .. }
                | DiagnosticKind::DuplicateParam { .. }
                | DiagnosticKind::DuplicateLocal { .. } => {
                    redeclared = redeclared.saturating_add(1);
                    let decl =
                        at.ok_or_else(|| format!("no occurrence: {}", diagnostic.message))?;
                    assert!(decl.is_declaration());
                    assert_eq!(references_of(&occ, decl).len(), 1, "{}", diagnostic.message);
                }
                _ => {}
            }
        }
        assert_eq!((undefined, redeclared), (3, 3));
        Ok(())
    }

    /// A declaration occurrence carries a one-line detail hover reuses.
    #[test]
    fn declaration_detail_present() -> Result<(), String> {
        let source = "integer counter;\ninteger add(integer a) { return a; }\n";
        let occ = resolve(&parse(source).script, &library());
        let counter = occurrence_at_offset(&occ, source.find("counter").ok_or("no counter")?)?;
        assert_eq!(counter.detail.as_deref(), Some("integer counter"));
        let add = occurrence_at_offset(&occ, source.find("add").ok_or("no add")?)?;
        assert_eq!(add.detail.as_deref(), Some("integer add(integer a)"));
        Ok(())
    }
}
