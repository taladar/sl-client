---
id: idiomatic-audit-lsl-scope-duplication
title: LSL scope resolution is implemented twice, with nothing pinning them equal
topic: idiomatic
status: done
origin: static code audit (2026-08-26)
points: 5
---

Context: [context/idiomatic.md](../context/idiomatic.md).

`sl-lsl-lsp/src/navigation.rs` (`Resolver`, from line 171) and
`sl-lsl/src/semantics.rs` (`Analyzer`, from line 355) are two independent
implementations of LSL's scope rules, method for method: `collect_symbols`,
`run`, `param_scope`, `resolve_variable`, `walk_*` / `analyze_*`.
`navigation.rs`'s own doc says it "walks the tree exactly the way the semantic
pass does".

Any shadowing or scoping fix applied to one silently diverges from the other,
and there is **no test pinning them equal**.

Smaller, same cause: `state_name` is **byte-identical** between
`navigation.rs:588`, `semantics.rs:1035` and a third copy in
`sl-lsl-lsp/src/symbols.rs:350`, and `collect_labels` /
`collect_labels_into` / `collect_labels_stmt` are the same traversal written
twice (differing only `HashSet<String>` vs `HashMap<String, Range>`). Neither is
`pub` in `sl-lsl`, so the LSP had no choice.

Scope: make the scope pass public in `sl-lsl`, parameterised over what it
collects, and have the LSP consume it. `navigate.rs` vs `navigation.rs` is a
clean layering split (LSP-facing vs pure) and should stay.

Related: `sl-viewer-asset-editors` still does **not** depend on `sl-lsl`, and
`edit_script.rs` does no LSL analysis (a plain multiline field, the grid's
compile errors listed, a Save), while `sl-wire/src/lsl_syntax.rs` re-exports
the `sl-lsl` symbol table and `sl-lsl-lsp` can be embedded in-process
(`Connection::memory`, `sl-lsl-lsp/src/lib.rs`). That wiring is tracked by
[[viewer-lsl-editor-widget]] and [[viewer-lsl-editor-highlight]]; a public
scope pass is what the latter would consume.

## Done (2026-12-03)

`sl-lsl/src/scope.rs` is the one implementation: `scope::walk` applies the
rules and reports to a `scope::Visitor` — each `Declaration` (with `previous`
set on a redeclaration), each `Reference` resolved to a `Symbol` or to nothing,
and the bodies, statements and expressions it passes, each with the live
`Scope` (`value`, `callee`, `state`, `label`) to query. The semantic pass's
`Analyzer` and the LSP's navigation `Collector` are both visitors of it; the
scope stacks, the label tables and both `collect_labels` traversals are gone
from the two consumers.

`state_name`'s three copies became `StateName::name` / `StateName::span`, and
the two `function_signature` copies `FunctionDef::signature`.

One behaviour changed in the semantic pass: a parameter or local declared twice
in one scope used to take the **later** declaration's type for later uses, while
navigation bound to the **first**. Both now bind to the first, as globals,
functions and states already did. The duplicate is reported either way.

Pinned by unit tests of the walk (shadowing, global initialisers, order
insensitivity, first-declaration-wins, labels) and a navigation test that checks
the semantic pass's undefined and duplicate reports against the occurrences. The
tailslide differential run over its full 193-script corpus gives the same counts
before and after (0 false positives).

The `navigate.rs` re-resolution per request noted in
[[viewer-audit-lsp-position-roundtrip]] is untouched.
