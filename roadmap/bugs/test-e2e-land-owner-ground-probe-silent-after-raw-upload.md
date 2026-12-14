---
id: test-e2e-land-owner-ground-probe-silent-after-raw-upload
title: The ground probe can stay silent for a minute after a RAW upload under load
topic: test
status: bugs
origin: the commit hook's suite run for test-e2e-live-aditi-conference (2026-12-14)
refs: [test-e2e-live-aditi-conference]
---

Context: [context/test.md](../context/test.md).

## Observation

`land_owner::test::the_estate_owner_raises_reverts_and_restores_the_ground::in_process`
failed once in the commit hook's full suite run (72.6 s), with

```text
after the RAW upload: the ground at the centre of Site { region: "Fake Region",
… west: 132.0, south: 124.0 } is at None m
```

Its `::process` twin passed in the same run (13.2 s). Run on its own right
after, both backends passed (10.5 s and 11.4 s).

## What it says

`last` is `None`, so not one `height()` call returned inside
`wait_for_height`'s 60 s: the first `world().ground(…).hover()` after
`upload()` neither answered nor failed. Raise, Revert and Raise again had
each read the ground before that, so the probe went silent only once the RAW
upload replaced the region's terrain. `height()` carries its own 60 s timeout,
the same as the outer wait, so the outer one always fires first and the
probe's own error (which might say what it waited on) is never seen.

## To find out

- Give `height()` a shorter timeout than `wait_for_height`, so a silent probe
  reports its own reason.
- Find what `ground(…).hover()` waits on while a full terrain replacement's
  patches arrive, and whether a busy in-process backend can leave it waiting
  for good (a patch or a terrain revision that is never applied).
