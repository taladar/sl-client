# Profiles and display names

A profile is read over UDP with `AvatarPropertiesRequest` — answered by
`AvatarPropertiesReply`, `AvatarInterestsReply` and `AvatarGroupsReply` —
and with three generic messages: `avatarpicksrequest`, `avatarnotesrequest`
and `avatarclassifiedsrequest`. It is written with `AvatarPropertiesUpdate`,
`AvatarInterestsUpdate` and `AvatarNotesUpdate`; picks and classifieds have
messages of their own. Second Life adds `AgentProfile` (the whole profile in
one GET, and PUTs of any part of it), `UploadAgentProfileImage`,
`SearchStatRequest` (a classified's click counts) and `SetDisplayName`;
both grids serve `GetDisplayNames`.

Measured on 2026-10-15 by the conformance cases `profiles` (`2av`: avatar
**A** reads and writes, avatar **B** is the other avatar) and
`display-names` (`2av`). Two runs on aditi (Mauve) and two on the local
OpenSim (`UserProfilesModule`) per case; no answer changed between two runs
of a grid, and every run is held to them (**held**). The fake grid imitates
each grid's profiles and display names, and both cases hold its two flavours to
them offline.

The avatars' texts are named by what the census wrote, and an avatar's own
text only by its length; dates are written `d/dd/dddd`. A pick's `User` is
named "the parcel's name" where it is the name of the parcel A stands on, and
an answer's legacy names by whose they are, since these are the land's and the
account's, not the grid's.

## A generic request is NUL-terminated

Both grids answered **none** of the three generic requests until the
census sent them as the reference packs them: the method name and every
parameter NUL-terminated (`addString`). Without the terminator neither grid
answered; with it, both answer every one. The old belief that OpenSim
ignores the picks, notes and classifieds queries was this.

## Reading a profile

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| A asks for B's profile over UDP (**held**) | properties (`BornOn` as `d/dd/dddd`, `CharterMember` one byte `1`, flags `0x11`: online and published), interests (all empty) and groups (B's, in one or more `AvatarGroupsReply`) | properties (`CharterMember` empty, flags `0x10`) and interests; **no groups** |
| … B is told (**held**) | nothing | nothing |
| A reads B's profile over `AgentProfile` (**held**) | `200` and every key: `allow_publish`, `allowed_maturity`, `charter_member` (an integer), `customer_type` ("Base"), `display_name`, `display_name_next_update`, `fl_about_text` and `sl_about_text` (`undef` where never written), both image ids, **`groups` empty** although UDP lists them, `home_page`, `id`, `identified`, `is_display_name_default`, the legacy names, `mature_profile`, `member_since` (a date), `notes`, **`partner_id` as a string**, `picks`, `preferred_maturity`, `title`, `transacted`, `username`; **no `online`** and **no `hide_age`** | no capability |
| A reads its own over `AgentProfile` (**held**) | the same keys **and `online`** | no capability |
| the web profile URL in the login response (**held**) | none | none |

## Writing one's own profile

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| `AvatarPropertiesUpdate`: A is told (**held**) | nothing | **the profile and interests again**, unasked |
| … read back over UDP and the capability (**held**) | both texts as sent, both roads | as sent |
| a `PUT` of one key (`sl_about_text`) (**held**) | `200`, no body; read back as sent over both roads | no capability |
| a `PUT` of two keys (**held**) | `200`; **both taken** | no capability |
| a `PUT` of `hide_age` (**held**) | `200`, but **never read back**: the answer still has no `hide_age`, to A or to B | no capability |
| a text of 1000 bytes over the capability (**held**) | kept whole over the capability; **cut to 500 bytes** over UDP | no capability |
| `AvatarInterestsUpdate` (**held**) | taken, the mask and the text as sent; nothing told | the same |

## Notes

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| `avatarnotesrequest` for B (**held**) | `AvatarNotesReply`, empty | the same |
| `AvatarNotesUpdate`: read back (**held**) | as sent, over both roads | as sent |
| a `PUT` of `notes` to `{cap}/{B}` (**held**) | `200`, no body; read back over both roads | no capability |
| B is told of either (**held**) | nothing | nothing |

