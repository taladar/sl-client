# Local chat, instant messages and sessions

A viewer's `ChatFromViewer` and a script's `llSay` family come back as the
same message, `ChatFromSimulator`: a type, a source and its kind, an owner, a
name, how audible the line is, where it was said, and its text. A region
answers the speaker nothing else. What it does with a line shows in who is
then sent it.

Measured on 2026-10-13 by two conformance cases.

`local-chat` has avatar **A** speak, own a probe prim and move away, and
avatar **B** stay and give the probe its orders: four runs on aditi (Mauve,
on a parcel that shows its avatars) and four on the local OpenSim. A climbs
in three steps, to 13–19 m, 37 m and 122 m from B. No answer changed between
two runs, and every run is held to 112 answers, and to 61 more where a
script is needed to ask. The probe script says what it is told to on a
channel and says when it has.

`chat-border` stands the two avatars either side of a region border (Ahern's
western one on aditi, the Default Region's eastern one on OpenSim), 8–12 m,
36–40 m and 117–122 m apart: four runs a grid, held to 32 answers.

## What a line says of itself

Both grids, a viewer's line heard by the other avatar and by the speaker,
who is sent its own line back:

| field | a viewer's line | a script's line |
| --- | --- | --- |
| type | the type the viewer wrote | whisper, say, shout by the function; `owner` for `llOwnerSay`; `direct` for `llRegionSayTo`; `debug` for anything on the debug channel |
| source | the agent | the prim, as an object |
| owner | the agent again | the prim's owner (but see OpenSim below) |
| name | the avatar's legacy name | the prim's name; an empty name where the prim has none |
| audible | fully | fully |
| position | where the avatar stands | where the prim stands (but see OpenSim below) |

**A line is never marked less than fully audible, on either grid.** Out of
range it is not sent at all. The one message that is marked *barely audible*
is Second Life's typing notice ([Typing](#typing)).

## A viewer's line

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| how far a whisper, a say and a shout carry (**held**) | 10 m, 20 m, 100 m: a whisper unheard at 12.6 m, a say heard at 18.7 m and unheard at 36.5 m, a shout heard at 37.6 m and unheard at 121.5 m | the same three | the same three |
| measured between (**held**) | the two avatars. A whisper is unheard at 12.6 m with the speaker's camera beside the hearer, and with the hearer's beside the speaker | the same | the avatars, where each last arrived |
| the ranges as the region states them (**held**) | `RegionInfo` carries the chat block: whisper 10 m, say 20 m, shout 100 m, offsets 0, flags 0 | `RegionInfo` carries none ([`SimulatorFeatures`](region-arrival.md) states them) | as the flavour's grid |
| a line of a type no viewer sends — 3, `debug`, `region`, `owner`, `direct`, 10, 255 (**held**) | dropped: nobody is sent it, not the speaker | passed on as sent to **the whole region**, the `owner` and `direct` types to everybody: heard at 126 m | as the flavour's grid |
| a say on channel 1, −1, 2 000 000 000 and the lowest there is (**held**) | no avatar is sent it | no avatar is sent it | no avatar is sent it |
| … and a script listening there | hears channel 1; **not channel −1** | hears both | as the flavour's grid |
| a line on the debug channel (**held**) | passed on **as the type it was sent as**, as far as that type carries: a say heard at 12.6 m and unheard at 36.5 m. A listening script hears it | passed on **as a debug line** to the whole region, whatever it was sent as: heard at 126 m. A listening script hears it | as the flavour's grid |
| a line with no text (**held**) | passed on, empty | passed on, empty | passed on, empty |
| a long text (**held**) | the text and the speaker's name together come to **1151 bytes** at most: 1100 bytes arrive whole, 2000 and 3000 are cut — one byte shorter for the avatar whose name is one byte longer — and never inside a character | cut to **1000 characters**, and what is sent of those to 1023 bytes: 1023, 1024, 1100, 2000 and 3000 bytes arrive as 1000; 1200 bytes of two-byte characters as 1022 | as the flavour's grid |
| a line break and a tab, spaces at the end, an emote (**held**) | as sent | as sent | as sent |
| twenty lines in a second (**held**) | all twenty | all twenty | all twenty |

Second Life's cut looks like what fits one packet: the name and the text
share it. A viewer need not care which rule applies — the reference never
sends more than 1023 bytes — but it must show what arrives, cut or not.

## Typing

A typing notice is a line of the type `start typing` or `stop typing`.

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| who is sent a start and a stop, standing together (**held**) | the other avatar and the typist itself | the same | the same |
| a stop with no start before it (**held**) | passed on | passed on | passed on |
| a start that carries text (**held**) | passed on as a typing notice | the same | the same |
| a start on channel 5 (**held**) | nobody is sent it | nobody is sent it | nobody is sent it |
| how far (**held**) | **fully audible** within a say's reach (12.6 m, 18.7 m); **barely audible** past it and within a shout's (36.5 m); not sent beyond (121.5 m) | the whole region, fully audible: at 126 m as at 2 m | as the flavour's grid |

The reference viewer shows nothing of a notice that is not fully audible,
and neither does ours now: a resident sixty metres off is not "typing" at
anybody. A stop is taken however it is marked, so a typist who walks out of
earshot in the middle of a line does not stay typing.

## A script's lines

What a *script* hears of another's lines, and what its dialogs and
instant messages become, is [LSL scripts][lsl-comms].

[lsl-comms]: lsl.md#chat-listens-dialogs-and-link-messages

The probe prim stands beside B; its owner A is the one that moves away. Both
fake flavours are held to the table on every test run: OpenSim's flavour
states a script's line as its `ChatModule` does (`ChatPolicy::object_lines`),
the shout and the region say without an owner, the owner-say from the prim
at the middle of the region, and every line cut at 1000 characters.

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| `llWhisper`, `llSay`, `llShout` on channel 0 (**held**) | the three types, the three ranges an avatar's lines have: whisper unheard at 12.6 m, say heard at 18.7 m and not at 36.5 m, shout heard at 36.5 m and not at 121.5 m | the same types and ranges — but **`llShout` names nobody as the owner** |
| `llRegionSay` on channel 0, and on channel 5 (**held**) | no avatar is sent either | the same |
| `llOwnerSay` (**held**) | the owner alone, anywhere in the region (121.5 m); type `owner`, the owner as owner, said at the prim | the owner alone, anywhere (126 m); type `owner` — but the **prim itself as owner** and **the middle of the region** (128, 128, 30) as where it was said |
| `llRegionSayTo` an avatar on channel 0 (**held**) | that avatar alone, anywhere in the region; type `direct` | the same |
| `llRegionSayTo` an avatar on channel 5, and on the debug channel (**held**) | nothing | nothing |
| `llWhisper`, `llSay`, `llShout`, `llRegionSay` on the debug channel (**held**) | a line of the type `debug` to **everybody in reach, the owner or not**; the reach is one for all four — heard at 18.7 m, unheard at 36.5 m | a `debug` line to the whole region (126 m); `llShout` and `llRegionSay` name nobody as the owner |
| `llSay(0, "")` (**held**) | an empty line | an empty line |
| a line of 1500 bytes (**held**) | the first 1024 | the first 1000 |
| a prim with no name (**held**) | an empty name | an empty name |

OpenSim's odd `llOwnerSay` is its broadcast path (`ChatModule.OnChatBroadcast`),
which states the source as the owner and the region's middle as the place.
A viewer that draws a beam from a speaking object, or keys a mute on the
owner, gets neither right there.

## Across a border

Both grids carry a line over a region border, by the same ranges, measured
to where the hearer stands in the next region.

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| a say 8–12 m away over the border, a shout at 36–40 m (**held**, each way) | heard | heard | heard |
| a whisper at 7.5–12.4 m (**held** as "heard just when within 10 m") | as within a region | as within a region | as within a region |
| a say at 36–40 m, a shout at 117–122 m (**held**) | unheard | unheard | unheard |
| where the line says it was said (**held**) | in the **hearer's** region's coordinates — a point outside that region | in the **speaker's** region's coordinates | as the flavour's grid |
| which circuit carries it | not told apart by a client; the coordinates are the hearer's region's | the **child circuit** the hearer's viewer holds to the speaker's region | Second Life's flavour says it from the hearer's region, OpenSim's down the child circuit |
| typing, within a say's reach (**held**) | fully audible | fully audible | as the flavour's grid |
| typing at 36–40 m | mostly nothing: of the four times it was asked in two runs it came once, barely audible | fully audible (**held**) | Second Life's flavour sends none |
| typing at 117–122 m (**held**) | nothing | fully audible | as the flavour's grid |

OpenSim's neighbour measures to where it was **last told** the hearer
stands, and a region tells its neighbours of an agent only once it has moved
ten metres (`CHILDUPDATES_MOVEMENT`) or changed its draw distance by more
than 32 m. Near a range's edge the answer can therefore be up to ten metres
out: a whisper 8 m over the border went unheard one way and was heard the
other until the case had each viewer restate its draw distance first.

Our client used to read local chat on the root circuit alone, so on OpenSim
a neighbour's line never reached the viewer: the first OpenSim run counted
nine lines dropped on a child circuit. `sl-proto` now reads
`ChatFromSimulator` on any circuit. A line's position is in the coordinates
of the region that sent it, and on OpenSim that is not the region the
listener stands in.

## What the viewer does with it

- A line or a start of typing that is not fully audible is not shown
  (`sl-viewer-chat`, `sl-viewer-people`, the name tag's typing mark).
- A line heard over a border is shown like any other.
- A line typed on the debug channel is shown as the kind its grid made of
  it — a say on Second Life, a debug line on OpenSim (`e2e_pilot`, on a fake
  grid of each flavour).

## Not measured

- A script's run-time error on the debug channel
  (`gridspec-lsl-runtime-errors`), a line from an attachment or a child
  prim, and what a script's listen hears (`gridspec-lsl-comms`).
- Where exactly between 18.7 m and 36.5 m a debug line stops on Second Life.
  The fake grid takes it to be a say's 20 m.
- A parcel that hides its avatars (`SeeAVs` off), which OpenSim's source
  keeps their chat inside of, and a muted speaker (`gridspec-mute-list`).
- Which circuit Second Life sends a neighbour's line down.

## Instant messages

A viewer's `ImprovedInstantMessage` and a script's `llInstantMessage` reach
their avatar as the same message: a dialog, who it is from and under what
name, an id, a region and a place, whether it was kept while the avatar was
away, a time, an estate, a bucket and a text.

Measured on 2026-10-13 by the conformance case `instant-messages`: three
runs on aditi (Mauve) and four on the local OpenSim, the last of each held
to 95 answers. Avatar **A** writes and owns a probe prim; avatar **B** is
written to, mutes A for a while, and logs out three times to be written to
while away. No answer changed between two runs.

The fake grid passes instant messages on as each flavour's live grid does
(`sl-fake-grid`'s `messages` module), and both fake flavours are held to the
census on every test run — a script's messages included, stated and kept for
an avatar that is away as each grid states and keeps them
(`ImPolicy::script_message`), and the mute list kept as each grid keeps it
(`mutes`). How long Second Life's suspension after a burst lasts is not
measured; the fake grid's lasts a second.

### What a message says of itself

A viewer's ordinary message (dialog 0) as the other avatar is sent it. The
viewer wrote the session id of the two avatars (their ids exclusive-ored)
as the id, its avatar's name, and nothing else.

| field | Second Life | OpenSim |
| --- | --- | --- |
| from, name, to, id, text (**held**) | as sent | as sent |
| region (**held**) | an id | an id |
| place (**held**) | where the sender stands | zero |
| kept flag (**held**) | not kept | not kept |
| time (**held**) | none | the time it was sent |
| estate (**held**) | 1 | 1 |
| bucket (**held**) | one zero byte | empty |

What a viewer may claim (**held**): a message sent with a made-up name, id,
region, place, time, estate and bucket.

| | Second Life | OpenSim |
| --- | --- | --- |
| name | **rewritten** to the sender's | as sent |
| id | **rewritten** to the session id of the two | as sent |
| region, estate | rewritten to the sender's | rewritten to the sender's |
| place | rewritten to where the sender stands | as sent |
| time | **as sent** — the one thing Second Life takes a viewer's word for | rewritten to now |
| bucket | rewritten to one zero byte | as sent |
| a message flagged as kept | passed on at once, not flagged | the same |

A viewer on OpenSim can therefore sign a message with any name: what says
who wrote it is the agent id alone, on both grids.

### What is passed on

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| the sender is told (**held**) | nothing | nothing |
| a message without text, with a line break, a tab and spaces at the end (**held**) | as sent | as sent |
| a long text (**held**) | the first **1023 bytes**: 1023 arrive whole, 1024, 1100, 2000 and 3000 are cut | the same |
| typing start and stop (**held**) | passed on, id the session id; the typist is told nothing | the same |
| an automatic reply, dialog 20 (**held**) | passed on as dialog 20 — from **no region, place zero, estate 0** | passed on as dialog 20, stated like an ordinary message |
| a message to oneself (**held**) | arrives, its id the avatar's own (an id exclusive-ored with itself is nil; both grids state the avatar instead) | the same |
| a message to an id that is nobody's (**held**) | "User not online - message will be stored and delivered later." | "User is not logged in. Message saved." |
| a message to no id (**held**) | nothing | nothing |
| dialog 1 (message box) and a dialog that is none (60) from a viewer (**held**) | dropped | dropped |
| dialog 19 (a script's message) from a viewer (**held**) | **dropped** | **passed on** as dialog 19 from the avatar |
| twenty messages in a second | **fourteen** arrive, in order; the sender is then told, by an ordinary message from no id signed "Second Life": "You have sent out excessive instant messages, and your ability to send IMs has been temporarily suspended. Try again later." Its next message, most of a minute later, was passed on (the notice **held**, the count not) | all twenty, in order (**held**) |

### A script's message

`llInstantMessage` from a prim A owns, to B. Dialog 19.

| field | Second Life | OpenSim |
| --- | --- | --- |
| from (**held**) | the **owner's** agent id | the same |
| name (**held**) | the prim's name | the same |
| id (**held**) | the prim | the same |
| region (**held**) | an id | an id |
| place (**held**) | zero | where the prim stands |
| time (**held**) | none | the time it was sent |
| estate (**held**) | 1 | **101** (the viewer's message there says 1) |
| bucket (**held**) | `Region/x/y/z`, where the prim stands | the same |
| a text of 1500 bytes (**held**) | the first 1023 | the first 1023 |
| a message without text (**held**) | arrives, empty | arrives, empty |
| to its owner (**held**) | arrives, the same shape | the same |
| to an id that is nobody's (**held**) | the owner is told nothing | the same |

### A mute

B mutes A (`UpdateMuteListEntry`, by agent), and its mute list then names A
on both grids.

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| A's message to B (**held**) | **passed on** | **passed on** |
| A's typing (**held**) | passed on | passed on |
| the message of a prim A owns (**held**) | passed on | passed on |
| B's message to the avatar it muted (**held**) | arrives | arrives |
| A is told it is muted (**held**) | no | no |

Neither grid keeps an instant message from an avatar that muted its sender:
the mute list is storage, and the filter is the viewer's. Ours drops a muted
resident's messages and typing notices (`sl-viewer-people`), as the
reference does.

### To an avatar that is away

B logs out; A sends two messages, a typing notice, an automatic reply, a
message of 2000 bytes and a script's message.

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| A is told, per ordinary message (**held**) | "User not online - message will be stored and delivered later." | "User is not logged in. Message saved." |
| … as (**held**) | an ordinary message **from B's id**, signed "Second Life", id the session id, no region, place zero, no time, estate 0, a bucket of one zero byte | the same but signed "System", with the time and an empty bucket |
| typing (**held**) | told nothing, nothing kept | the same |
| an automatic reply (**held**) | told nothing; **kept** | **refused**: "Unable to send instant message. User is not logged in.", as dialog 20 from A's own id signed "System"; nothing kept |
| a script's message (**held**) | the owner is told nothing; kept | the same |

B logs in again.

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| sent without asking, in 25 s (**held**) | nothing | nothing |
| `RetrieveInstantMessages` (**held**) | everything kept, in the order sent | everything kept, in the order sent |
| the `ReadOfflineMsgs` capability (**held**) | 200, everything kept, in the order sent, on the first reading | no such capability |
| asked again, by either road, and by the other road (**held**) | nothing: whichever road was asked first emptied the store for both | nothing |

A kept message over `RetrieveInstantMessages` (**held**) is the message as
it would have arrived, with these differences:

| field | Second Life | OpenSim |
| --- | --- | --- |
| kept flag | kept | kept |
| time | the time it was **sent** (a message that arrives at once states none) | the time it was sent |
| the kept automatic reply | from no region, place zero, estate 0, as it arrives live | — |
| a text of 2000 bytes | the first 1023 | the first 1023 |

The capability answers **an array holding one array of records** — the one
array form the reference reads (`*contents.beginArray()`). A record
(**held**):

| key | value |
| --- | --- |
| `from_agent_id`, `from_agent_name`, `to_agent_id`, `message`, `dialog`, `from_group` (a boolean) | as over UDP |
| `transaction-id` | **nil, in every record** |
| `asset_id` | the id the message carries over UDP: the session id of a typed message or an automatic reply, the prim of a script's message |
| `offline` | 1 |
| `timestamp` | the time it was sent |
| `message_time` | the same as a date and time text |
| `region_id`, `position` (an array of three), `parent_estate_id`, `estate_id` | the sender's region, place and estate (1) — for the automatic reply too, which over UDP states none of them |
| `binary_bucket` | as over UDP |

So Second Life's in-world read-back, recorded on 2026-08-12 as "stays
empty", was never empty: our decoder read the outer array's one element as
a record and found none. `sl-proto` now reads the nested array, and takes
`asset_id` for the id of a typed message, an automatic reply and a script's
message where `transaction-id` is nil, so that both roads hand a client the
same message. An offer's or an invitation's id is left nil, which is what
tells a viewer to answer it over the offline capabilities ([Friends and
presence](friends.md)).

### What the viewer does with it

- **The grid's notice is nobody's line.** Both grids sign "your message was
  kept" with the id of the resident who is away and a name of their own
  ("Second Life", "System"), from no region and no place. Our viewer used to
  file that under the resident's conversation *as the resident* and take
  the signature for their legacy name. It now shows the line in that
  conversation under the grid's signature, linked to nobody, and learns no
  name from it; a notice from no id (Second Life's suspension notice) goes
  with the nearby chat instead of opening a conversation with nobody; and
  the automatic reply does not answer either (`sl-viewer-people`, unit
  tests).
- **The drain reads `ReadOfflineMsgs` as the reference does**: where the
  region grants it and both answer capabilities (`AcceptFriendship`,
  `AcceptGroupInvite`), once the region's capabilities are in and the mute
  list has settled (an offer from a muted sender is declined or ignored as
  the reference does), and over
  `RetrieveInstantMessages` otherwise or when the GET fails. Either road
  empties the other's store, so nothing is shown twice. What the capability
  hands over without an id is read as the UDP message would be: an inventory
  offer's transaction id, an invitation's or a notice's group come from
  `asset_id`, and an offer or invitation is answered over the capabilities
  (`protocol-cap-read-offline-msgs`).
- **Neither grid replays anything unasked**, so there is nothing to
  de-duplicate.

### Not measured

- An inventory offer kept for an avatar that is away, over either road
  (`gridspec-inventory-offers`). A friendship offer is measured in [Friends
  and presence](friends.md), a group invitation in [Groups](groups.md).
- How long Second Life's suspension after a burst lasts, and the rate that
  triggers it.
- How many messages a grid keeps for one avatar, and for how long.
- Messages forwarded as mail: both test accounts have it off.
- A message between avatars in different regions. A session or a
  conference is measured below, in [Group and conference
  sessions](#group-and-conference-sessions).
- A mute by name or of an object (`gridspec-mute-list`).

## Group and conference sessions

A group session's id is the group's: a viewer opens it with
`IM_SESSION_GROUP_START` (dialog 15) and speaks into it with
`IM_SESSION_SEND` (dialog 17), both to the group's id. An ad-hoc conference
is started over the `ChatSessionRequest` capability's `start conference`, or
with the deprecated `IM_SESSION_CONFERENCE_START` (dialog 16) where a region
has no such capability. A line reaches a participant as an
`ImprovedInstantMessage`, or as an event-queue `ChatterBoxInvitation` while
the participant has not joined; the grid states who is in a session in
`ChatterBoxSessionAgentListUpdates`, answers a start with
`ChatterBoxSessionStartReply` and answers what it refuses with
`ChatterBoxSessionEventReply`.

Measured on 2026-10-15 by the conformance case `group-chat`: five runs on
aditi and five on the local OpenSim, the last of each held to 132 answers
(eight of them, roster pushes Second Life delivers in one run and not the
next, held as anything there). Avatars **A** and **B** are members of a
long-lived census group (the `groups` census's), avatar **C** is not. The
fake grid runs the sessions as each grid does, and both fake flavours are
held to the census on every test run ("The fake grid's sessions" below).

Two runs on aditi on 2026-12-03 found Second Life sending far fewer group
rosters: none for a mute, an unmute, a leave or a rejoin, in both runs. The
rows below say what changed. A run on 2026-12-08 found them back, each sent
to A twice and to B once, as in October.

The same run, made with the client accepting before the census's own accept
over the capability, found Second Life refusing the second accept: `500`
for a group's and for a conference's B had accepted. C's accept of the
conference after declining it and being invited again was refused `404`
both times, and C's lines into it were then refused "generic".

### A line in a group session

A opens the session, says a line before B has joined, B accepts, and both
speak.

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| A opens the session (**held**) | a start reply under the group's id, named for the group, with voice; a roster listing A (**moderator**, the owner) and B, who has not joined | a start reply under the group's id, without voice; a roster listing A alone |
| B is told of the opening (**held**) | nothing | nothing |
| A's first line, to B (**held**) | an **invitation** carrying the line, dialog 17, no region, place zero, estate 0, the time | the same invitation, estate 1, and a roster entering B |
| the line's sender is sent it back (**held**) | yes | yes |
| B accepts (`accept invitation`) (**held**) | `200` and an empty map; a roster of A and B | no capability |
| a line once joined (**held**) | over UDP: dialog 17, **`from_group` clear**, the group's id, no region, place zero, estate 0, the time, the group's name as the bucket | over UDP: dialog 17, `from_group` **set**, the group's id, a region, place zero, estate 1, the time, the group's name as the bucket |
| a line sent with an **empty bucket** (**held**) | **refused**: `ChatterBoxSessionEventReply` "message", error "generic", to the sender alone | passed on |
| C, who is no member, opens the session (**held**) | refused: a start reply with error "unverified" | **taken**, and C enters the roster |
| C speaks into it (**held**) | refused, "generic" | **passed on** to every member |
| A, the founder, opens the session of a group it founded during this login (**held**, the `groups` census) | refused: a start reply with error "unverified", as for a non-member — every 5 s for the 10 minutes asked (2026-12-08), and within 2.4 s five times (2026-11-19) | taken |
| the same, after A logged out and in again (**held**, the `groups` census) | **taken** (2.5 min after the founding, 2026-12-08; 2.5 h after it, 2026-11-19) | taken |
| B joins the group A founded during this login and opens its session (**held**, the `groups` census) | **taken**, at once, while A's start is refused; and taken again after A's new login (2026-12-09) | taken |
| C joins the census group during this login, and A speaks (**held**) | C is sent **nothing**: no invitation (2026-12-09, twice) | the line, as to every member |
| everybody leaves the session, A opens it again and speaks (**held**) | A's roster lists **A alone**, not C, nor B who left; nobody is invited, and A is told it is the only participant | a roster of A; B and C are sent the line |
| B accepts the reopened session over the capability, without opening it, and reads its history (**held**, 2026-12-09) | the accept **refused `404`**, nobody told anything; B hears none of the lines after it (C's, A's); the history `200` and an empty array, read while B's reads may still have been limited (below), so it does not tell whether B was let in | no capability; B is sent the lines, as every member |
| C opens the session (**held**) | taken; a roster of A and C; the history holds the lines since the session was opened again | taken; a roster of C |
| C speaks, and accepts the session over the capability (**held**) | the line reaches A; the accept, which C needs no more, is answered **`500`** | the line reaches every member; no capability |
| A speaks once C is in (**held**) | the line, to C | the line, to C |
| B, a member since before its login, leaves the session and the group, then opens the session (**held**) | refused "unverified", at once | taken |
| B speaks into it (**held**) | refused, "generic" | passed on |

So Second Life's chat service checks a start and a line against the
group's members as they are now, with one exception: the agent that
founded the group is refused until it logs in again, however long it
waits. A member that joined during its login is taken at once, but the
session does not know it until it opens the session itself: it is left
out of the rosters, and a line invites it no more than it invites one
who left. That is what `chat_invite_accept_decline` noted as Second Life
"dropping messages to a fresh member". (A note of 2026-12-08 that a join
of an open group was refused 8 s and 18 s after it did not come back in
the runs of 2026-12-09, a fresh group's joiner included.)

Two things a client has to read from this. The **bucket**: the reference
packs a one-zero-byte bucket (`EMPTY_BINARY_BUCKET`, size 1) into every
session line, and Second Life refuses a line without one; ours sent an empty
bucket and so never spoke in a session on Second Life until now. And
**`from_group`**: Second Life sends group chat and invitations to it with
the flag clear, so whether a session line is a group's is decided by its
id, as the reference does (`gAgent.isInGroup`).

### Moderation

A takes B's text away over the capability (`mute update`, `mute_info.text`),
and gives it back. OpenSim has no such capability.

| behaviour | Second Life |
| --- | --- |
| the answer to A (**held**) | `200` and an empty map |
| who is told (**held**) | **nobody** (in October A and B were sent a roster entry for B with `mutes.text` true and no transition) |
| B's line meanwhile (**held**) | refused, "generic"; nobody else sent it, and it is not kept in the history |
| given back (**held**) | nobody is told (in October the same roster entry, `mutes.text` false); B's next line passes |

### Leaving, declining, coming back

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| B leaves the session (dialog 18) (**held**) | **nothing** (in October A was sent a roster in which B leaves) | nothing |
| A speaks after B left (**held**) | B is sent nothing; A is told, from no id under the name "Second Life", "You are the only participant in this IM session. Your message is not being broadcast at this time." | **B is still sent the line** |
| B accepts the session it left over the capability, without opening it (`accept invitation`), and A speaks (**held**, 2026-12-09) | **refused `404`**, with no body; nobody is told anything, B stays out: A's next line is not sent it, and A is told it is the only participant | no capability; B is sent the line, as before |
| B declines (**held**) | nothing | nothing, and B is still sent A's next line |
| B opens the session again (**held**) | a start reply and a roster of A and B to B; A is sent nothing (in October A saw B enter) | a start reply, and B enters |
| B logs out and A speaks (**held**) | A is told it is the only participant; nothing is kept | nothing is kept |
| B comes back (**held**) | sent nothing unasked; nothing over `RetrieveInstantMessages` or `ReadOfflineMsgs` | sent nothing; nothing kept |

So Second Life answers `accept invitation` by where the agent stands in the
session: `200` to one invited (a line's invitation, a conference's `invite`),
**`404`** to one that left or declined it and was not invited since, whether
the session went on or was deserted and opened again, and `500` to one in it
already, as after a start of its own. A refused accept changes nothing. Only
a start (`IM_SESSION_GROUP_START`) brings back a member that left a group's
session; the `group-chat` census does so in each leg that rejoins. A history
probe of the same day saw B's accept of a reopened session answered `500`
rather than `404`, once, and the census has not met that answer since.

### Server history

`ChatSessionRequest`'s `fetch history` answers Second Life's group session
with an array of records `{ from, from_id, message, num, time }` (`time` an
integer), oldest first. OpenSim has no capability.

| behaviour | Second Life |
| --- | --- |
| read by B after ten lines (**held**) | `200`, the session's lines of this run in order — those said while A was the only participant too, not the line refused under moderation |
| read again ten seconds later (**held**) | the same |
| an earlier run's lines (**held**) | never there |
| read after everybody left the session and it was opened again (**held**) | only the lines since it was opened again (2026-12-09) |
| read after A says ten lines in 2.5 s, then after twenty and thirty more (**held**) | `200` and an **empty array**, every time — and still empty after B logs out, comes back and joins again: these are B's sixth read and after (below) |
| a conference's history (**held**) | **`403`** "You cannot join chat", to a participant |
| a group's history, asked by the agent that started the session before its start reply | **`403`** "You cannot join chat" (seen 2026-11-19, the start then refused `unverified`) |
| an agent's sixth read in about six minutes | `200` and an **empty array**, and every read of that agent's for five minutes after it; another agent's reads are answered as before (2026-12-09) |

So the history is the live session's, and a session everybody has left
starts again with none. It is never emptied: an agent that reads it too
often is answered an empty array instead.

#### How often an agent may read it

Four probes on aditi (2026-12-09, two members reading one group session)
measured the rule. Five reads of one agent's are answered within a window of
about six minutes, and a sixth comes back `200` with an empty array, as
does every read of that agent's for the next five minutes. A read after
those five minutes is counted again, and refused again while five answered
reads still lie in the window.

- **The count is the agent's.** Another member reads the same session in
  full meanwhile, which is why C read all 70 lines of a run whose B read
  nothing.
- **Neither the session nor the lines matter.** Leaving the session and
  opening it again does not end the empty reads, nor do new lines, a slow
  pace of lines or a burst of them.
- **A viewer's own reads count.** The client reads a session's history by
  itself each time it joins one (the reference's `FetchGroupChatHistory`),
  so in the `group-chat` census B's two joins, the census's two reads and
  the client's read are its five, and the readings after the bursts are its
  sixth and after.
- **The figures are fitted, not read off a clock.** Every read of the four
  probes fits a window from 324 s to 371 s with a penalty of 300 s, or from
  304 s if the reads answered empty count in the window too, and nothing
  else: four reads in four minutes and four in five both miss reads the
  probes made. A read within a few seconds of either edge may go the other
  way.

The fake grid imitates it on its Second Life flavour (`HistoryReads`, five
in 360 s and 300 s empty).

### A conference

A starts one with B and C and speaks; B accepts and speaks; C declines and
A speaks; A invites C again; C accepts and speaks; C leaves and B speaks; A,
who started it, leaves and B speaks. OpenSim has **no ad-hoc conferences**:
nobody is ever invited, the start gets no reply, and each line comes back to
its sender alone — as a *group* line (`from_group` set) under the id the
viewer minted.

| behaviour | Second Life |
| --- | --- |
| the start (**held**) | a start reply moving A's id onto **one the grid gives**, named "*A's name* Conference", with voice |
| B and C are told of the start (**held**) | nothing |
| A's first line (**held**) | to B and C as an invitation under the grid's id, dialog 17, `from_group` clear, the conference's name as the bucket |
| B accepts (**held**) | `200` and an empty map; a roster of A, B and C; and, since December 2026, a line from no id under the name "Second Life": "You were invited to this conversation by" and the inviter's `secondlife:///app/agent/…/about` link (C is told the same when it accepts) |
| a line once joined (**held**) | over UDP under the grid's id, the conference's name as the bucket, `from_group` clear; to a participant who has not accepted, as an invitation |
| C declines, and A speaks (**held**) | C is sent nothing more |
| A invites C again (`invite`) (**held**) | C is told nothing until it accepts |
| C leaves (**held**) | nothing more for C |
| A, who started it, leaves (**held**) | the conference goes on; B, the only participant, is told so when it speaks |

### The fake grid's sessions

`sl-fake-grid`'s `chat_sessions` module keeps every group session and
conference for the whole grid, since a session spans avatars no one
simulator session knows: `SimSession` hands the `ChatSessionRequest`
methods to it (`set_chat_sessions_kept_by_driver`,
`CapsDispatch::ChatSession`), and a responder on each session acts on the
group start, the lines, the conference start and the leave the client
sends. Each row above where the grids part is a field of `ChatPolicy`
(`GroupsPolicy::chat`): how a line is stated, whether a session has voice,
whom a start's roster enters, whether an invitation comes with a roster and
admits the invitee, whether an empty bucket is refused, whether a group's
session is its members' alone, whether a leave, a decline and a logout take
an agent out (and a lone speaker is told), whether there are conferences,
moderation and a history, and whether a new session of an avatar forgets the
sessions it was in, as OpenSim's groups module does at every new client,
whether a founder is refused its group's start until it logs in again
(`founder_waits_for_login`), whether a member that joined during its login
is left out of the rosters and the invitations until it opens the session
(`fresh_members_unlisted`), whether a second accept is refused `500`
(`second_accept_refused`), whether the accept of an agent that left the
session and was not invited since is refused `404` (`left_accept_refused`),
and whether a group's session that everybody
left forgets its history (`deserted_forgets_history`), and how often an
agent may read a history before its reads come back empty
(`history_reads`, a `HistoryReads` of five reads in six minutes and five
minutes empty after on the Second Life flavour). The groups store notes how
many memberships it had made when each avatar logged in, which tells the
founding and the joins of the present login from those before.

Both fake flavours run the `group-chat` census offline, the history readings
included. The fake grid does not send the roster pushes Second Life sends in
one run and not the next. A conference is named for its starter's legacy
name, so its bucket is as long as the account's name; the census states a
bucket without its length.

### What the viewer does with it

- **A session line is a group's by its id.** `sl-proto` keeps the groups
  the agent is in (`AgentGroupDataUpdate`, joins, leaves, drops) and reads a
  session line, a participant notice or an invitation as a group's when its
  id is one of them, or a group session is open under it — whatever
  `from_group` says. Before, Second Life's group chat arrived as a
  conference under the group's id.
- **Session lines carry the reference's bucket.** A line, a start and a
  leave are sent with one zero byte (`EMPTY_BINARY_BUCKET`).
- **The roster is read.** `ChatterBoxSessionAgentListUpdates` surfaces as
  `Event::ChatSessionAgentsUpdated` (each agent's transition, voice,
  moderator and text-mute flags), and an `ENTER` or `LEAVE` adds the agent to
  the session's participants or takes it out, as the reference's speaker
  list does. The refusal of a line or a start surfaces as
  `Event::ChatSessionEventReply`, a session the grid closes as
  `Event::ChatSessionForceClosed`, and a refused start (which names no
  `session_id`) decodes.
- **A group session's start reply opens no conference** of the same id.
- **An invitation's line is shown, and a text invitation is accepted at
  once.** The conversations panel puts the line an invitation carries into
  the tab it opens and accepts the invitation without a button, as the
  reference does (`viewer-session-invitation-accepted-at-once`) — except our
  own, a blocked resident's group session (left unanswered) and their ad-hoc
  conference or one the ignore-conferences setting refuses (declined).
  `Event::ConferenceInvited` names the channel it invites to; a voice-only
  invitation is left alone until the viewer takes calls. Under Do Not Disturb
  every invitation is dropped unanswered and its line unshown, as the
  reference returns first thing
  (`viewer-session-invitation-under-do-not-disturb`); the session's next line
  after Do Not Disturb ends arrives as a fresh invitation and joins it.
- **The history fetch degrades on OpenSim** without a request: the
  capability is absent, so nothing is asked.
- **A group session the agent starts is fetched after its start reply**, as
  the reference does, and not at all when the start is refused.

### Not measured

- What empties Second Life's group history, and how many lines it keeps.
- Typing in a session; voice in a session.
- A session in a group with a role that may not chat, and a group with
  more members online than the three avatars.
- A session that spans regions, and Second Life's `ForceCloseChatterBoxSession`
  (no leg provoked one).
