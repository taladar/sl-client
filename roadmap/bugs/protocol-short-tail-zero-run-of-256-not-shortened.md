---
id: protocol-short-tail-zero-run-of-256-not-shortened
title: encode_short_tail does not shorten a final run of 256 zeros
topic: protocol
status: bugs
origin: a Verus proof trial of the zero coding in another session (2027-01-02)
refs: []
---

Context: [context/protocol.md](../context/protocol.md).

## The bug

`encode_short_tail` in `sl-wire/src/zerocode.rs` promises that its result
decodes to the body less its last zero byte, for every body that ends in at
least two zeros. It does not do so where the final run is 256 zeros long, or
511, 766 and so on (255k + 1 zeros, k at least 1).

`encode` splits such a run into full chunks and a last chunk of one, so 256
zeros become `00 FF 00 01`. The guard `*count >= 2` looks at the last chunk
only. It is there for a run of a single zero, but here it sees the 1 of a long
run and leaves it alone. The body is then encoded exactly:
`zero_decode(&zero_encode_short_tail(&[0; 256]))` has 256 bytes, where the
documentation promises 255.

## What it affects

Only the simulator side: the one user is `BodyCoding::ZeroCodedShortTail` in
`sl-proto/src/link.rs`, which `SimSession` picks for its Second Life flavour.
The message is still valid, and a client decodes it in full. The fake grid
merely misses a chance to send a short message.

## How it was found

The other session tried to prove the documented property with Verus, on a copy
of the function outside this workspace, and the proof failed for this case. Its
test on that copy agreed. Here the code was read and agrees too, but no test was
run in this workspace.

## What to do

What Second Life sends for such a run is not known, and it decides the fix:

- If its simulators drop the zero here too, remove the final `00 01` pair, which
  leaves `00 FF`. A run of a single zero must stay exact.
- If they send the run exactly, the code is right and only the documentation
  needs the exception.

Either way a unit test for 256 zeros is missing, beside the ones for
`zero_encode_short_tail` in `sl-wire/src/lib.rs`.
