# Fuzzing the decoders

Every decoder that reads bytes off the network trusts nothing about them: a
simulator, a CAPS service or an asset server can send anything. The `fuzz/`
directory at the workspace root holds coverage-guided fuzz targets for the
decoders that matter most, and an ordinary test keeps what they have found
checked on every build.

## The targets

| Target | Entry point |
| --- | --- |
| `llsd_binary` | `sl_llsd::parse_llsd_binary` |
| `llsd_notation` | `sl_llsd::parse_llsd_notation` |
| `llsd_xml` | `sl_llsd::parse_llsd_xml` (UTF-8 input only) |
| `llsd_serialized` | `sl_llsd::parse_llsd_serialized` (header dispatch) |
| `notecard` | `sl_notecard::Notecard::decode` |
| `datagram` | a raw LLUDP datagram, through the session's own steps |

The `datagram` target decodes the way a session does: `parse_datagram`, then
`zero_decode` when the packet is flagged zero-coded, then `MessageId::decode`
and `AnyMessage::decode`. A zero-coded body that ends in a zero run is read
leniently (`Reader::with_zero_tail`), as Second Life's short messages need.

## What they check

All targets check the same base invariant: arbitrary bytes terminate and
never panic. Every decoder that has an encoder must also be **idempotent when
it re-encodes**: whatever it accepts, it must write in a form it accepts
again, and writing that a second time must give the same bytes. The
comparison is on encoded bytes, not decoded values, so a NaN or a
non-canonical spelling does not count as a difference. Only a value that does
not survive the codec's own round trip does. The rules live in one file,
`fuzz/src/checks.rs`.

## Running them

The targets need a nightly toolchain and `cargo-fuzz`. They live in a crate
of their own, outside the workspace, so the normal build never pays for
libFuzzer. Name the target triple: `cargo-fuzz` otherwise picks the triple it
was itself built for, which may be one no toolchain here has.

```sh
cd fuzz || exit
cargo +nightly fuzz run -O --target x86_64-unknown-linux-gnu datagram \
  corpus/datagram seeds/datagram -- \
  -max_total_time=900 -malloc_limit_mb=64 -rss_limit_mb=1024
```

The first corpus directory is the one libFuzzer grows (gitignored). The rest
are read-only inputs. `-malloc_limit_mb` turns any single allocation over the
limit into a crash, which is how a length or count field trusted to size a
buffer shows up.

## When a run finds something

libFuzzer writes the input to `fuzz/artifacts/<target>/`. Fix the decoder,
then copy the input to `fuzz/regressions/<target>/` under a name that says
what it found (`date-nanosecond-drift`, say) and commit it. Add a unit test
in the decoder's crate too, written in its own terms.

## The stable replay

`sl-wire/tests/decoder_robustness.rs` includes `checks.rs` with `#[path]`, so
it judges inputs by exactly the same rules on the stable toolchain. It runs
the committed seeds, every regression, and a few thousand deterministic
mutations of the seeds. It also checks one invariant that libFuzzer's limits
only approximate: a counting allocator (`stats_alloc`) requires the bytes each
decode allocates to stay within a fixed multiple of its input plus a fixed
allowance. The test is one `#[test]` on purpose, because the allocator is
global and a test on another thread would be counted too.

## The template round trip

A related check, though not a fuzz test: `every_template_message_round_trips`
in `sl-wire/tests/messages_roundtrip.rs` reads `message_template.msg` and
builds a body for every message from its definition. Each message must decode
as itself, consume the whole body and encode back to the same bytes. This
covers all of the template's messages, including field types that appear in
only one message (`LLVector4`).
