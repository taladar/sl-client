---
id: viewer-rlv-blocked-objects
title: RLV — the blocked-object list for an unapproved experience's attachment
topic: viewer
status: done
origin: deferred from viewer-rlv-command-intake (2026-09-07) — the refusal path
  whose only producer this viewer does not have
refs: [viewer-rlv-command-intake, viewer-experience-permission-dialog]
blocked_by: [viewer-experience-event-stream, viewer-rlv-temp-attachment-gate]
---

Context: [context/viewer.md](../context/viewer.md).

RLVa keeps a **blocked-object list**: objects whose every command is refused
with `RLV_RET_FAILED_BLOCKED`, *except* a remove or a `@clear`, which are always
let through so a block can never strand a restriction on the agent.

The intake ([[viewer-rlv-command-intake]]) deliberately skipped this, and
`RlvOutcome` deliberately did **not** gain a variant for it, because the list
has exactly one producer in the reference and this viewer has none of it. That
producer is `RlvHandler::onExperienceAttach`: an experience the user has not
approved rezzes a **temporary attachment** on them, and RLVa refuses to be
commanded by it. Implementing the refusal path with nothing able to add an entry
would have been an unreachable branch.

## What it needs before it means anything

- **[[viewer-experience-event-stream]]** — the `ExperienceEvent` message with
  `Permission == 4` (Attach) is the only thing in the protocol that says an
  experience attached something, and it carries the experience id and the
  object's *name*;
- **[[viewer-rlv-temp-attachment-gate]]** — every step here asks "is this object
  a temporary attachment": the approval test, the resolution filter, and the
  detach hook that unblocks.

## Scope once they land

- `RlvSettings::isAllowedExperience(id, maturity)`: three clauses, and all three
  must hold — temporary attachments may interact with RLVa at all
  (`RLVaEnableTemporaryAttachments`), the user's minimum maturity is **set** and
  the experience's maturity is at least that (a threshold of 0 allows
  *nothing*, which is the reference's default and is easy to invert), and the
  experience is not in the blocked list. Two new settings for the roster in
  `sl-viewer-world-api::rlv`: `RLVaExperienceMaturityThreshold` (0–3, mapped
  onto PG / Mature / Adult) and `RLVaBlockedExperiences` (a `;`-separated list
  of ids, compared **case-sensitively** as strings — a reference quirk worth
  keeping so a list copied between viewers behaves the same);
- the list itself: entries of `(id, name, added-at)`, where the id starts
  **null** because the attach event only names the object. Resolving it needs
  the `AttachmentResources` capability (`Command::RequestAttachmentResources`
  already exists) — match the report's temp attachments by name, fill the id in,
  and immediately `@clear` that object;
- `RlvOutcome::FailedBlocked`, and the refusal in `RlvState::apply` ahead of
  everything else *except* `RlvParam::Remove` and `RlvParam::Clear`;
- expiry, in the pass [[viewer-rlv-command-intake]] already runs: an entry still
  unresolved after five minutes is dropped, and a temp attachment detaching
  unblocks its id.

The reference's console strings and the `RlvStrings::getStringFromReturnCode`
suffix for the new outcome come with it, so the RLVa console names the refusal
rather than falling through to its "failed" wildcard.

Reference (Firestorm, read-only): `rlvhandler.cpp`
(`addBlockedObject` / `isBlockedObject` / `removeBlockedObject`,
`getAttachmentResourcesCoro`, `onExperienceAttach`, the `processCommand` guard
at L462 and the blocked-object sweep in `onGC`), `rlvcommon.cpp`
(`RlvSettings::isAllowedExperience`).

## Done

**The list and the refusal live in `sl-rlv`** (`blocked.rs`).
`RlvBlockedObjects` holds `(id, name, added-at)` entries, the id `None` until
the attachment report names it; `RlvState` owns one, and `RlvState::apply`
answers `RlvOutcome::FailedBlocked` ahead of everything else, the
blocked-keyword check included, for every command of a blocked object but a
remove or a `@clear`. `RlvExperiencePolicy` is `isAllowedExperience`: the three
clauses, the threshold mapped 0 → nothing, 1 → General, 2 → Moderate, anything
else → Adult (a negative value too, as in the reference), and the blocked list
compared as text, case and all.

**Correction to the plan above: the reference's default threshold is 2
(Moderate), not 0.** `settings.xml` ships `RLVaExperienceMaturityThreshold = 2`
and `RLVaBlockedExperiences = bfe25fb4-222c-11e5-85a2-fa4c4ccaa202`; both
defaults are those. A threshold of 0 still allows nothing, as the plan said.

**The viewer's feed** (`sl-viewer-rlv/src/blocked.rs`, in the intake's chain
just ahead of `take_rlv_owner_say`): an `ExperienceEvent` with permission
Attach waits for its experience's rating, asked once over `GetExperienceInfo`
(and taken from any `ExperienceInfo` reply another window asked for); a
refused one blocks the object's name and asks for `AttachmentResources`; the
report's first scripted attachment matching a waiting name, and not known to
be anything but a temporary attachment, is named, `@clear`ed and logged to the
console. As in the reference, one report resolves one entry, and an entry
unnamed after five minutes is dropped.

**Unblocking on detach** is the intake's expiry pass: a blocked object that
holds nothing is watched like a restricting one, and dropped from the list
once it has been gone from the object mirror for the usual three checks, with
the teleport purge excused. The reference does it in its detach hook; this
viewer has no detach event, and the expiry pass is already where an object
coming off is noticed.

The settings are read when an attach is decided, rather than once at start-up
as `RlvSettings::initClass` does, so a change takes effect without a restart.
They are in the debug-settings editor only; the reference has no other UI for
them either. The console names the refusal `blocked object`, the reference's
`getStringFromReturnCode` word.

## Verified

Unit tests in `sl-rlv` (the threshold mapping, the policy's clauses and
case-sensitive list, resolution by name and one at a time, skipping a streamed
non-temporary attachment, expiry, the remove / `@clear` exemption, and the
refusal ahead of a disabled keyword) and `sl-viewer-rlv` (waiting for and
asking for a rating once, an allowed experience blocking nothing, reading the
report, clearing and refusing the named object).

The fake-grid tier `an_unapproved_experiences_attachment_is_not_obeyed`
(`sl-viewer-rlv/tests/fake_grid_rlv_commands.rs`) runs it end to end: a
temporary attachment restrains the viewer, the grid reports over UDP that its
General-rated stranger experience attached it, the viewer fetches the rating
over `GetExperienceInfo`, blocks the name and asks the grid for the attachment
report; once the report names the object its restriction is cleared, its next
command is refused (echoed `blocked object`) while a collar's is obeyed, a
Moderate experience's attachment blocks nothing, and the block is lifted when
the grid kills the attachment. The one stand-in is the attachment report's
content: the fake grid lists only attachments running a script, which a test
can put in a prim only through a scenario, so the report naming the object is
written into the app beside the grid's real (empty) answer.

Not verified live: it needs an experience that attaches a temporary
attachment, on land where that experience runs.
