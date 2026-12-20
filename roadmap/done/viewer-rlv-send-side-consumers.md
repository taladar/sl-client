---
id: viewer-rlv-send-side-consumers
title: RLV — make the viewer's send paths ask the RlvActions façade
topic: viewer
status: done
origin: found while wiring viewer-menu-touch-object (2026-09-27)
refs: [viewer-rlv-enforce-send-side, viewer-menu-touch-object,
  viewer-automation-ground-aim]
---

Context: [context/viewer.md](../context/viewer.md).

[[viewer-rlv-enforce-send-side]] built `sl_rlv::RlvActions`, the reference's
`RlvActions` façade. It answers `can_touch`, `can_interact`, `can_edit`,
`outgoing_chat`, the teleport, sit, economy and IM checks, and more. Its own
"Verified" section closes with the gap this task is for: *still no consumer in
the workspace*. On 2026-09-27 that is still true. Outside `sl-rlv`, nothing
calls `RlvActions`, and no viewer crate tests an `RlvBehaviour::Touch*`,
`Interact`, `Edit` or `Sendchat` directly either.

So an RLV restriction a worn object sets is parsed and stored, and never
honoured on the way out. `@touchall`, `@fartouch`, `@edit`, `@sendchat`,
`@tplm` and the rest change nothing the user can do. The reference asks at
every choke point, for example `enable_attachment_touch` and
`handle_object_touch`, which both call `RlvActions::canTouch`.

What this needs:

- One `RlvActionSource` implementation over the viewer's world:
  `ObjectState` for link roots and attachment kinds, `AvatarState` for
  positions, the seat, and the open IM sessions.
- Every send path asks the façade before it writes its `SlCommand`, and the
  matching menu entry greys out when the façade says no. The paths are touch
  (a click, the object pie, the attachment pie, and the inventory's worn-object
  Touch from [[viewer-menu-touch-object]]), edit, rez, sit, teleport, chat and
  IM, pay and buy.
- A test per path that a held restriction refuses the command and greys the
  entry.
- The **double-click teleport** (`double_click_teleport.rs`) is one of the
  teleport paths, and the one with its own check: the reference asks
  `RlvActions::canTeleportToLocal` (`@tplocal`, `@sittp`) before it teleports,
  and says so with the `AutoPilot` blocked notice
  ([[viewer-automation-ground-aim]] brought the rest of its rule over and
  left this here).

The façade puts each check at a choke point so there is one answer. The
wiring should keep that: one gate per command family, not a copy of the check
at every call site.

## Done (2026-12-20)

- `sl-viewer-world-api/src/rlv_gate.rs` is the one gate: `RlvGate` (a
  `SystemParam` of optional resources, so it allows everything with no
  `RlvSession` or nothing held) implements `RlvActionSource` over
  `ObjectState`, `AvatarState`, the seat and `OpenImSessions`, and answers
  each family once (`allows_teleport_to`, `chat_commands`,
  `outgoing_im_text`, `allows_start_im`, `check_give_to`,
  `allows_delete_or_return`, …). `RlvRefusals` pairs it with `Commands`
  for the paths that raise a notice.
- Refusal notices: `RlvBlocked(RlvNotice)` is triggered and
  `sl-viewer-rlv`'s observer raises the new Tip templates
  `RLVaBlockedTeleport`, `RLVaBlockedAutoPilot`, `RLVaBlockedShare`,
  `RLVaBlockedStartIm` and `RLVaBlockedStartConference` (the reference's
  `RlvUtil::notifyBlocked` with its `blocked_*` strings).
- Touch, sit, stand, edit, build, wear, delete, buy and drop: the object,
  attachment and land pies (`rlv_pie.rs`) grey the entry and refuse a
  pick; HUD clicks, the menu bar's Sit Down / Stand Up / Build, the Stand
  button and the inventory's worn-object Touch ask the same.
- Edit: objects `@edit` / `@editobj` forbid are pruned from the selection
  before the wire diff, whatever selected them; the Delete key and a
  Shift-drag copy ask `rlvCanDeleteOrReturn`.
- Rez: inventory drag into the world, Restore to World and the Create
  tool ask `@rez` / `@interact`.
- Teleport: world map, minimap, search, radar, profile, About Land,
  landmarks, SLURLs and the teleport Retry ask `canTeleportToLocal` /
  `canTeleportToLocation` / `canTeleportViaLandmark`; double-click teleport
  asks `canTeleportToLocal` with the `AutoPilot` notice.
- Chat: the chat bar and the Nearby tab send what `outgoing_chat` decides
  (clamped, blocked, or redirected and shouted on its channel);
  `@redirchat` stops the typing announcement.
- IM: `@sendim` / `@sendimto` replace the text with `blocked_sendim`;
  `@startim` refuses a new conversation (an open one goes on) and a
  conference with any invitee refused; group chat does not join the
  session; `@setgroup` holds the active group.
- Give and pay: share picks and drops onto an avatar ask `@share`;
  profile Pay and object Buy ask `@pay` / `@buy`.
- Movement: `@fly` refuses take-off and lands an avatar in the air,
  `@jump` stops the ascend outside flight, `@temprun` the run.
- Tests: the gate's own (`rlv_gate/tests.rs`: families, chat, IM, open
  sessions, notices), the pie verdicts, and the object, attachment and
  land pies greying without their RLV key.

Not done, by decision:

- No per-path system test or fake-grid e2e stage; the tests sit at the
  gate and the pies.
- Detach and attachment locks are [[viewer-rlv-enforce-forced-actions]];
  Take, the hover cursor and gestures are not gated (the viewer plays no
  gestures yet); teleport home and paying an object do not exist yet.
- A conference IM is filtered whenever `@sendim` / `@sendimto` is held,
  since the viewer keeps no participant list; the reference checks each
  participant. The conference refusal names the refused invitee, which
  the reference leaves unformatted.
- The teleport check sits at each call site through the shared gate, not
  in `sl-viewer-intents`, which would have pulled the world API into
  `sl-viewer-media`'s closure.
