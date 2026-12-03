---
id: test-audit-conformance-census-settles
title: The census cases still settle on fixed sleeps, and twelve cases copy the new-script loop
topic: test
status: ready
origin: left over from test-audit-conformance-boilerplate (2026-12-03)
points: 5
refs: [test-audit-conformance-boilerplate]
---

Context: [context/test.md](../context/test.md).

[[test-audit-conformance-boilerplate]] replaced the fixed settles its audit
named with the conditions they stood in for (a created group listed among the
creator's memberships, a left-over friendship's removal echoed, a group
session's start answered, a grant echoed, a parcel edit or access list reading
back) and gave `support` the helpers for them. What it left:

- **The census cases' settles.** `groups.rs` (18 `self.w.settle` /
  `notice_list_pause` / `second_founding_pause` sleeps), `friends_presence.rs`
  (8), `profiles.rs` (6 `SETTLE`), `group_chat.rs` (5), `mute_list.rs` (3),
  `login_buddy_list.rs` (2), `parcel_object_owners.rs` (2 `TALLY_SETTLE`),
  `chat_invite_accept_decline.rs` (`MEMBERSHIP_SETTLE`), `environment.rs`
  (`ESTATE_SETTLE`), `offline_msg_fetch.rs` (`OFFLINE_SETTLE`). Several of these
  sit inside measurement windows where the quiet *is* the measurement (an
  answer that must not come), so each needs reading before it is replaced: a
  settle that waits out a write wants the read-back the others got; a window
  that proves an absence stays, and should be named a window, not a settle.
  `sit_stand::plant_script`'s `PAUSE` after a compile ("the script has to run
  before the seat has its target") is the same question: the sit target can be
  read back from the seat's object properties.
- **Twelve more copies of the new-script loop.** `RezScript` followed by a
  `FetchTaskInventory` poll until a script is listed is still hand-written in
  `object_link_delink`, `lsl_probes`, `avatar_render_info`, `script_compile`,
  `attachments`, `inventory_offers`, `task_inventory`, `object_touch_grab`,
  `animations`, `money`, `instant_messages`, `local_chat`,
  `task_inventory_stranger` and `effects_sounds`. Several name the script or
  make more than one, so `support::new_script_in` needs a name parameter (or a
  sibling) before they can share it; several also re-implement
  `support::plant_scripted_cube`.

Each touched case needs its own live run on every grid it declares, which is
why this is its own task rather than a tail of the audit.
