---
id: viewer-name-tags-decorations
title: Name tags — remaining decorations
topic: viewer
status: done
origin: user request (2026-07); split from viewer-name-tags
refs: [viewer-name-tags-billboard-render, viewer-voice-controls]
---

Context: [context/viewer.md](../context/viewer.md).

Most of the original decoration set shipped with the world-space renderer
([[viewer-name-tags-billboard-render]], 2026-08-05): the group-title line,
the Away / Blocked / Typing status line, the username line, the distance
line with range colours, and friend / muted / Linden / display-name-state
colouring. The `(Editing Appearance)` status entry (the CUSTOMIZE
signalled animation) shipped separately (2026-08-05). What remains, on
top of that renderer:

- **contact-set** colouring ([[viewer-contact-sets]]) and the minimap
  mark-colour override;
- the **client-tag** display / colouring question (`FSColorClienttags`
  family — decide how much of the tag-guessing system to carry);
- the **"Loading..."** cloud line and the rez-state debug line
  (`NameTagDebugAVRezState`);
- a **speaking-indicator** hook: the voice dot placement, fed by the
  per-agent voice activity [[viewer-voice-controls]] surfaces once voice
  audio lands;
- the reference's screen-coverage **LOD** (drop lines as cumulative tag
  coverage grows) and single-line **ellipsis truncation** at the 298 px
  width (word-wrap ships today).

The complexity (ARC) lines are split out to
[[viewer-name-tags-complexity-distance]].

The **Unavailable / Auto-Response** status entries shipped with
[[viewer-do-not-disturb-away]] (2026-08-20), which owns the state behind
them: `Unavailable` comes off the do-not-disturb signalled animation like
`Away` does, and `Auto-Response` is own-tag-only behind
`ShowAutorespondInNameTag` (default off, as the reference has it).

Reference (Firestorm, read-only): `llhudnametag`,
`llvoavatar::idleUpdateNameTag`, `llavatarnamecache`.

## Parity-audit addendum (2026-08-19)

Additional tag knobs from the parity audit: the third name-tag display
mode — "show briefly" (the `AvatarNameTagMode` radio's timed state,
duration `RenderNameShowTime`; our `ShowNameTags` in `avatars.rs` is a
plain bool), suppressing the group title on the *own* tag only
(`RenderHideGroupTitle`), tag background opacity (`ChatBubbleOpacity`
doubles as the name-tag alpha in the reference), a user Z-offset
correction to nudge tag height (`FSNameTagZOffsetCorrection`), and the
legacy fixed-at-avatar-position tag mode (`FSLegacyNametagPosition`,
tag pinned to the avatar instead of floating above by height).

## Done (2026-12-22)

- **Colours**: the composer follows `getNameTagColor`'s chain — the identity
  colour, then a contact set's colour (new `ContactSetsColorizeNameTag`, default
  off), then a minimap mark's, which wins over everything. The people layer
  publishes both through the world API's new `NameTagTints`
  (`publish_name_tag_tints`), as the avatar layer sits below it. Where the user
  picked none of those, the distance tint and then a client tag's colour may
  apply (the reference's `special_color_override`).
- **Client tags** (`name_tag_client_tags.rs`), OpenSim only as the
  reference (`GridCurrency::is_opensim`): both schemes of the head
  bodypaint face — the id-based one (glow set, the texture id's bytes are
  the name, the face colour the colour) and legacy UUIDs — under
  `ClientTagsVisibility` (default 0, off) and `ColorClientTags` (default
  2), shown as `Name (Viewer)`. Decided scope: the downloaded
  `client_list_v2.xml` is **not** carried (no source for it); the viewers
  the reference names in code are (Singularity, Kokua, Radegast,
  Imprudence), except its Teapot literal, which is malformed and matches
  the nil id.
- **Rez state** (`name_tag_rez.rs`): `Loading...` on a cloud's status
  line (not when blocked) and the `NameTagDebugAVRezState` line (transient,
  default off) with the reference's five states, approximated from what the
  viewer models: shape = an applied appearance, the head/upper/lower bakes
  defined (or baked invisible), textured = every visible bake decoded and
  not awaiting a rebake, full resolution = discard 0, attachments = the
  worn non-HUD linksets against the latest appearance's non-HUD
  attachment block (a grid that sends none never reports them short).
- **Status order** now the reference's: Away, Unavailable, Auto-Response,
  Blocked, (Editing Appearance), Loading..., Typing. Group titles have
  their control characters replaced.
- **Own group title hidden** (`HideOwnGroupTitle`): off the own tag, and
  the new `Command::SetHideTitle` sets `AU_FLAGS_HIDETITLE` on every
  `AgentUpdate` (Second Life honours it, OpenSim ignores it).
- **Renderer** (`name_tag_billboard.rs`): title / name / username / rez
  lines cut to one line with `...` at the 298 px width (shaped up to three
  times: as is, cut to the width, cut beside the measured dots); the
  screen-coverage LOD (front-to-back coverage of the tags in front: 11 / 5
  / 3 lines kept from the bottom, hidden past 40 %); the brief mode
  (`NameTagShowBriefly`, `NameTagShowTime` default 10 s, a 1 s fade,
  restarted when the tag changes or comes back into view) through an
  opacity byte the `MeshTag` now carries beside 12-bit overlap offsets;
  `NameTagZOffset` (metres); `NameTagLegacyPosition` (default on, the
  standing-height placement as before; off, the tag follows the posed
  head joint plus 0.17 × body height).
- Preferences rows for all of them on the General tab.
- The **speaking indicator** moved to [[viewer-voice-controls]]: it is the
  reference's voice visualizer over the head, and there is no voice
  activity to drive it until voice audio lands.
