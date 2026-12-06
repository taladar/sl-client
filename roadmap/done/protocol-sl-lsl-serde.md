---
id: protocol-sl-lsl-serde
title: serde support for sl-lsl (LslSyntax) types
topic: protocol
status: done
origin: split from the sl-proto/sl-wire serde pass (2026-08-06)
refs: [viewer-avatar-state-dump-replay, protocol-sl-llsd-serde]
---

Add `serde::Serialize` + `serde::Deserialize` support to the public types in the
local `sl-lsl` crate — chiefly `LslSyntax` (and any sub-types). Currently
`sl-lsl` has no serde, which is the last blocker for one central sl-proto type
that otherwise gained serde in the sl-proto/sl-wire pass:

- `sl-proto`: `Event` (`SlSessionEvent`) — its `LslSyntax(Box<LslSyntax>)`
  variant is the only thing keeping the whole event enum non-serde.

Follow the same approach the sl-proto/sl-wire pass used: fully-qualified
`serde::Serialize`/`Deserialize` derives (no `use serde`), feature-gate if the
crate should stay serde-free by default (match the crate's existing convention),
skip only genuinely non-serde members, and add a round-trip test. Once done,
re-derive serde on sl-proto's `Event` (and `Diagnostic`/`Error` if their other
blocker, `sl_wire::WireError`, is also addressed) and enable the sl-lsl serde
feature in sl-proto's dependency on it.

Note: the avatar dump/replay feature does **not** need this — it serializes
`Object` + `AvatarAppearance` and reconstructs the `SlEvent` at replay rather
than deserializing `Event`. This task is for API completeness / other tooling.

## Outcome (2026-12-06)

The premise was out of date: `LslSyntax` was no longer the only blocker on
`Event`. Deriving serde on it showed six: the `LslSyntax` variant, two of
`Event`'s own helper enums (`Arrival`, `XferListing`), three `sl-marketplace`
types (`MerchantStatus`, `Operation`, `ApiError` with its `ApiErrorKind`) and
`sl_wire::WireError` (on `XferDecodeFailed`), which wraps `sl_llsd::LlsdError`.

- `sl-lsl` gains a `serde` feature (off by default, as in `sl-llsd`), and every
  owned data type derives both traits behind it: the symbol table and its
  entries, `SymbolKind`, the whole syntax tree, `Token`, `SpannedToken`,
  `ParseError`, `Parse`, `Severity`, `DiagnosticKind`, `Diagnostic` and
  `RenderStyle`. The borrowing `scope` types, the `Tokens` iterator and the
  `LslAssist` service handle stay without. `sl-wire`'s `serde` feature turns it
  on.
- `WireError` and `LlsdError` labelled the offending field or block with a
  `&'static str`, which serde cannot deserialize from an ordinary buffer. The
  labels are now `Cow<'static, str>`: a raising site still names a literal
  (`"field".into()`, borrowed, no allocation), and a deserialized error owns
  what it read. The same goes for `sl-proto`'s
  `Error::InvalidInventoryOperation` and `Event::CommandFailed`'s command name.
  Tests that matched a label literal in a pattern now bind it and compare in a
  guard.
- `sl-proto`'s `Event` and `Error` derive both traits. `Diagnostic` does not: it
  carries an `Instant`, which has no serde form.
- Tests: `sl-lsl/tests/serde.rs` round-trips a full symbol table, a parse with a
  recovered error, diagnostics and a token stream, and pins one entry's JSON;
  `sl-proto` round-trips `Event::LslSyntax`, `Event::XferDecodeFailed` and
  `Error::InvalidInventoryOperation`.
