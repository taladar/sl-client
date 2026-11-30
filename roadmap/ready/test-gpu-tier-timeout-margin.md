---
id: test-gpu-tier-timeout-margin
title: The slowest GPU test runs too close to its 360 s limit in the full suite
topic: test
status: ready
origin: a commit hook run stopped by the limit (2026-11-30)
refs: [test-speed-render-matrix-device-reuse]
---

Context: [context/testing.md](../context/testing.md).

`render_matrix::r1_every_subject_is_lit_by_the_time_of_day` can reach the GPU
group's limit in `.config/nextest.toml` (`period = "120s"`,
`terminate-after = 3`, so 360 s). On 2026-11-30 nextest stopped it there with
no failed check, and that ended the commit hook's run with 5,305 of 5,334 tests
not run.

## Measured (2026-11-30)

| Run | Other GPU work | Time |
| --- | --- | --- |
| Full suite | no other viewer open | 311 s, passed |
| Full suite | another viewer open | stopped at 360 s |
| On its own, dev build | another viewer open | 98.6 s, passed |
| Full suite | no other viewer open | 249 s, passed |

In order. The code changed between the first run and the second, and was the
same from the second run on. While the other viewer was open, rationd counted
0.28 of the GPU as held, and the GPU was about 39% busy.

- Running beside the suite makes the test about 2.5 to 3 times as slow. Up to
  three end-to-end tests run beside each GPU test, as do the tests outside both
  groups. Which of them slow it down was not measured.
- The two full runs without the other viewer differ by 62 s, so even without it
  the margin was between 49 and 111 s.
- The other viewer fits as the cause of the timeout, but one run with it is not
  proof.
- There is no time from before the crowd fixes in
  `viewer-crowd-harness-copies-render-grey`, so a slowdown from them is not
  ruled out. Time the test on its own at `e5aa5c1c` and at `a8716162` first.

In the last run the next slowest test in `render_matrix` took 109 s, so only
this one is near the limit. That run's GPU group summed to 18.6 min and its
end-to-end floor was 22.2 min.

## Options

- **Split the test**, for example by subject, so that each part is well
  under the limit. The limit still catches a hung test as soon as it does
  now, and the group's total should stay about the same. Preferred.
- **Raise the limit** for this test alone, with its own nextest override. The
  smallest change, but a hang in this test is caught later. Raising it for
  the whole group would delay that for every GPU test.
- **Fewer end-to-end tests beside the GPU group.** The end-to-end tier already
  sets the floor, so this makes the hook slower. The nextest comments record
  the runs with three and four at a time.
- [[test-speed-render-matrix-device-reuse]] would shorten the test itself, but
  that item says one cell's state could affect the next. It need not be done
  first.

## Verify

A full run with another viewer open passes, and every GPU test stays under
half its limit. Record the times here.
