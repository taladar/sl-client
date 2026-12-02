---
id: protocol-audit-decoder-fuzz-harness
title: Fuzz the wire and asset decoders
topic: protocol
status: done
origin: static code audit (2026-08-26)
points: 8
refs: [protocol-audit-llsd-recursion-depth-cap, protocol-audit-mesh-decode-allocation-caps, protocol-audit-asset-decoder-allocation-caps]
---

Context: [context/protocol.md](../context/protocol.md).

There is **no fuzz or property-test harness anywhere in the workspace**: no
`fuzz` directory, and no `proptest` / `arbitrary` / `quickcheck` in any
manifest. Every parser in `sl-wire`, `sl-llsd`, `sl-notecard`, `sl-mesh`,
`sl-anim` and `sl-texture` consumes unauthenticated network bytes, and this is
the structural gap that let the recursion and allocation findings exist.

Three targets, in order of value:

- the three LLSD entry points (`parse_llsd_binary` / `_notation` / `_xml`);
- `Notecard::decode`;
- `AnyMessage::decode` behind `parse_datagram` + `zero_decode`.

The invariant is the same for all three: arbitrary bytes must terminate, must
not panic, and must not allocate more than a bounded multiple of the input.

Cheap companion, not fuzzing but the same spirit: `sl-wire`'s generated codec
covers **6 of 483 messages** in `tests/messages_roundtrip.rs`. A single
template-driven `for each message: encode(default) -> decode -> assert_eq` loop
covers all 483 for a few lines, and would exercise `LLVector4`, which appears
exactly once in the template and is never tested today.

## Done (2026-12-02)

All three targets, the LLSD header dispatch, and the template round trip are
in place. How to run and extend them is in `book/src/tools/fuzzing.md`.

- **`fuzz/`**: a `cargo-fuzz` crate outside the workspace (nightly,
  libFuzzer) with six targets: `llsd_binary`, `llsd_notation`, `llsd_xml`,
  `llsd_serialized`, `notecard` and `datagram`. The last one decodes the way
  `Session` does: `parse_datagram`, `zero_decode` when flagged, a zero-tailed
  reader for a short zero-coded body, then `MessageId::decode` and
  `AnyMessage::decode`. The rules are in one file, `fuzz/src/checks.rs`:
  terminate, never panic, and **re-encode idempotently**. Whatever a codec
  accepts, it must write in a form it accepts again, and writing that a second
  time must give the same bytes. Hand-made seeds are committed under
  `fuzz/seeds/`, reproducers under `fuzz/regressions/`.
- **`sl-wire/tests/decoder_robustness.rs`**: the stable replay, so the hook
  checks what libFuzzer found. It `#[path]`-includes `checks.rs` and runs the
  seeds, the regressions and 400 deterministic mutations per seed. It also
  enforces the allocation invariant through a counting allocator
  (`stats_alloc`, because the workspace forbids `unsafe`): at most
  1024 bytes per input byte plus 1 MiB. Measured: the 158-byte binary seed
  map allocates 4.7 KB.
- **`every_template_message_round_trips`** in
  `sl-wire/tests/messages_roundtrip.rs`: builds a body for every template
  message from its definition, with no generated code involved, and requires
  decode → same message, whole body consumed, encode → same bytes. It covers
  all 483 template messages (up from 6), `LLVector4` included.

### What the fuzzing found

Three real bugs, each fixed with a unit test in its own crate and a committed
reproducer. The replay was checked to fail without each fix.

- **Binary LLSD `Date` drifted a nanosecond per round trip**
  (`llsd_binary`). `f64_seconds_to_nanos` truncated `seconds * 1e9`, and
  `timestamp_to_f64` writes the nearest double, which is often just below the
  value. Each read moved the date back one nanosecond. It now splits off the
  whole seconds and rounds the fraction.
- **A carriage return did not survive LLSD-XML** (`llsd_xml`). `push_escaped`
  wrote `\r` raw, and the XML reader's end-of-line normalisation turned it into
  `\n`. It is now written as `&#xD;`, the spelling `sl-object-asset`'s OpenSim
  writer already used for the same reason. The reference writes it raw and
  loses it the same way.
- **An overflowing notation real was read as infinity** (`llsd_notation`,
  minimised to `r6E666`), then written as `rinf`, which nothing reads. The
  reference's `istr >> real` fails on a range error, so the parser now refuses
  it too.

### Runs

Each target ran for 15 minutes (`-malloc_limit_mb=64`) after its last fix,
with no further findings:

| Target | Executions |
| --- | --- |
| `llsd_binary` | 12.1 M |
| `notecard` | 13.2 M |
| `datagram` | 4.3 M |
| `llsd_xml` | 10.9 M |
| `llsd_notation` | 6.1 M |
| `llsd_serialized` | 16.8 M |

One class of problem these per-codec targets cannot reach, a value read in one
LLSD form that another form's writer cannot write readably (a NaN real, a
control character), is filed as [[protocol-llsd-cross-codec-unwritable-values]].
