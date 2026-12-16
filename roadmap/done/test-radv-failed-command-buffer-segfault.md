---
id: test-radv-failed-command-buffer-segfault
title: A command buffer RADV fails to allocate crashes the test in Mesa's cleanup
topic: test
status: done
origin: a commit hook's suite run, 2026-12-15
refs: []
---

Context: [context/test.md](../context/test.md).

## Observation

A commit hook's suite run on 2026-12-15 (debug build, `target/nextest_check`)
lost the in-process backend of
`a_live_block_is_kept_by_the_grid_and_the_radar_unblocks_it` to a SIGSEGV
after 64 s, while a live aditi stage ran beside the suite. The core
(`coredumpctl`) shows the render schedule's
`submit_pending_command_buffers` → wgpu `Queue::submit` → wgpu-hal
`begin_encoding` → `vkAllocateCommandBuffers` → Mesa 26.3.1's
`radv_create_cmd_buffer`. There `radv_create_cmd_stream` failed (an
allocation failure), and the error path's `radv_destroy_cmd_buffer` called
`radv_destroy_msrtss_transients`, which walked `msrtss_transients` before
`radv_create_cmd_buffer` had initialised that list (`vk_zalloc` left it
NULL), and faulted at `radv_cmd_buffer.c:10776`.

The `cargo-nextest` core of the same minute is the fork's double-spawn
wrapper re-raising its child's signal (`ration::measure::die_by_signal`),
not a second crash.

## Two faults

- Mesa's: a failed command-stream allocation must not crash. That is an
  upstream RADV bug in the error path; check whether a newer Mesa initialises
  the list before the stream is created, and report it upstream if not.
- Ours, maybe: why the allocation failed. The suite keeps every test's RADV
  command buffers in system memory (`.config/nextest.toml`), and the machine
  was under memory pressure (rationd reported memory PSI above 10 %). wgpu
  would turn a clean `VK_ERROR_OUT_OF_*_MEMORY` into an error instead of a
  crash, so the Mesa fix alone would make this a test failure that names the
  cause.

## Upstream fix

Mesa fixed the error path on 2026-10-27 in d98a0a21, "radv: Avoid crashes
during command buffer allocation failure" (merge request 45581): it
initialises `msrtss_transients` before the command stream is created and
guards `accel_struct_buffers`. It is on `main` only and was not nominated for
stable, so no 26.3.x release carries it; 26.3.1 is the newest Mesa in the
Gentoo tree. A backport to 26.3.1 applies cleanly to its sources; installed
as a Gentoo user patch (`/etc/portage/patches/media-libs/mesa-26.3.1/`) and
Mesa rebuilt, a failed allocation becomes a Vulkan out-of-memory error that
wgpu reports, rather than a crash.

The backport is installed on the test machine since 2026-12-15 23:39 (in
`/etc/portage/patches/media-libs/mesa-26.3.1/`, rebuilt with
`emerge -1 --selective=n media-libs/mesa`; plain `-1` merges nothing for an
installed version). Drop the patch once a Mesa release carries d98a0a21; a
newer version's directory name will not match it anyway.

## Closed

The crash is fixed on the test machine. Why the allocation failed is left
to a recurrence, which now shows as an out-of-memory error from wgpu naming
the cause instead of a SIGSEGV; file that as its own item then, with the
memory pressure of the moment (a live stage beside the suite, or the suite
alone).
