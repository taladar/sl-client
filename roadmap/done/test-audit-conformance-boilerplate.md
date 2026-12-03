---
id: test-audit-conformance-boilerplate
title: Factor the repeated session/id acquisition out of the conformance cases
topic: test
status: done
origin: static code audit (2026-08-26)
points: 5
---

Context: [context/test.md](../context/test.md).

Per-case ceremony is tolerable (~20 lines of `impl GridTest` header plus 127
`wait_for_region` call sites, about 8% of a 250-line file). The one large
duplication is session and id acquisition:

- **71 identical occurrences** across 20 files of
  `ctx.secondary().ok_or_else(|| TestFailure::Assertion("two-account test ran
  without a secondary".to_owned()))?` (`chat_hear_other.rs:70`,
  `im_1to1.rs:74`, `:97`, ...);

- **30 copies** of
  the agent-id form:

  ```text
  agent_id().ok_or_else(|| TestFailure::Assertion(
      "... did not report an agent id"))
  ```

`support.rs` already factors out timeouts, `check` / `check_eq`, metric names,
`send_then_wait`, `membership_group` and `confirm_group_departure` — but nothing
for this. The missing helpers:

```text
impl TestContext {
    pub fn secondary_or_fail(&mut self) -> Result<&mut Session, TestFailure>;
    pub fn tertiary_or_fail(&mut self) -> Result<&mut Session, TestFailure>;
    /// wait_for_region on primary + every configured peer, concurrently.
    pub async fn all_in_region(&mut self, timeout: Duration) -> Result<(), TestFailure>;
}
impl Session {
    pub fn require_agent_id(&self) -> Result<AgentKey, TestFailure>;
    pub fn require_session_id(&self) -> Result<Uuid, TestFailure>;
    pub fn require_region_handle(&self) -> Result<RegionHandle, TestFailure>;
}
```

That deletes roughly 200 lines across 20 files and removes the strongest reason
a case runs to 450 lines.

Second, unrelated to boilerplate but the same file set: **33 fixed `sleep`s
across 26 case files** instead of waiting on a condition. The worst are the
unconditional settles — `parcel_divide_join.rs:50` (`EDIT_SETTLE = 2s`, slept
three times), `group_accounting.rs:78` / `group_roster.rs:55` /
`group_admin.rs:64` (`CREATE_SETTLE = 2s`), `group_session_message.rs:84`
(`SESSION_SETTLE = 3s`), `grant_user_rights.rs:71`, `:80`, and three bare
`sleep(500ms)` in `script_running.rs` / `script_upload.rs`. Each is a coin flip
on a loaded aditi region. (The `VERIFY_POLL_INTERVAL` sleeps inside bounded poll
loops are fine.)

Third: **17 cases depend on grid state the case does not provision** — every
file with a `start_location` override needs the `SLClientScriptTester` prim from
a hand-loaded OAR, which lives nowhere in git. A fresh checkout cannot run them
and there is no precondition check with a useful message.

Audit 2026-10-15: none of the helpers exists yet, and the duplication has
grown with the case count (146 case files): 77 copies of the "ran without a
secondary" form across 26 files, 30 of the agent-id form, and about a
hundred `sleep(` call sites in `src/cases`. `parcel_divide_join.rs` no
longer sleeps; `effects_sounds.rs`' `PARCEL_EDIT_SETTLE` (2 s, twice) is
new. `parcel_ban_enforcement.rs` has a private `secondary()` helper that
the shared one would replace.

## Done (2026-12-03)

- **Session and id acquisition.** `TestContext::secondary_or_fail`,
  `tertiary_or_fail`, `primary_and_secondary_or_fail`, `all_three_or_fail` and
  `all_in_region`, and `Session::require_agent_id`, `require_session_id` and
  `require_region_handle`. Every copy of the hand-written forms (81 secondary,
  128 agent-id, 17 session-id, 24 region-handle, 16 pair, the `let … else`
  variants, `lure::agent_id` and `parcel_ban_enforcement`'s private
  `secondary()`) is gone, and 37 cases wait for all their sessions' regions at
  once. A missing avatar is now a `TestFailure::State` (the run was set up
  wrong), uniformly worded.
- **The named settles** became the conditions they stood in for:
  `CREATE_SETTLE` ×3 → `support::confirm_group_membership`; `SESSION_SETTLE` →
  each avatar's `ChatterBoxSessionStartReply`
  (`support::wait_for_group_session_start`, shared with
  `chat-invite-accept-decline`); `PRECLEAN_SETTLE` ×4 →
  `support::end_any_friendship` (terminate only when the buddy list holds the
  peer, then wait for the echo); `GRANT_SETTLE` → the grant re-sent until
  echoed; the parcel `EDIT_SETTLE`s (divide/join in `parcel_divide_join`'s
  `restore_single_parcel`, `parcel_privacy`, `parcel_ban_enforcement`,
  `parcel_crossing`; the avatar-sound bar in `effects_sounds`) →
  `support::parcel_until` read-backs, and the ban/allow list writes → the list
  reading back as written. The bare 500 ms loops in `script_running` /
  `script_upload` (and `sit_stand`) were new-script polls; they now share
  `support::new_script_in`.
- **The unprovisioned fixture.** Only two cases actually depended on the
  hand-loaded `SLClientScriptTester` prim (the other start-location overrides
  only pick a region of the standard 2×2 grid) — and the local grid no longer
  had it. `script-dialog` and `script-permissions` now plant their own scripted
  cube on every live grid (`support::plant_scripted_cube`,
  `wait_for_saved_script`, `derez_to_trash`), so they pass on aditi too, where
  they used to record `partial`.

Left for [[test-audit-conformance-census-settles]]: the census cases' settles
(several are deliberate quiet windows that need reading one by one) and twelve
more copies of the new-script loop.
