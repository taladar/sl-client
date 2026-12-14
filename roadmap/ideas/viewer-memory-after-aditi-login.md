---
id: viewer-memory-after-aditi-login
title: Find out why a release viewer holds 6.5–9 GB a minute after an aditi login
topic: viewer
status: ideas
origin: test-e2e-three-viewer-aditi-stage-over-scope-cap (2026-12-15)
refs: [test-e2e-three-viewer-aditi-stage-over-scope-cap]
---

Context: [context/automation.md](../context/automation.md).

During the three-viewer conference stage on aditi, sampled every 10 s at
Mauve, each release viewer's RSS rose to 6.5–8.8 GB within about a minute of
its login. One was still growing when sampling stopped.
[[test-e2e-three-viewer-aditi-stage-over-scope-cap]] has the samples.

Find out whether this is expected or a growth to chase:

- Measure where it goes: decoded textures at Mauve, RADV's `nosam` command
  buffers in system memory, mesh and object caches.
- Check whether it levels off or keeps climbing over a longer idle stay.
- If it is expected, decide whether headless stage viewers should hold less,
  for example with a lower texture budget or draw distance.
