---
id: test-audit-conformance-census-settles
title: The census cases still settle on fixed sleeps, and twelve cases copy the new-script loop
topic: test
status: done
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

## What was done

**The new-script loop** is one helper: `support::new_script_named` (and
`new_script_in`, which names it "New Script"), with a `_seeing` variant that
hands every event other than the listings it asks for to a callback — the
census cases that record what the grid said meanwhile (`animations`,
`lsl_probes`, `script_compile`) fold them in rather than lose them, and the
three cases with their own copy of the listing wait use
`support::wait_for_task_listing_seeing`. It matches the script by name and
type, both grids keep the requested name, and a script that never shows fails
naming what the prim holds. `task_inventory_stranger`'s owner script waited a
fixed `pace.quiet` and took whatever had landed (its experience read recorded
"no script landed" otherwise); it now waits for the script. Two `RezScript`s
stay hand-written because the write is the measurement: `task_inventory`'s
census writes and the stranger's own `RezScript`. None of the cases share
`support::plant_scripted_cube`: each rezzes through its own residue ledger
(`object_rez_derez::rez_cube`), names or links its cube, or plants into a prim
it was handed, which that helper does not do.

**The settles**, read one by one:

- Read-backs of a write: the estate flag (`environment`), the parcel object
  tally (`parcel_object_owners`, `owners_until`), every profile write over the
  capability (`profiles`, read until the field no longer reads what it read
  before the write, so a grid that truncates or ignores a write is still
  measured), the profile, interests and notes the census restores (read back
  before the logout a capability write would race), a group's charter, roles,
  role members, titles, notice list and every membership change (`groups`,
  `Census::read_until` before the recorded read, which is left as it was),
  the history holding a burst's last line (`group_chat`), and the mute list
  emptied by the clean-up (`mute_list`).
- The grid saying so: a friendship ended, accepted or a rights grant (A is told
  of each on both live grids), via `friends_presence`'s `Census::confirm`;
  `end_any_friendship` in `login_buddy_list`; `confirm_group_membership` /
  `confirm_group_departure` in `group_chat` and `chat_invite_accept_decline`.
- An avatar that logged out: `support::wait_for_avatar_departure`, the region's
  coarse-location list no longer naming it, replaces every "time for the grid
  to drop the presence" settle (`offline_msg_fetch`, `group_chat`,
  `friends_presence`, `groups`).
- An arrival that is not over: `support::wait_for_child_circuits` waits until
  the agent holds a seeded child circuit in every region the map shows next
  to its own, or none has been seeded for longer than OpenSim takes to give
  a neighbour up. OpenSim's groups module forgets an agent's group sessions
  at every new client, child circuits included, so `group_chat` on OpenSim
  waits for all three avatars' circuits before the first session (its old
  3 s settle had been hiding this: an arrival slowed by a neighbour still
  dropping the previous run's agent opened its last circuit after A's first
  line, and B's line then invited A into a session it had started).
- `inventory_offers`' offline gift went the instant B logged out, with
  nothing between: a gift into B's closing session is lost, at random on
  OpenSim and every time on Second Life, whose column of the table (and the
  book) said it keeps no offer. It now goes once the region has dropped B,
  and Second Life tells the giver "User not online - inventory has been
  saved." (dialog 21, from B's id, signed "Second Life") and keeps the offer
  under an id of its own; the table, `book/src/gridspec/inventory.md` and the
  fake grid's Second-Life flavour (`AwayGift::ToldAndKept`) say so now.
- `groups`' agent-data read-backs wait for both answers to the request (the
  active group and the memberships), or the later one landed in the
  recorded read that follows.
- `profiles`' restore read-back asks over UDP: Second Life's profile
  capability answers no interests.
- `sit_stand::plant_script` takes a `ready` line the script says once it has set
  itself up (the sit-target script now says `ST|ready`, the vehicle script
  already said `SC|ready`) and waits for it with the compile answer. No
  object-properties field carries a sit target on either grid.

Kept, and named for what they are: `mute_list`'s `EDIT_PAUSE` (OpenSim answers
a read in the instant of an edit from the middle of it, a list no read-back can
tell from a grid that keeps both rows, which the census measures);
`group_chat`'s `HISTORY_PAUSE` before the history is read again with nothing
said (whether it changes with time alone); `groups`' `SECOND_FOUNDING_PAUSE`
(Second Life's founding rate limit); the decline windows (Second Life tells A
nothing of a friendship decline; a group invitation's decline leaves nothing to
read); and the `told_a` windows after a write (`profiles`' `TOLD_WINDOW`,
`groups`' and `friends_presence`'s `WINDOW`/`SETTLE`), which record what the
grid says about the write, which may be nothing. The remaining `sit_stand`
`PAUSE`s, after a `FINISH_ANIM` or a stand that frees a refused sit, are out of
this task's list and stay.
