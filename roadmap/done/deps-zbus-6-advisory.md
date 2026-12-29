---
id: deps-zbus-6-advisory
title: Drop the zbus advisory ignore once the dependents reach zbus 6
topic: idiomatic
status: done
origin: cargo deny advisories refused a commit (2026-12-27)
---

`deny.toml` ignores RUSTSEC-2026-0724 (GHSA-pw6x-mf6v-82h4): zbus before 6.9
stops reading from its D-Bus connection at a message header field (or, before
6.0, a header flag) it does not know, so one message from any peer cuts the
program off the bus. It is a denial of service only: the viewer's
accessibility bridge and its secret store would stop answering.

The only fix is zbus 6.9, and every crate here that pulls zbus in requires
`^5`: `accesskit_unix` 0.22 (through `accesskit_winit` and `bevy_winit`
0.20), `atspi-common` / `atspi-proxies` 0.13, `secret-service` 5.2 and
`zbus-secret-service-keyring-store` 1.0. `cargo update` cannot reach the fix.

When a release of those moves to zbus 6 (or a fixed zbus 5.x appears), update,
remove the ignore entry and its comment from `deny.toml`, and check that
`cargo deny check advisories` passes without it.

Done 2026-12-29: zbus 5.19.1 brought the fix to the 5.x line (the advisory now
lists `^5.19.1` as patched), so the lockfile update to zbus 5.19.2 was enough
and no dependent had to move to zbus 6. The ignore entry is gone.