## Picks

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| `avatarpicksrequest`, nobody's picks (**held**) | an empty `AvatarPicksReply` | the same |
| `PickInfoUpdate` of a new pick (**held**) | the list and the pick's `PickInfoReply`, **unasked**; the pick's `User` is "Governor Linden" — on the Governor's land and on a group's sandbox in Bonifacio alike (2026-12-06), so not the parcel's owner — its position as sent (zero), no region name | the same two; `User` is the parcel's **name**, the position the agent's, a region name |
| `pickinforequest` (**held**) | the `PickInfoReply` | the same |
| the pick in `AgentProfile` (**held**) | `{description, enabled, grid_x, grid_y, id, name, parcel_id, parcel_name, region_name, region_x/y/z, slurl, snapshot_id}` | no capability |
| an edit (**held**) | the list and the pick again, unasked | the same |
| B asks for A's picks and the pick (**held**) | both | both |
| `PickDelete` (**held**) | **nothing** said; a later list is empty | **the empty list, unasked** |

## Classifieds

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| `avatarclassifiedsrequest` (**held**) | the `AvatarClassifiedReply` list | the same |
| a listing for L$0 (**held**) | **refused**: alert "Invalid price for listing, classified not published."; never readable | taken; nothing said |
| a listing for L$50 (**held**) | taken: **charged L$50** (two balance updates "You paid Commerce Linden L$50.", type 1103), its `ClassifiedInfoReply` and a `classifiedclickthrough` (counts 0), **unasked** | taken, free; nothing said |
| `ClassifiedInfoRequest` (**held**) | the record (estate 1, no region name, no parcel name, flags `0x0`, **no expiry**) and a `classifiedclickthrough` | the record (estate 0, region and parcel names, flags `0x4`, an expiry after the creation) |
| `SearchStatRequest` (**held**) | `200`, the six counters at 0 | no capability |
| an edit (**held**) | the record and the counts again, unasked | nothing |
| `ClassifiedDelete` (**held**) | nothing said; the record is gone | **alert "/Error deleting classified"**; the record stays (a data-layer error in OpenSim's profiles service) |

## Display names

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| `GetDisplayNames` for A, B and an unknown id (**held**) | `200`, `agents` and **`bad_ids` naming the unknown id** | `200`, `agents` only: **the unknown id is left out** | each flavour as its grid |
| a record's keys (**held**) | no `display_name_expires` | every key | each as its grid |
| the user name (**held**) | the SLID (a Resident's first name, else `first.last`, lower case) | **the legacy name**, space and capitals | each as its grid |
| the default display name (**held**) | a Resident's first name, anyone else's legacy name | the legacy name | each as its grid |
| `SetDisplayName` (**held**) | granted | no capability | Second Life's flavour grants it |
| setting a display name | **not measured**: Second Life lets an avatar change it once a week, and the test avatars are not renamed | — | from the reference: `409` "Conflict" over the event queue for a stale old name, `400` for an empty name or one over 31 characters, else `200` with the name, a `DisplayNameUpdate` to the agent and to everybody else in the region |

## The profile image

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| `UploadAgentProfileImage`, first step (**held**) | `200`, `{state: "upload", uploader}` | no capability | Second Life's flavour hands out an uploader |
| … the image (**held**) | `200`, `{state: "complete", new_asset}`; nothing else said | no capability | the same; the image is stored |
| the profile afterwards (**held**) | the field names the new asset over both roads | — | the same |

## What the client does

`Command::RequestAvatarProperties`, `RequestAvatarPicks` and
`RequestAvatarNotes` read the profile over `AgentProfile` where the region
grants it, one GET for all three (a read already out is not sent again),
and over UDP elsewhere; `UpdateProfile` and `UpdateAvatarNotes` PUT. The
capability's answer reads as the UDP replies do: `member_since` as
`M/D/YYYY`, the caption index as the one-byte `CharterMember`, the flags
from the booleans, and `hide_age`, `customer_type` and `online` (left out
where the answer leaves them out). An answer without `online` — Second
Life's for anybody else — is followed by the UDP `AvatarPropertiesRequest`,
as the reference follows it: the reply's online flag joins the capability's
profile (whose texts stay whole), and its `AvatarGroupsReply` stands in for
the capability's empty `groups`; the profile window says "Unknown" until
then. The classified's click counts arrive as
`Event::ClassifiedClickStats`, over `SearchStatRequest` or from Second
Life's `classifiedclickthrough`; a profile image uploads with
`Command::UploadProfileImage`; `Command::SetDisplayName` POSTs a change.

## What the simulator side does

`SimSession` decodes every UDP request and edit above into a typed
`ServerEvent`: `RequestAvatarProperties`, `UpdateAvatarProperties`,
`UpdateAvatarInterests`, `UpdateAvatarNotes`, `UpdatePick`, `DeletePick`,
`GodDeletePick`, `RequestClassifiedInfo`, `UpdateClassified`,
`DeleteClassified` and `GodDeleteClassified`, and the four generic requests as
`RequestAvatarPicks`, `RequestAvatarNotes`, `RequestAvatarClassifieds` and
`RequestPickInfo`. A generic request whose method name has no NUL terminator is
not decoded: it reaches the driver as the verbatim `ClientMessage`, which a
driver imitating either grid leaves unanswered, as both grids do. So is one
whose parameters do not read as the ids the method names.

The replies are `send_avatar_properties_reply` (the charter field as its bytes,
unterminated, so Second Life's one byte `1` and OpenSim's nothing both go out as
measured), `send_avatar_interests_reply`, `send_avatar_groups_reply` (as many
messages as the list takes), `send_avatar_picks_reply`,
`send_avatar_notes_reply`, `send_avatar_classified_reply` (an empty list is one
message with none), `send_pick_info_reply`, `send_classified_info_reply` and
`send_classified_click_through`. Which of them a grid sends, and which it
volunteers after an edit, is the driver's choice: nothing in the session keeps a
profile.

`SimCaps` serves `AgentProfile` the same way. A GET of `{cap}/{avatar}` reaches
the driver as `CapsDispatch::AgentProfileRead`, naming the reader (whose notes
and whose view of the avatar's online state the answer carries) and the avatar;
a PUT as `CapsDispatch::AgentProfileWrite` with the keys it carries
(`AgentProfileWrite`: the texts, the images, the flags, `hide_age`, `notes`). A
path that names no avatar, or a PUT body that is no LLSD map, is answered `400`
there. The driver answers a read with `agent_profile_response`, which writes
Second Life's shape from an `AgentProfileAnswer` (a text never written as
`undef`, the partner as a string, `groups` empty, `online` only where the
answer states it), an avatar it keeps no profile of with
`agent_profile_unknown_response` (`404`), and a write with
`agent_profile_written_response` (`200` and an LLSD `undef`).

## The fake grid

`sl-fake-grid` keeps every avatar's profile, interests, notes, picks and
classifieds for the whole grid and answers them per flavour, every divergence
above a field of its `ProfilesPolicy`: the caption byte, the publish flag, the
groups and the 500-byte cut of a UDP profile; the echo of an edit; where a pick
says it is and whether its delete is answered; what a listing costs and what a
classified records; whether a classified's record and click counts are told;
and OpenSim's failing delete. Two of OpenSim's answers come from its own code
rather than the census: `LLClientView` rates an unrated classified PG (`0x4`)
as it arrives, and the profiles service lists one flagged `2` for seven days
and any other for a year, and misspells the delete's SQL parameter, which is
why no delete ever works. An avatar of a region that is no account, a scripted
or a fixture NPC, is answered as OpenSim's profile module answers one: the
about text and picture a script set (`osNpcSetProfileAbout`,
`osNpcSetProfileImage`), the caption "Non Player Character (NPC)", and an alert
for notes about it.

A census reads accounts that live grids have kept since earlier runs, so the
conformance harness starts its fake accounts as the live test avatars stand:
on Second Life the primary's texts and its notes about the secondary written
empty, on OpenSim an about text of its own and a classified it could not
delete (`ProfileSeed`).
