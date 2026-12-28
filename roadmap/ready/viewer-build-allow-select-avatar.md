---
id: viewer-build-allow-select-avatar
title: Advanced ▸ Avatar ▸ Character Tests ▸ Allow Select Avatar
topic: viewer
status: ready
origin: split out of viewer-avatar-debug-tools (2026-12-28)
refs: [viewer-avatar-debug-tools]
---

Context: [context/viewer.md](../context/viewer.md).

The reference's `AllowSelectAvatar` debug toggle (Develop ▸ Avatar ▸
Character Tests ▸ Allow Select Avatar, a checked `ToggleControl`), which
[[viewer-avatar-debug-tools]] left out because the build selection here
takes no avatar at all (`sl-viewer-edit`'s `edit_selection` skips avatars
outright).

With it on, the reference's `LLSelectMgr` lets the select tool pick an
avatar (`lltoolselect.cpp`), the rotate manipulator turn it
(`llmaniprotate.cpp`), and a camera reset clears the position overrides it
left (`llagentcamera.cpp`); `llselectmgr.cpp` keeps the build floater from
treating the avatar as an object. Port those paths: the setting
(`AllowSelectAvatar`, default off, persisted), the menu check mark, and the
edit selection / move / rotate handling of a selected avatar, with tests in
the edit crate.
