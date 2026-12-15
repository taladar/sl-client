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

rationd's history measures the same thing over a whole stage. The six aditi
runs of `a_conference_started_from_the_radar_reaches_both_invitees` (both
backends, 2026-12-14 19:31 to 2026-12-15 09:23, 206–436 s) peaked at
18.1–30.4 GB anon, about 5 GB more per minute of stage. Its fake-grid runs,
three viewers too, peak at 2.1–2.4 GB in 10–19 s. So it is the aditi content
the viewers load, not the stage itself. rationd keys its history by test name
alone, not by nextest profile, so it projected the aditi peak onto the
pre-commit hook's fake-grid run and deadlocked that commit.

Find out whether this is expected or a growth to chase:

- Measure where it goes: decoded textures at Mauve, RADV's `nosam` command
  buffers in system memory, mesh and object caches.
- Check whether it levels off or keeps climbing over a longer idle stay.
- If it is expected, decide whether headless stage viewers should hold less,
  for example with a lower texture budget or draw distance.
