# Groups

A group is founded with `CreateGroupRequest`, joined with `JoinGroupRequest`
(or an invitation, dialog 3, answered with dialog 35 or 36), left with
`LeaveGroupRequest` and emptied with `EjectGroupMemberRequest`. Its profile,
roles, members, titles and notices are read with requests of their own; a
notice is posted as an instant message (dialog 32). What each avatar is
told of a membership arrives as `AgentDataUpdate` (the active group) and
`AgentGroupDataUpdate` (every membership), and a drop as `AgentDropGroup`.
Second Life adds three capabilities: `GroupMemberData` (the roster),
`GroupAPIv1` (bans) and `AcceptGroupInvite` / `DeclineGroupInvite` (an
invitation kept while the invitee was away).

Measured on 2026-10-14 by the conformance case `groups`: avatar **A** owns
the census group and does what an owner does; avatar **B** is the member it
acts on and goes away three times. Two runs on aditi (Mauve) and two on the
local OpenSim (Groups V2); no answer changed between two runs of a grid, and
every run is held to them (**held**). The fake grid imitates each
(`sl-fake-grid`'s `groups` module, a field of `GroupsPolicy` per divergence)
but group chat, holding a census group of its own from its start, and the
same case holds both of its flavours to these answers offline.

A role's powers are written as the hex of the `GP_*` bitfield; a group's
name and the avatars' names are left out.

Second Life's Everyone and Officers roles carry bit 52 (`0x10000000000000`)
since some time between 2026-10-14 and 2026-12-03. The reference names no
power there: its `roles_constants.h` lists bit 52 and above as "known holes".
OpenSim's roles do not have it.

## Founding

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| the founder is told (**held**) | `CreateGroupReply` taken, **no text**; two balance updates "You paid Governor Linden L$100." (type 1002) | `CreateGroupReply` taken, "Group created successfully"; **the new group becomes the active one**, and a membership list follows |
| what it costs (**held**) | **L$100** | nothing |
| the new group's profile, read by the founder (**held**) | **1 member, 2 roles**, the founder's title "Member" and powers `0x10080018010000` (those of everyone) | 1 member, 3 roles, the founder's title "Owner of …" and the owners' powers |
| its roles (**held**) | Everyone (title "Member", `0x10080018010000`), Officers ("Officer", `0x11ccfffffff8ce`), Owners ("Owner", **every bit**, `0xffffffffffffffff`) | Everyone ("Member of …", `0x390018010000`), Officers ("Officer of …", `0x1fdffff7ff8ce`), Owners ("Owner of …", `0xffffffffffffe`) |
| its members over UDP (**held**) | **none** (a count of 0 and one block naming nobody) | the founder |
| its role members (**held**) | the founder in the owners' role only | the founder in the owners' role and in the Everyone role |
| its titles (**held**) | "Member" and "Owner", Owner worn | "Everyone" and "Owners", Owners worn |
| the founder opens the new group's session at once (**held**) | **refused** "unverified", as a non-member's start, and so until the founder logs in again (2026-12-08; see [the chat chapter](chat.md#a-line-in-a-group-session)) | taken |
| the founder opens it after logging out and in again (**held**) | taken | taken |
| B joins the new group and opens its session, before the founder's new login and after it (**held**) | **taken** both times: only the founder waits (2026-12-09) | taken |
| a name of 36 characters (**held**) | founded, **cut to 35**, and charged | founded as it is |
| the founder leaves, the only member (**held**) | alerts "0 users remain in group. Group will be disbanded by nightly cleanup." and "You have left the group '…'."; the leave taken; `AgentDropGroup` **over the event queue** (since December 2026; in October nothing more) | the leave taken; `AgentDropGroup`; no active group; a membership list without it |

Second Life's profile and roster of a group read like a cache: the profile
of the census group, with two members, says 1 member and 2 roles to
everyone, and names the reader's title and powers as a member's even to an
outsider. Its member count is not the group's and does not follow it: it said
1 in October, and 3 in December, minutes after a third member had left and
while `GroupMemberData` listed two. The census holds that count on Second
Life as anything, and the rest of those profiles as before.

## Membership

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| B leaves: B is told (**held**) | alert "You have left the group '…'."; the leave taken; `AgentDropGroup` **over the event queue**; two failed balance updates | the leave taken; `AgentDropGroup` over UDP; no active group; a membership list without it |
| … A is told (**held**) | nothing | nothing |
| an outsider reads the profile (**held**) | as a member does, stale | the profile, its own title empty and powers 0 |
| … the roles (**held**) | nothing | every role |
| … the members (**held**) | none | every member |
| A edits the charter: who is told (**held**) | nobody; an outsider reads the new charter at once | the same |
| B joins: B is told (**held**) | alert "You have been added to the group."; the join taken | the join taken; **the group becomes B's active group**; a membership list |
| … A is told (**held**) | nothing | nothing |
| the members over UDP (**held**) | **none** | both, with titles, powers and "Online" |
| the members over `GroupMemberData` (**held**) | both, with titles, powers and "Online" | both, the same as over UDP |
| B makes it its active group, and none (**held**) | `AgentDataUpdate` naming it, title "Member"; then none; a membership list each time | the same, title "Member of …" |

The alerts of a join and a leave do not always come. On 2026-12-09 B
joined, opened the session of and left the fresh group straight before
leaving the census group: the leave was taken and told over the event
queue, but its alert "You have left the group '…'." did not come, in two
runs out of two. With the same step moved straight before B joining the
census group, the join's alert did not come instead. The fresh group's own
alerts came every time. So the census does that step where no join or
leave of B's follows it closely, and a client must not take a missing alert
for a refused join or leave: the `AgentDropGroup` and the join's reply are
what say so.

## Roles and titles

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| A makes a role: the grid's id for it (**held**) | its own, not the one sent | its own, not the one sent |
| A makes, changes, assigns, unassigns and deletes a role: who is told (**held**) | nobody | A, each time, an `AgentDataUpdate` of its active group; B nothing |
| the role members once B is in the role (**held**) | A in the owners' role, B in the new role — **no Everyone pairs** | the same with each in the Everyone role too |
| B's titles while in the role (**held**) | "Member" (worn) and the role's title | "Everyone" and the role's **name**, the role worn |
| B wears the role's title: B is told (**held**) | an `AgentDataUpdate` with no active group (the group is not B's active one) | the same |
| … A's roster then (**held**) | none over UDP | B with the new title and the role's powers |

## Notices

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| A posts a notice: B is sent (**held**) | dialog 32 **from A's id** with the group flag, A's name, not kept, no region, `subject\|body`, a bucket of 19 bytes (no inventory, the group's id) | dialog 32 **from the group's id**, A's name, **marked kept**, no region, the same text and bucket |
| … A is sent (**held**) | the same notice — **under another id**: each recipient's message has an id of its own | the same notice under the same id, the notice's |
| the notice list, 10 s later (**held**) | the notice, A's name, the subject, a time | the same |
| B asks for the notice again (by the listed id) (**held**) | dialog **37** (`IM_GROUP_NOTICE_REQUESTED`) from A's id, the sender's name **an id**, under yet another id | dialog 37 from the group, A's name, under the notice's id |
| B stops taking notices; A posts (**held**) | B is sent nothing; A still is | the same |
| a notice with a notecard (**held**) | a bucket of 32 bytes: inventory 1, type 7, the group, the item's name; listed with an attachment of type 7 | the same |
| a group without notices, listed | one entry of no id, "No notices." (seen once, on a group founded that run) | not seen |
| a list that outgrows a packet | not seen | **several** `GroupNoticesListReply` messages, each with a share of the notices (the census group's 33 notices came as three, 2026-12-08) |

OpenSim builds one `GroupNoticesListReply` holding every notice. Its UDP
layer cuts a packet that is too big into several (`Packet.ToBytesMultiple`),
and each piece goes out as a complete message. So a reply is a share of the
list, not the whole list. The census joins every reply it reads at once, each
notice once.

## Accounts and proposals

| request | Second Life | OpenSim |
| --- | --- | --- |
| summary, details, transactions of the current week (**held**) | answered: 7 days, interval 0, dates given, balance 0, 2 members taxed, no entries | **nothing** |
| active proposals, vote history (**held**) | answered: none | **nothing** |

## Ejection

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| A ejects B: A is told (**held**) | a message from A to A, "… has  been ejected from '…' by ….", and the ejection taken | the same without the doubled space |
| … B is told (**held**) | a message "You have been ejected from '…' by …."; two failed balance updates; **nothing else, then or 20 s later** — no drop, no membership list | the message; `AgentDropGroup`; no active group; a membership list |

## Invitations

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| the invitation as B is sent it (**held**) | dialog 3 from the group, **A's user name**, its own id, no region, "… has invited you to join a group.\nThere is no cost to join this group.\nGroup:\n…: &lt;charter&gt;", a bucket of 20 bytes: fee 0, the Everyone role | dialog 3 from the group, A's name, its own id, a region, "… has invited you to join a group called …. There is no cost to join this group.", the same bucket |
| … A is told (**held**) | nothing | nothing |
| B declines: who is told (**held**) | nobody | nobody |
| B accepts: B is told (**held**) | alert "You have been added to the group."; the join taken; the group made active; a membership list | a message box from "Groups", "You have been added to the group."; the group made active; a membership list |
| … A is told (**held**) | nothing | nothing |
| an invitation to a member (**held**) | **sent**, as any | **not sent** |

## Bans

Second Life only: OpenSim grants no `GroupAPIv1`.

| behaviour | Second Life |
| --- | --- |
| the list, read with a GET (**held**) | `200`, `{ban_list: {}, group_id}` — the `group_id` **a string** |
| a ban, POSTed (**held**) | `201` with the text "Created", not LLSD; nobody told |
| the list then (**held**) | B, with a `ban_date` |
| B, banned, joins (**held**) | alert "This group has banned you from joining."; the join refused |
| A invites B, banned (**held**) | A: alert "Some residents have not been sent an invite due to being banned from the group."; B: nothing |
| an unban (**held**) | `200` with the text "OK"; nobody told; the list empty again |

The census bans B only once B is out: what a ban does to a member is not
measured. The reference ejects a member it bans as well.

## An invitation kept for an avatar that is away

B logs out and A invites it; A is told nothing on either grid (**held**).
B comes back three times and answers each way.

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| what B is sent unasked (**held**) | nothing of it | nothing of it |
| asked with `RetrieveInstantMessages` (**held**) | the invitation, kept, under its own id, no region | the same with a region |
| accepted over UDP with that id (**held**) | taken: as a live accept | taken |
| read as our client reads (`RequestOfflineMessages`) and accepted as it answers (**held**) | read over the capability, as from the group (its `asset_id`), no id; accepted through `AcceptGroupInvite`: taken, as a live accept | read over UDP (no capability), accepted over UDP: taken |
| read over `ReadOfflineMsgs` (**held**) | dialog 3, `from_agent_id` **A** (not the group), `from_group` false, `asset_id` **the group**, `transaction-id` nil, the bucket, kept | no such capability |
| declined through `DeclineGroupInvite` (`{group}`) (**held**) | `200`, `{success: true}`; nobody told; nothing kept afterwards | no such capability |

So an invitation read over the capability names its group only in
`asset_id`, and can be answered only through the capabilities — which take
an invitation however it was read (the first runs accepted one read over
UDP through `AcceptGroupInvite`).

OpenSim keeps nothing for an away avatar after one of its regions restarts,
until the whole simulator process restarts. Its `OfflineIMRegionModule`
subscribes to the message transfer module's undelivered-message event only
for the first region it is loaded into. Then `RemoveRegion` drops that
subscription when any region goes away. After a region restart, an
invitation, a notice or an IM to an away avatar is still handed to the
transfer module, which reports it undelivered, and nothing stores it. The
census's runs after the estate census restarted `Default Region` on
2026-12-07 read "nothing" here. The local OpenSim carries a fix: subscribe
once, and unsubscribe only when the last region goes. A stock OpenSim does
not have it.

## A deed by the owner

The owner rezzes a cube, sets it to the group and deeds it.

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| the group set (**held**) | taken; no alert | the same |
| a deed of the cube **not shared** with the group (**held**) | **ignored**: the owner stays A, nothing said | taken: the group owns it; base `0x00092000`, owner `0x00082000` |
| a deed once shared with the group (move, modify, copy) (**held**) | taken: the group owns it; base and owner `0x00082000`, group and everyone 0 | (taken already) |
| the owner moves it (**held**) | taken | taken |
| a member without the power moves it (**held**) | refused: alert "Can't reposition -- permission denied" | refused, nothing said |
| the owner takes it to its Trash, under the group (**held**) | taken: the item in A's **Trash**, owned by A | taken: the item in A's **Lost And Found**, owned by A |

The reference viewer offers a deed only for an object shared with the
group (`LLPanelPermissions`), which is why Second Life's silence was never
seen there. A deed without the power is in [Building](building.md).

## What the viewer does with it

- **The Groups list asks for the memberships again** each time it comes
  into view: Second Life tells an ejected member nothing it could act on.
- **The group profile offers what the membership grants**: its notice
  compose area and its role and identity edits follow the powers the
  agent's own `AgentGroupDataUpdate` states, as the reference's
  `LLAgent::hasPowerInGroup` does, never the profile's `PowersMask`. Second
  Life's profile names everyone's powers even to the founder (above), so
  until 2026-12-16 a founder there was offered no notice to post.
- **A re-requested notice** (dialog 37) fills the notice panel and raises no
  toast, on both grids.
- **Empty answers** — a roster, a role list or a notice list of one entry
  naming nobody — read as empty.
- **A notice list is the union of its replies**: the Notices tab adds each
  `GroupNoticesListReply`'s notices to the ones it holds and skips those it
  already lists (`LLPanelGroupNotices::processNotices`). Before 2026-12-08 it
  replaced the list on each reply, so a group whose list OpenSim split showed
  only the last share.
- **A kept invitation is answered over the capabilities** where the region
  grants them, over UDP otherwise, and a refusal is logged.
- **The kept messages are read over `ReadOfflineMsgs`** where the region
  grants it and both answer capabilities; an invitation read that way names
  its group from `asset_id`, as the reference reads it, and the census's
  second away round reads and accepts as the viewer does.
- **Bans** are read and changed over `GroupAPIv1` (`Command::RequestGroupBans`,
  `BanGroupMembers`, `UnbanGroupMembers`, `Event::GroupBans`); the panel is
  `viewer-social-group-extras`, as are a founding dialog that warns of the
  35-character cut and the L$100, and a money tab that tolerates OpenSim's
  silence.

## Not measured

- Group chat: measured in [Group and conference
  sessions](chat.md#group-and-conference-sessions).
- A ban of a member.
- A join fee, a closed group, an invitation to a role other than Everyone.
- Accepting a notice's attachment (`viewer-group-notice-attachments`).
- Land deeded to a group, contributions, and a group with money.
- Proposals that exist: Second Life lists none and offers no way to start
  one any more.
