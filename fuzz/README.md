# sl-client decoder fuzz targets

libFuzzer targets for the decoders that read unauthenticated network bytes:
the three LLSD forms (`llsd_binary`, `llsd_notation`, `llsd_xml`), the LLSD
header dispatch (`llsd_serialized`), binary LLSD written back as notation and
as XML (`llsd_cross`), the notecard asset (`notecard`), and a raw LLUDP
datagram decoded the way a session decodes one (`datagram`).

This crate is outside the main workspace on purpose. It needs a nightly
toolchain and sanitizer instrumentation, and nothing else should pay for
those.

```sh
cargo +nightly fuzz run -O --target x86_64-unknown-linux-gnu <target> \
  corpus/<target> seeds/<target> -- -max_total_time=900 -malloc_limit_mb=64
```

- `src/checks.rs`: what every target checks. The stable test
  `sl-wire/tests/decoder_robustness.rs` includes the same file.
- `seeds/<target>/`: small hand-made valid inputs, committed.
- `regressions/<target>/`: every input a run has found, committed after the
  fix so the stable test replays it.
- `corpus/`, `artifacts/`, `target/`: libFuzzer working state, gitignored.

The full guide is in the book, under `book/src/tools/fuzzing.md`.
