# The viewer's English (base) string bundle — Project Fluent, loaded through
# `bevy_fluent` by `src/i18n.rs`. Every UI-bearing panel looks its strings up
# here by key rather than embedding an English literal, so a translator can
# ship another locale without the panel changing.
#
# This is the i18n *scaffold*: it carries only the handful of strings the
# scaffold itself needs plus the demonstrations the `F6` panel drives. Panels
# add their own keys as they land.

## Typographic conventions — punctuation the UI inserts itself, which is a
## translator's call, not a hardcoded literal (see the task file).

# The truncation ellipsis the tab widget appends to a clipped label. Latin
# convention is a single horizontal ellipsis; CJK locales override it with a
# centred six-dot form (see `ja`).
ui-ellipsis = …

## The `F6` internationalisation demo (`src/i18n.rs`).

# The demo panel's own title.
i18n-demo-title = Internationalisation

# This locale's endonym, shown by the locale switcher so each language names
# itself in its own script.
language-name = English

# A string argument: a name is inserted verbatim, never translated. Fluent wraps
# the inserted run in bidi isolation marks so a right-to-left name stays intact
# inside a left-to-right sentence.
greeting = Hello, { $name }!

# A number argument feeding a plural selector. English has two plural categories
# (`one` / `other`); Fluent chooses the branch from this locale's CLDR rules, so
# the same authoring is correct in a language with more categories (see `pl`,
# `ar`) — unlike the reference viewer's hardcoded three-language if-ladder.
items-selected =
    { $count ->
        [one] { $count } item selected
       *[other] { $count } items selected
    }

# A gender selector driven by a typed string argument.
friend-status =
    { $gender ->
        [male] He is online
        [female] She is online
       *[other] They are online
    }

## The inventory window (viewer-inventory-*).

inventory-title = Inventory
inventory-tab-everything = Everything
inventory-tab-recent = Recent
inventory-tab-worn = Worn
inventory-expand-all = Expand all
inventory-collapse-all = Collapse all

## The Conversations floater (viewer-social-im-conversations) — nearby chat, 1:1
## IMs, group chats and conferences as vertical tabs.

# The floater's title bar.
conversations-title = Conversations
# The always-present first tab: local (nearby) chat.
conversations-nearby = Nearby Chat
# The tab title of an ad-hoc conference we started, until the grid names it.
conversations-conference-title = Multi-person chat
# The transcript speaker label for our own outbound lines.
conversations-you = You
# The "someone is typing" status line under a transcript.
conversations-typing-one = { $name } is typing…
conversations-typing-many = Several people are typing…
# The line a resident's typing start posts into the IM it opens, with the
# incoming-IM announcement on (the reference `IM_announce_incoming`).
conversations-announce-incoming = Incoming message from { $name }

## The People / Contacts surface (viewer-social-people-panel), hosted as a pinned
## tab inside the Conversations floater: the Friends list plus a Groups
## placeholder.

# The pinned People tab in the conversations strip.
people-tab = People
# The Friends / Groups / Blocked sub-tabs inside the People pane.
people-friends-tab = Friends
people-groups-tab = Groups
people-recent-tab = Recent
people-blocked-tab = Blocked
people-contact-sets-tab = Contact Sets
# The friends-table column headers (always shown, even for an empty list).
people-header-name = Name
people-header-status = Status
# The two permission-column groups: rights this agent grants the friend
# ("They can …") and rights the friend grants this agent ("You can …"). Each
# group
# has three generated icon columns (see online status, find on map, edit
# objects).
people-rights-they = They
people-rights-you = You
# The six permission checkboxes of a friend's row, as a screen reader names
# them: the three this agent grants, then the three the friend grants it.
people-right-granted-online = They can see my online status
people-right-granted-map = They can find me on the map
people-right-granted-edit = They can edit my objects
people-right-received-online = I can see their online status
people-right-received-map = I can find them on the map
people-right-received-edit = I can edit their objects
# The per-friend action buttons under the Friends list.
people-action-im = IM
people-action-teleport = Offer Teleport
people-action-remove = Remove Friend
people-action-block = Block
# The confirm dialog shown before granting a friend the edit-my-objects right
# (the one dangerous grant); revokes and the other rights apply without a
# prompt.
people-grant-confirm-prompt = Give { $name } permission to edit, delete or take your objects?
people-grant-confirm-yes = Grant
people-grant-confirm-no = Cancel

## The Groups list (viewer-social-groups), hosted in the Groups sub-tab of the
## People pane inside the Conversations floater — the member's own groups, laid
## out like the Friends list.

# The groups-table "Name" column header.
groups-header-name = Name
# The groups-table "Active" column header (the currently-worn group title).
groups-header-active = Active
# The leading row of the group list: activate it to wear no group and no title.
groups-none = (none)
# The group-count line under the list ({ $count } is the number of groups).
groups-count =
    { $count ->
        [one] { $count } group
       *[other] { $count } groups
    }
# The per-group action buttons beside the list.
groups-action-info = Info
groups-action-im = IM
groups-action-activate = Activate
groups-action-leave = Leave
# The confirm dialog shown before leaving a group ({ $name } is the group name).
groups-leave-confirm-prompt = Leave the group "{ $name }"?
groups-leave-confirm-yes = Leave
groups-leave-confirm-no = Cancel

## The Recent People list (viewer-recent-people), hosted in the Recent sub-tab
## of the People pane — the residents the agent dealt with this session, and
## how long ago.

# The recent-table column headers.
recent-col-name = Name
recent-col-age = When
# The prompt in the empty filter box above the list.
recent-filter-placeholder = Filter by name
# The count line under the list: how many residents the filter shows out of
# how many are on the list.
recent-count = { $shown } of { $total } recent
# The line under an empty list.
recent-empty = No recent people.
# How long ago the last interaction was, in the largest whole unit.
recent-age-seconds = { $count }s
recent-age-minutes = { $count }m
recent-age-hours = { $count }h
recent-age-days = { $count }d
recent-age-weeks = { $count }w
recent-age-months = { $count }mon
recent-age-years = { $count }y
# The action buttons beside the list, and the row menu's entries.
recent-action-profile = Profile
recent-action-im = IM
recent-action-teleport = Offer Teleport
recent-action-add-friend = Add Friend
recent-action-remove-friend = Remove Friend
recent-action-block = Block
# The row menu's title.
menu-recent-recent = Recent

## The Blocked Residents & Objects list (viewer-block-list), hosted in the
## Blocked sub-tab of the People pane — the agent's mute list, with the
## per-aspect toggles and the two "add a block" paths.

# The block-table column headers.
blocked-col-name = Name
blocked-col-type = Type
# The prompt in the empty filter box above the list.
blocked-filter-placeholder = Filter by name
# The count line under the list: how many entries the filter shows out of how
# many are blocked in total.
blocked-count = { $shown } of { $total } blocked
# The Type column's values, one per mute type.
blocked-type-resident = Resident
blocked-type-object = Object
blocked-type-group = Group
blocked-type-by-name = By name
blocked-type-external = External
blocked-type-unknown = Unknown
# The action buttons beside the list.
blocked-action-unblock = Unblock
blocked-action-block-resident = Block Resident…
blocked-action-block-object = Block object by name…

## The "Block Object by Name" floater (viewer-block-list) — blocks a spammy
## object you cannot click, by the name it chats under.

block-by-name-title = Block Object by Name
block-by-name-prompt = Block an object:
block-by-name-note = * Only blocks object text, not sounds
block-by-name-ok = OK
block-by-name-cancel = Cancel

## The Contact Sets surface (viewer-contact-sets), hosted in the Contact Sets
## sub-tab of the People pane — the user's own named, coloured groups of
## residents, with the two floaters that file into them and configure one.

# The member-table column headers.
contact-sets-col-name = Name
contact-sets-col-sets = Sets
# The prompt in the empty filter box above the list.
contact-sets-filter-placeholder = Filter by name
# The count line under the list: how many members the filter shows out of how
# many the chosen set has.
contact-sets-count = { $shown } of { $total } shown
# The buttons that change the set itself, beside the set chooser.
contact-sets-action-new = New Set…
contact-sets-action-delete = Delete Set
contact-sets-action-configure = Configure…
# The buttons that act on the list and its selected member.
contact-sets-action-add = Add Resident…
contact-sets-action-move = Move to Set…
contact-sets-action-remove = Remove from Set
contact-sets-action-profile = Profile
contact-sets-action-im = IM
contact-sets-action-teleport = Offer Teleport
# The alias buttons (viewer-contact-set-pseudonyms): a name of the user's own
# for this resident, dropping it again, and hiding their chosen display name.
contact-sets-action-set-alias = Set Alias…
contact-sets-action-clear-alias = Rem Alias…
contact-sets-action-remove-display-name = Rem DN…

## The "Add to Contact Set" floater (viewer-contact-sets) — which set to file
## someone under, opened from the avatar menu and from Move to Set…

add-to-contact-set-title = Add to Contact Set
add-to-contact-set-prompt = Add { $name } to contact set:
move-to-contact-set-prompt = Move { $name } to contact set:
# Several residents at once (the minimap's multi-avatar Add to Set): they are
# counted rather than named, as in the reference.
add-to-contact-set-prompt-multiple = Add { $count } residents to contact set:
add-to-contact-set-add = Add
add-to-contact-set-new = New Set…
add-to-contact-set-cancel = Cancel

## The contact-set settings floater (viewer-contact-sets) — one set's name and
## colour, and (viewer-contact-set-presence-extras) what else the set does.

contact-set-config-title = { $name } settings
contact-set-config-name = Set name
contact-set-config-rename = Rename
contact-set-config-color = Set colour
contact-set-config-close = Close
# Announce this set's members coming and going even with the global friend
# notice off (it also needs the preferences row that allows the per-set path).
contact-set-config-notify = Show online notices for this set
# List this set's members online-first in the panel.
contact-set-config-sort-online = Sort this set by online status
# The three per-set canned replies: each overrides the global reply of that
# mode for the people in this set.
contact-set-config-reply-busy = Use a reply of this set's own when Unavailable
contact-set-config-reply-autorespond = Use a reply of this set's own when autoresponding
contact-set-config-reply-non-friends = Use a reply of this set's own for non-friends

## The Animation Explorer (viewer-animation-explorer) — the animations started
## on the own avatar, who started each, and the ways to be rid of one.

animation-explorer-title = Animation Explorer
# The table's column headers.
animation-explorer-col-played-by = Played by
animation-explorer-col-played = Played
animation-explorer-col-priority = Priority
# The Played column: an animation that still plays, or how long ago one that
# has stopped started.
animation-explorer-still-playing = Still playing
animation-explorer-seconds-ago = { $seconds } seconds ago
# The Priority column before the animation has been downloaded.
animation-explorer-unknown-priority = unknown
# The action buttons beside the list, acting on the selected animation.
animation-explorer-action-stop = Stop
animation-explorer-action-stop-revoke = Stop and Revoke
animation-explorer-action-blacklist = Blacklist
# Hides the animations the own avatar played (its gestures, an overrider's).
animation-explorer-no-owned = No Owned Animations

## The Compass (viewer-avatar-alignment-tools) — the own avatar's heading, and
## the buttons that turn it. A `-name` key is what a screen reader calls the
## button above it, whose label is only an angle.

avatar-align-title = Compass
# What a screen reader calls the rose itself.
avatar-align-rose = Compass rose
# The points of the compass, one letter each round the rose.
avatar-align-north = N
avatar-align-east = E
avatar-align-south = S
avatar-align-west = W
# The buttons that switch to the small form and back.
avatar-align-mini = Mini
avatar-align-mini-name = Switch to the small compass
avatar-align-full = Full
avatar-align-full-name = Switch to the full compass
# The steps: minus turns left, plus right.
avatar-align-left-1 = -1°
avatar-align-left-1-name = Rotate your avatar 1° to the left
avatar-align-right-1 = +1°
avatar-align-right-1-name = Rotate your avatar 1° to the right
avatar-align-left-10 = -10°
avatar-align-left-10-name = Rotate your avatar 10° to the left
avatar-align-right-10 = +10°
avatar-align-right-10-name = Rotate your avatar 10° to the right
avatar-align-left-45 = -45°
avatar-align-left-45-name = Rotate your avatar 45° to the left
avatar-align-right-45 = +45°
avatar-align-right-45-name = Rotate your avatar 45° to the right
avatar-align-left-90 = -90°
avatar-align-left-90-name = Rotate your avatar 90° to the left
avatar-align-right-90 = +90°
avatar-align-right-90-name = Rotate your avatar 90° to the right
avatar-align-nearest-cardinal = To nearest cardinal
avatar-align-face-nearest = Face nearest avatar
# The same on the small form, where there is no room for more.
avatar-align-face-short = Face

## The Hover Height floater (viewer-hover-height) — how far the own avatar is
## raised above the ground, or sunk into it.

hover-height-title = Set Hover Height
hover-height-label = Height
hover-height-affects-camera = Affect camera view
# The buttons beside the checkbox, and what a screen reader calls them.
hover-height-lower = -
hover-height-lower-name = Lower your avatar
hover-height-reset = 0
hover-height-reset-name = Set the hover height back to zero
hover-height-raise = +
hover-height-raise-name = Raise your avatar

## The Asset Blacklist floater (viewer-derender-blacklist) — everything this
## avatar has derendered (dropped from its own view), and the way back.

blacklist-title = Asset Blacklist
# The blacklist table's column headers.
blacklist-col-name = Name
blacklist-col-region = Region
blacklist-col-type = Type
blacklist-col-date = Date
# Ticked for an entry that survives a teleport and a relog.
blacklist-col-permanent = Permanent
# The prompt in the empty filter box above the list.
blacklist-filter-placeholder = Filter by name or region
# The count line under the list: how many entries the filter shows out of how
# many are blacklisted in total.
blacklist-count = { $shown } of { $total } blacklisted
# Stand-ins for an entry recorded before its name / region was known.
blacklist-unnamed = (unnamed object)
blacklist-unknown-region = (unknown region)
# The action buttons beside the list.
blacklist-action-rerender = Re-render
blacklist-action-clear-temporary = Clear temporary
# The Type column's values, one per kind of derendered thing.
derender-type-object = Object
derender-type-resident = Resident
derender-type-sound = Sound
derender-type-animation = Animation
derender-type-texture = Texture

## The avatar debugging tools (viewer-avatar-debug-tools).

# The save choosers of Appearance To XML and Grab Baked Texture.
avatar-debug-appearance-xml-title = Save the appearance as XML
avatar-debug-xml-filter = XML files
avatar-debug-grab-baked-title = Save the baked texture
avatar-debug-png-filter = PNG images
# Said once a grabbed bake is written.
avatar-debug-grab-baked-saved = Saved the baked texture to { $path }

# The Avatar Textures window: its title (followed by the avatar's name), the
# name standing for an avatar no longer here, and the god-only dump button.
avatar-textures-title = Avatar Textures
avatar-textures-invalid = Invalid Avatar
avatar-textures-dump = Dump IDs to Console
# The slot labels, the reference's floater_avatar_textures.xml.
avatar-textures-hair = Hair
avatar-textures-hair-alpha = Hair Alpha
avatar-textures-hair-tattoo = Hair Tattoo
avatar-textures-head = Head
avatar-textures-makeup = Makeup
avatar-textures-head-alpha = Head Alpha
avatar-textures-head-tattoo = Head Tattoo
avatar-textures-head-universal-tattoo = Head Unv Tattoo
avatar-textures-eyes = Eyes
avatar-textures-eye = Eye
avatar-textures-eyes-alpha = Eyes Alpha
avatar-textures-eyes-tattoo = Eyes Tattoo
avatar-textures-upper-body = Upper Body
avatar-textures-upper-bodypaint = Upper BodyPaint
avatar-textures-undershirt = Undershirt
avatar-textures-gloves = Gloves
avatar-textures-shirt = Shirt
avatar-textures-upper-jacket = Upper Jacket
avatar-textures-upper-alpha = Upper Alpha
avatar-textures-upper-tattoo = Upper Tattoo
avatar-textures-upper-universal-tattoo = Upper Unv Tattoo
avatar-textures-lower-body = Lower Body
avatar-textures-lower-bodypaint = Lower BodyPaint
avatar-textures-underpants = Underpants
avatar-textures-socks = Socks
avatar-textures-shoes = Shoes
avatar-textures-pants = Pants
avatar-textures-jacket = Jacket
avatar-textures-lower-alpha = Lower Alpha
avatar-textures-lower-tattoo = Lower Tattoo
avatar-textures-lower-universal-tattoo = Lower Unv Tattoo
avatar-textures-skirt = Skirt
avatar-textures-skirt-tattoo = Skirt Tattoo
avatar-textures-left-arm = Left Arm
avatar-textures-left-arm-tattoo = Left Arm Tattoo
avatar-textures-left-leg = Left Leg
avatar-textures-left-leg-tattoo = Left Leg Tattoo
avatar-textures-aux1 = AUX 1
avatar-textures-aux1-tattoo = AUX 1 Tattoo
avatar-textures-aux2 = AUX 2
avatar-textures-aux2-tattoo = AUX 2 Tattoo
avatar-textures-aux3 = AUX 3
avatar-textures-aux3-tattoo = AUX 3 Tattoo

## The Avatar Render Settings floater (viewer-avatar-render-settings-manager) —
## the standing per-avatar exceptions to the automatic complexity limit.

avatar-render-title = Avatar Render Settings
# The exception table's column headers.
avatar-render-col-name = Name
avatar-render-col-setting = Setting
avatar-render-col-date = Date
# The prompt in the empty filter box above the list.
avatar-render-filter-placeholder = Filter by name
# The count line under the list: how many exceptions the filter shows out of how
# many are held in total.
avatar-render-count = { $shown } of { $total } exceptions
# The action buttons beside the list. The first three re-decide the selected
# person; the last two pick someone who is not in the list yet.
avatar-render-action-fully = Render Fully
avatar-render-action-never = Never Render
avatar-render-action-remove = Remove
avatar-render-action-add-fully = Add Fully…
avatar-render-action-add-never = Add Never…
# The Setting column's values — what was decided about this person. "Normally"
# is never listed (it is the absence of an exception) but names the pie slice
# that clears one.
avatar-render-setting-normal = Normally
avatar-render-setting-fully = Render Fully
avatar-render-setting-never = Never Render

## The group profile floater (viewer-social-group-profile) — reached from the
## Groups list's Info button: General / Members & Roles / Notices.

# The floater title and its three tabs.
group-profile-title = Group Profile
group-profile-tab-general = General
group-profile-tab-members = Members & Roles
group-profile-tab-notices = Notices

# A "waiting for the reply" placeholder.
group-profile-loading = (loading)
# General-tab identity facts.
group-profile-name = Name:
group-profile-key = Key:
group-profile-founder = Founder:
group-profile-members-roles = Members / Roles:
group-profile-join-fee = Join fee:
group-profile-charter = Charter:
group-profile-no-insignia = (no insignia)
# General-tab editable identity flags.
group-profile-open-enrollment = Open enrollment
group-profile-mature = Mature content
group-profile-show-in-list = Show in search
group-profile-save = Save
# The agent's own membership controls.
group-profile-my-membership = My membership
group-profile-receive-notices = Receive notices
group-profile-list-in-profile = List this group in my profile
group-profile-active-title = Active title:
group-profile-join = Join
group-profile-invite-only = This group is invitation-only.
group-profile-copy-slurl = Copy SLURL

# The members table column headers.
group-members-name = Name
group-members-title = Title
group-members-contribution = Land
group-members-status = Status
# The members count line ({ $loaded } shown of the group's { $total }).
group-members-count = { $loaded } of { $total } loaded
# Re-fetch the roster (the first SL fetch is just officers / owners).
group-members-refresh = Refresh

# The roles column.
group-roles-header = Roles
# The roles table column headers.
group-roles-col-name = Name
group-roles-col-title = Title
group-roles-col-members = Members
group-role-new = New Role…
# The selected-member / selected-role details area.
group-details-hint = Select a member or role for details.
group-details-close = Close
group-details-member = Member:
group-details-roles-of-member = Assigned roles
group-member-eject = Eject…
# The selected-role editors.
group-role-name-label = Name:
group-role-title-label = Title:
group-role-desc-label = Description:
group-role-abilities = Abilities
group-role-save = Save Role
group-role-save-powers = Save Abilities
group-role-delete = Delete Role…

# The named group abilities (roles_constants.h GP_*).
group-power-member-invite = Invite members to this group
group-power-member-eject = Eject members from this group
group-power-member-options = Change open enrollment and the join fee
group-power-role-create = Create new roles
group-power-role-delete = Delete roles
group-power-role-properties = Change a role's name, title and description
group-power-role-assign-limited = Assign members to assigner's roles
group-power-role-assign = Assign members to any role
group-power-role-remove = Remove members from roles
group-power-role-change-actions = Change a role's abilities
group-power-change-identity = Change the group's identity
group-power-land-deed = Deed and buy land for the group
group-power-notices-send = Send group notices
group-power-notices-receive = Receive group notices

# The Notices tab.
# The notices table column headers.
group-notices-subject = Subject
group-notices-from = From
group-notices-date = Date
group-notice-hint = Select a notice to read it.
group-notice-subject = Subject:
# What the notice body field is called, for a screen reader: it has no caption.
group-notice-message-name = Message
group-notice-has-attachment = This notice has an attachment.
group-notice-compose = Send a notice
group-notice-send = Send Notice

## The About Land floater (viewer-parcel-options-general +
## viewer-parcel-options-access-media) — the parcel info surface, all nine
## reference tabs.

# The floater title and its nine tabs.
about-land-title = About Land
about-land-tab-general = General
about-land-tab-covenant = Covenant
about-land-tab-objects = Objects
about-land-tab-options = Options
about-land-tab-media = Media
about-land-tab-sound = Sound
about-land-tab-access = Access
about-land-tab-experiences = Experiences
about-land-tab-environment = Environment

# Shared placeholders and controls.
about-land-loading = (loading)
about-land-none = (none)
about-land-no-parcel = No parcel selected.
about-land-apply = Apply
about-land-add = Add…
about-land-remove = Remove
about-land-yes = Yes
about-land-no = No
about-land-always = Always

# General-tab labels.
about-land-name = Name:
about-land-parcel-id = Parcel ID:
about-land-description = Description:
about-land-type = Type:
about-land-rating = Rating:
about-land-owner = Owner:
about-land-group = Group:
# The button beside the group name, which opens the group picker.
about-land-set-group = Set…
about-land-area = Area:
about-land-claimed = Claimed:
about-land-traffic = Traffic:
about-land-for-sale = For Sale:
about-land-save = Save
about-land-group-owned = (Group Owned)
about-land-not-for-sale = Not for sale
# The sale-price line: { $price } L$ total, { $persqm } L$ per square metre.
about-land-sale-price = L$ { $price } (L$ { $persqm }/m²)
# The land transactions (viewer-land-transactions).
about-land-for-sale-to = For sale to:
# The buyer when the sale names nobody.
about-land-anyone = Anyone
about-land-sale-with-objects = Objects included in sale
about-land-sale-without-objects = Objects not included in sale
about-land-sell-land = Sell Land…
about-land-cancel-sale = Cancel Land Sale
about-land-allow-deed = Allow Deed to Group
about-land-contribute-with-deed = Owner Makes Contribution With Deed
about-land-deed = Deed…
about-land-buy-land = Buy Land…
about-land-buy-for-group = Buy For Group…
about-land-buy-pass = Buy Pass…
about-land-abandon-land = Abandon Land…
about-land-reclaim-land = Reclaim Land…

# Land-type (region product) values.
about-land-product-full = Estate / Full Region
about-land-product-homestead = Homestead
about-land-product-openspace = Openspace
about-land-product-unknown = Unknown

# Content-rating (maturity) values.
about-land-rating-pg = General
about-land-rating-mature = Moderate
about-land-rating-adult = Adult
about-land-rating-unknown = Unknown

# Covenant-tab labels and clauses.
about-land-estate = Estate:
about-land-estate-owner = Estate owner:
about-land-last-modified = Last modified:
about-land-region = Region:
about-land-region-type = Type:
about-land-region-rating = Rating:
about-land-resale = Resale:
about-land-subdivide = Subdivide:
about-land-covenant-none = There is no Covenant provided for this Estate.
about-land-covenant-loading = (loading covenant…)
about-land-resale-allowed = Land in this region may be resold.
about-land-resale-blocked = Land in this region may not be resold.
about-land-subdivide-allowed = Land in this region may be joined or subdivided.
about-land-subdivide-blocked = Land in this region may not be joined or subdivided.

# Objects-tab labels.
about-land-region-capacity = Region capacity:
about-land-parcel-capacity = Parcel capacity:
about-land-parcel-impact = Parcel land impact:
about-land-owner-objects = Owned by parcel owner:
about-land-group-objects = Set to group:
about-land-other-objects = Owned by others:
about-land-selected-objects = Selected / sat upon:
about-land-autoreturn = Auto-return other residents' objects (minutes, 0 for off):
# Each object class's actions: highlight its objects, and return them after a
# confirmation.
about-land-show = Show
about-land-return = Return…
about-land-object-owners = Object Owners:
about-land-refresh = Refresh
# Returns the objects of the owner picked in the list below, after a
# confirmation.
about-land-return-listed = Return objects…
about-land-owners-empty = No objects on this parcel.
# The object-owner tally's status, beside Refresh: another About Land window on
# this region asked first, and its answer would be indistinguishable from this
# one's.
about-land-owners-waiting = Waiting for another request on this region…
about-land-owners-searching = Searching…
about-land-owners-unanswered = The region sent no object list.
about-land-owner-agent = Resident
about-land-owner-group = Group
# One object-owner row's object count.
about-land-owner-count = { $count } objects
# The object-owners table column headers.
about-land-owners-type = Type
about-land-owners-name = Name
about-land-owners-count = Count
about-land-owners-most-recent = Most recent
# The allow / ban list table column headers.
about-land-access-name = Name
about-land-access-expiry = Expires

# Options-tab section headers and checkboxes.
about-land-options-allow = Allow other Residents to:
about-land-options-land = Land options:
about-land-opt-terraform = Edit terrain
about-land-opt-fly = Fly
about-land-opt-build = Build objects (everyone)
about-land-opt-build-group = Build objects (group)
about-land-opt-entry = Object entry (everyone)
about-land-opt-entry-group = Object entry (group)
about-land-opt-scripts = Run scripts (everyone)
about-land-opt-scripts-group = Run scripts (group)
about-land-opt-safe = Safe (no damage)
about-land-opt-no-push = No pushing
about-land-opt-search = Show place in search
about-land-opt-mature = Moderate content
about-land-category = Category:
about-land-snapshot = Snapshot:
about-land-landing-point = Landing point:
about-land-landing-set = Set here
about-land-landing-clear = Clear
# Teleports to the parcel's landing point (Firestorm's FIRE-10043).
about-land-landing-teleport = Teleport
about-land-teleport-routing = Teleport routing:
# Search categories (ParcelCategory 0–7).
about-land-cat-none = Any category
about-land-cat-linden = Linden location
about-land-cat-residential = Residential
about-land-cat-commercial = Commercial
about-land-cat-industrial = Industrial
about-land-cat-park = Parks & Nature
about-land-cat-other = Other
about-land-cat-adult = Adult
# Teleport routing (LandingType 0/1/2).
about-land-routing-blocked = Blocked
about-land-routing-landing = Landing point
about-land-routing-anywhere = Anywhere

# Media-tab controls.
about-land-media-url = Media URL:
about-land-media-texture = Replace texture:
about-land-media-autoscale = Auto-scale content
about-land-media-type = Media type:
about-land-media-size = Media size:
about-land-media-loop = Media loops
about-land-media-auto-size = Auto

# Sound-tab controls.
about-land-music-url = Music URL:
about-land-sound-local = Restrict gesture and object sounds to this parcel
about-land-voice-enable = Enable voice
about-land-voice-local = Restrict voice to this parcel
about-land-av-sounds = Avatar sounds (everyone)
about-land-av-sounds-group = Avatar sounds (group)

# Access-tab controls and lists.
about-land-access-public = Allow public access
about-land-access-payment = Must have payment info on file
about-land-access-age = Must be age-verified
about-land-access-group = Allow group access
about-land-access-passes = Sell passes
# Who may buy a pass: anyone, or only the parcel's group (which then enters by
# pass rather than by group access).
about-land-pass-to = Sell passes to:
about-land-pass-to-anyone = Anyone
about-land-pass-to-group = Group
about-land-pass-price = Pass price (L$):
about-land-pass-hours = Pass hours:
about-land-allowed = Allowed Residents
about-land-banned = Banned Residents

# Experiences tab (no per-parcel experience protocol yet).
about-land-experiences-unavailable = Per-parcel experience lists are not available yet.

# Environment-tab summary, above the shared land-environment panel.
about-land-env-override = Parcel overrides allowed:
about-land-env-version = Parcel environment version:

## The Region / Estate ("About Region") floater (viewer-region-options-*).

# The floater's title bar.
about-region-title = Region / Estate
# Tab labels.
about-region-tab-region = Region
about-region-tab-debug = Debug
about-region-tab-terrain = Terrain
about-region-tab-estate = Estate
about-region-tab-covenant = Covenant
about-region-tab-access = Access
about-region-tab-environment = Environment
about-region-tab-experiences = Experiences

# Shared placeholders.
about-region-loading = (loading)
about-region-none = (none)
about-region-apply = Apply
about-region-remove = Remove

# Region tab: identity read-outs.
about-region-region = Region:
about-region-type = Type:
about-region-owner = Owner:
about-region-grid-position = Grid position:
about-region-maturity = Rating:
about-region-agent-limit = Agent limit:
about-region-object-bonus = Object bonus:

# Region tab: editable flags.
about-region-block-terraform = Block terraform
about-region-block-fly = Block fly
about-region-allow-damage = Allow damage
about-region-restrict-push = Restrict pushing
about-region-allow-resell = Allow land resell
about-region-allow-join-divide = Allow land join / divide
about-region-block-fly-over = Block parcel fly over
about-region-block-parcel-search = Block land show in search

# Region tab: estate-manager actions.
about-region-teleport-home-one = Teleport Home One Resident…
about-region-teleport-home-all = Teleport Home All Residents…
about-region-manage-telehub = Manage Telehub…
about-region-message-region = Send Message To Region…

# Debug tab.
about-region-disable-scripts = Disable scripts
about-region-disable-collisions = Disable collisions
about-region-disable-physics = Disable physics
about-region-top-colliders = Get Top Colliders…
about-region-top-scripts = Get Top Scripts…
about-region-restart-delay = Restart in (seconds):
about-region-restart = Restart Region
about-region-cancel-restart = Cancel Restart

# Terrain tab.
about-region-water-height = Water height:
about-region-terrain-raise = Terrain raise limit:
about-region-terrain-lower = Terrain lower limit:
about-region-terrain-textures = Terrain textures
about-region-terrain-materials = Terrain materials
about-region-terrain-pbr = PBR Metallic Roughness
about-region-terrain-transforms = Material transforms
about-region-terrain-elevation-tab = Elevation
about-region-terrain-transforms-tab = Transforms
about-region-terrain-scale-u = Scale u
about-region-terrain-scale-v = Scale v
about-region-terrain-rotation = Rotation
about-region-terrain-offset-u = Offset u
about-region-terrain-offset-v = Offset v
about-region-terrain-tex-1 = 1 (low):
about-region-terrain-tex-2 = 2:
about-region-terrain-tex-3 = 3:
about-region-terrain-tex-4 = 4 (high):
about-region-terrain-elevation = Elevation ranges (low = start, high = range)
about-region-terrain-bake = Bake Terrain
about-region-terrain-download-raw = Download RAW terrain...
about-region-terrain-upload-raw = Upload RAW terrain...
about-region-terrain-download-raw-title = Save the region's terrain as a RAW file
about-region-terrain-upload-raw-title = Upload a RAW file as the region's terrain
about-region-terrain-raw-filter = RAW File
about-region-corner-sw-low = SW low
about-region-corner-sw-high = high
about-region-corner-se-low = SE low
about-region-corner-se-high = high
about-region-corner-nw-low = NW low
about-region-corner-nw-high = high
about-region-corner-ne-low = NE low
about-region-corner-ne-high = high
# What each "high" field is called on its own, for a screen reader.
about-region-corner-sw-high-name = SW high
about-region-corner-se-high-name = SE high
about-region-corner-nw-high-name = NW high
about-region-corner-ne-high-name = NE high

# Estate tab.
about-region-estate = Estate:
about-region-estate-owner = Estate owner:
about-region-abuse-email = Abuse email:
about-region-estate-note = Changes here affect every region in the estate.
about-region-estate-public = Anyone can visit (public access)
about-region-estate-direct-tp = Allow direct teleport
about-region-estate-payment = Must have payment info on file
about-region-estate-age = Must be age-verified
about-region-estate-bots = Deny scripted agents (bots)
about-region-estate-voice = Allow voice chat
about-region-estate-override = Parcel owners may restrict access further
about-region-apply-estate = Apply Estate Settings
about-region-estate-message = Message to estate:
about-region-send-estate-message = Send Message To Estate
about-region-kick-estate = Kick Resident From Estate…

# Covenant tab (read-only).
about-region-last-modified = Last modified:
about-region-resale = Resale:
about-region-subdivide = Subdivide:
about-region-covenant-none = There is no Covenant provided for this Estate.
about-region-covenant-loading = (loading covenant…)
about-region-covenant-unavailable = (the covenant could not be loaded)
about-region-reset-covenant = Reset
about-region-covenant-help = Changes to the covenant will show on all parcels in the estate. Drop a notecard here to set it.
about-region-resale-allowed = Land in this region may be resold.
about-region-resale-blocked = Land in this region may not be resold.
about-region-subdivide-allowed = Land in this region may be joined or subdivided.
about-region-subdivide-blocked = Land in this region may not be joined or subdivided.

# Access tab.
about-region-managers = Estate managers
about-region-allowed = Allowed residents
about-region-allowed-groups = Allowed groups
about-region-banned = Banned residents
about-region-add-manager = Add Manager…
about-region-add-allowed = Add Resident…
about-region-add-allowed-group = Add Group…
about-region-add-banned = Ban Resident…
about-region-access-name = Name
about-region-access-remove = Remove
about-region-ban-last-login = Last login
about-region-ban-date = Banned
about-region-banned-by = Banned by
about-region-ban-unknown = n/a

# Product-type labels.
about-region-product-full = Estate / Full Region
about-region-product-homestead = Homestead
about-region-product-openspace = Openspace
about-region-product-unknown = Unknown

# Maturity-rating labels.
about-region-rating-pg = General
about-region-rating-mature = Moderate
about-region-rating-adult = Adult
about-region-rating-unknown = Unknown

# Experiences tab — the estate's three experience lists. The captions are the
# reference viewer's own explanations of where each list applies; they are the
# only place the rules are written down, so keep them complete when translating.
about-region-experiences-caption = Changes on this tab affect every region in the estate.
about-region-experiences-unavailable = Experiences are not available on this grid.
about-region-experiences-trusted = Key experiences
about-region-experiences-allowed = Allowed experiences
about-region-experiences-blocked = Blocked experiences
about-region-experiences-trusted-help = Any experience may be Key. Key experiences may run on this estate — and if the estate is not open to the public, residents taking part in one may enter and stay while they remain in it.
about-region-experiences-allowed-help = Only land-scoped experiences may be allowed. Allowed experiences may run on this estate.
about-region-experiences-blocked-help = Only grid-scoped experiences may be blocked. Blocked experiences may not run on this estate.
about-region-experiences-add-trusted = Add Key Experience…
about-region-experiences-add-allowed = Add Allowed Experience…
about-region-experiences-add-blocked = Add Blocked Experience…
about-region-experiences-profile = Profile

## The Media Settings window (viewer-media-prim-browser) — a prim face's
## media-on-a-prim, opened from the build tools' Texture tab in Media mode.

media-settings-title = Media Settings
media-settings-multiple = Multiple Media
media-settings-tab-general = General
media-settings-tab-customize = Customize
media-settings-tab-security = Security
media-settings-home-label = Home Page:
media-settings-home-fails-whitelist = (This page does not pass the specified whitelist)
media-settings-preview = Preview
media-settings-current-label = Current Page:
media-settings-reset = Reset
media-settings-auto-loop = Auto Loop
media-settings-first-click-interact = First Click Interacts
media-settings-auto-zoom = Auto Zoom
media-settings-auto-play = Auto Play Media
media-settings-auto-play-note = Note: Residents can override this setting
media-settings-auto-scale = Auto Scale Media on Face of Object
media-settings-size-label = Size:
media-settings-size-by = ×
media-settings-controls-label = Controls:
media-settings-controls-standard = Standard
media-settings-controls-mini = Mini
media-settings-perms-owner = Owner
media-settings-perms-group = Group:
media-settings-perms-anyone = Anyone
media-settings-perms-interact = Allow Navigation & Interactivity
media-settings-perms-control = Show Control Bar
media-settings-whitelist-enable = Only Allow Access to Specified URL patterns
media-settings-whitelist-mark = { "" }
media-settings-whitelist-entry = URL pattern
media-settings-whitelist-note = Entries that the home page fails against are marked:
media-settings-whitelist-add = Add…
media-settings-whitelist-delete = Delete
media-settings-whitelist-fails = Warning: the home page specified in the General tab fails to pass this whitelist. It has been disabled until a valid entry has been added.
media-settings-ok = OK
media-settings-cancel = Cancel
media-settings-apply = Apply
media-settings-error-home-url = The home page is not a web address.
media-settings-error-size = The size must be a whole number from 0 to 2048.
media-whitelist-entry-title = Whitelist Entry
media-whitelist-entry-help = Enter a URL or URL pattern to add to the list of allowed domains
media-whitelist-entry-ok = OK
media-whitelist-entry-cancel = Cancel

## The Telehub window (viewer-region-telehub) — the region's telehub object and
## its spawn points, reached from the Region tab's Manage Telehub… button.

telehub-title = Telehub
telehub-status-connected = Telehub connected to object { $object }
telehub-status-not-connected = No telehub connected.
telehub-status-loading = (asking the region about its telehub…)
telehub-help-connected = To remove, click Disconnect.
telehub-help-not-connected = Select an object and click Connect Telehub.
telehub-connect = Connect Telehub
telehub-disconnect = Disconnect
telehub-spawn-points = Spawn points (positions, not objects):
telehub-spawn-position = Position
telehub-add-spawn = Add Spawn
telehub-remove-spawn = Remove Spawn
telehub-spawn-help = Select an object and click "Add Spawn" to record its position. You can then move or delete that object. Positions are relative to the telehub's centre. Select an entry in the list to mark it in the world.

## The Top Objects window (viewer-region-top-objects) — the region's top
## script users / top colliders, reached from the Debug tab's two buttons.

top-objects-title-scripts = Top Scripts
top-objects-title-colliders = Top Colliders
top-objects-loading = Asking the region…
top-objects-none = None found.
top-objects-left-region = This report is about a region you have left.
top-objects-summary-scripts = { $count } scripts taking a total of { $time }
top-objects-summary-colliders = Top { $count } objects experiencing many potential collisions
top-objects-col-score = Score
top-objects-col-time = Time
top-objects-col-name = Name
top-objects-col-owner = Owner
top-objects-col-location = Location
top-objects-col-parcel = Parcel
top-objects-col-date = Date
top-objects-col-memory = Memory (KB)
top-objects-col-urls = URLs
top-objects-object-id = Object ID:
top-objects-object-name = Object name:
top-objects-owner = Owner:
top-objects-parcel = Parcel:
top-objects-filter = Filter
top-objects-show-beacon = Show Beacon
top-objects-return-selected = Return Selected
top-objects-return-all = Return All
top-objects-disable-selected = Disable Selected
top-objects-disable-all = Disable All
top-objects-refresh = Refresh

## The land-environment panel (viewer-region-environment-panel) — the Region /
## Estate floater's Environment tab and About Land's.

# Why the panel cannot be used, in the reference's order of precedence.
land-env-unavailable-cross-region = Environment settings are not available across region boundaries.
land-env-unavailable-no-parcel = No parcel is selected, so there is no environment to set.
land-env-unavailable-disallowed = The estate does not allow parcels to override the region environment.
land-env-unavailable-too-small = A parcel must be at least 128 m² to carry its own environment.

# Choosing what the land holds.
land-env-select-heading = Select Environment
land-env-use-default = Use Default Settings
land-env-use-region = Use Region Settings
land-env-use-inventory = Use Inventory…
land-env-edit = Customize Day Cycle…
land-env-allow-override = Parcel Owners May Override

# What the day-cycle editor calls the land it was opened from.
land-env-label-region = this region
land-env-label-parcel = this parcel

# The day the land runs on.
land-env-day-heading = Day Settings
land-env-day-length = Day Length (hours)
land-env-day-offset = Day Offset (hours)
land-env-apparent-time = Apparent Time of Day:

# The water track and the four sky tracks, highest first.
land-env-tracks-heading = Tracks
land-env-track-sky-4 = Sky 4
land-env-track-sky-3 = Sky 3
land-env-track-sky-2 = Sky 2
land-env-track-ground = Ground
land-env-track-water = Water
land-env-reset-altitudes = Reset Altitudes

# Committing, and the placeholders a track shows when it holds nothing of its
# own.
land-env-apply = Apply
land-env-revert = Revert
land-env-loading = Loading…
land-env-empty = (empty)
land-env-region-env = (region environment)

## The emoji-picker floater (viewer-emoji-picker-floater).

# The picker window's title bar.
emoji-picker-title = Emoji

# The category tabs' accessible names: each tab shows only its group's icon,
# and a screen reader reads these instead.
emoji-group-smileys-and-emotion = Smileys & Emotion
emoji-group-people-and-body = People & Body
emoji-group-animals-and-nature = Animals & Nature
emoji-group-food-and-drink = Food & Drink
emoji-group-travel-and-places = Travel & Places
emoji-group-activities = Activities
emoji-group-objects = Objects
emoji-group-symbols = Symbols
emoji-group-flags = Flags

## Accessible names of icon-only controls (viewer-automation-accesskit-bridge):
## what a screen reader says for a control that shows only a skin glyph.

# A floater's title-bar buttons.
floater-chrome-close = Close
floater-chrome-minimize = Minimize
floater-chrome-dock = Dock

# A scrollbar's step arrows (shown when the skin draws them).
scrollbar-arrow-up = Scroll up
scrollbar-arrow-down = Scroll down
scrollbar-arrow-back = Scroll back
scrollbar-arrow-forward = Scroll forward

# A spinner's step arrows (a number field's up / down buttons).
spinner-increase = Increase
spinner-decrease = Decrease

# The overflow buttons of a tab strip too narrow for its tabs.
tab-scroll-first = First tab
tab-scroll-prev = Previous tab
tab-scroll-next = Next tab
tab-scroll-last = Last tab

# The Build window's transform fields, each called by its row and its axis.
build-pos-x-name = Position X
build-pos-y-name = Position Y
build-pos-z-name = Position Z
build-rot-x-name = Rotation X
build-rot-y-name = Rotation Y
build-rot-z-name = Rotation Z
build-size-x-name = Size X
build-size-y-name = Size Y
build-size-z-name = Size Z

# A field that is one part of what its row's caption names: "Offset U",
# "Path Cut Begin". A translation may put the part first.
labelled-part = { $label } { $part }
name-part-x = X
name-part-y = Y
name-part-z = Z
name-part-u = U
name-part-v = V
name-part-begin = Begin
name-part-end = End
name-part-fov = Field of view
name-part-focus = Focus
name-part-ambiance = Ambiance
name-part-red = Red
name-part-green = Green
name-part-blue = Blue

# What a screen reader calls the Build captions that abbreviate their parts,
# so each field reads as a whole name ("Path Cut Begin").
build-cut-spoken = Path Cut
build-twist-spoken = Twist
build-adv-profile-cut-spoken = Profile Cut
build-adv-dimple-spoken = Dimple
build-adv-slice-spoken = Slice
build-flex-force-spoken = Force
build-spot-spoken = Spot
build-tex-repeats-spoken = Repeats
build-tex-offset-spoken = Offset
build-light-color-spoken = Color

# The chat bar's emoji button and its whisper / say / shout drop-down.
chat-emoji-button-name = Insert emoji
chat-volume-name = Chat volume

# A conversation pane's corner buttons.
conversations-pane-close-name = Close conversation
conversations-pane-add-participants-name = Add participants

# The media controls bar's glyph buttons.
media-controls-play-pause-name = Play or pause
media-controls-back-name = Back
media-controls-forward-name = Forward
media-controls-home-name = Home
media-controls-reload-or-stop-name = Reload or stop
media-controls-mute-toggle-name = Mute
media-controls-zoom-toggle-name = Zoom to media
media-controls-open-external-name = Open in external browser

# The Events search's day steppers.
search-events-day-prev-name = Previous day
search-events-day-next-name = Next day

# The inventory window's icon menu buttons.
inventory-gear-button-name = Inventory options
inventory-add-button-name = Create new

## The status area (viewer-ui-status-bar) — the read-outs on the trailing edge
## of the top menu bar.

# Shown in the location read-out before the region is known (still logging in).
status-bar-connecting = Connecting…
# Shown in the location read-out once the grid has ended the session
# (the disconnect screen).
status-bar-disconnected = Disconnected

# The L$ balance before the first reply from the grid.
status-bar-balance-unknown = L$ --

# The grid clock. The time is always Second Life Time (US Pacific), so the SLT
# marker is fixed; only its placement around the formatted time is a
# translator's call.
status-bar-time = { $time } SLT

# The frame rate read-out.
status-bar-fps = { $fps } fps

# The parcel permission icons carry no text (they are tinted glyph images), so
# there are no string keys for them here.

## The bottom toolbar (viewer-ui-bottom-toolbar) — the persistent strip of
## toggle buttons that open the main floaters. Only Inventory is wired today; the
## rest are disabled placeholders until their own floater tasks land.

bottom-toolbar-chat = Chat
bottom-toolbar-inventory = Inventory
bottom-toolbar-appearance = Appearance
bottom-toolbar-map = Map
bottom-toolbar-minimap = Mini-map
bottom-toolbar-radar = Radar
bottom-toolbar-people = People
# The chat *window* toggle (distinct from the always-visible nearby-chat input
# bar that will sit above the button row).
bottom-toolbar-conversations = Conversations
bottom-toolbar-camera = Camera
# The snapshot (photo) floater toggle — the reference's toolbar "Snapshot"
# command (singular).
bottom-toolbar-snapshot = Snapshot
# The Animation Overrider window; the box beside it switches the overrider.
bottom-toolbar-ao = AO

## The volume panel (viewer-volume-panel): the master control in the bottom bar
## and the per-category pulldown behind its ▲ button. Labels name the mixer buses.
volume-panel-title = Volume
volume-panel-master = Master
volume-panel-sfx = Sounds
volume-panel-ambient = Ambient
volume-panel-ui = UI
volume-panel-music = Music
volume-panel-media = Media
volume-panel-voice = Voice
# What the volume controls' glyph buttons are called, for a screen reader.
volume-panel-toggle-name = Volume controls
volume-mute-master = Mute all sound
volume-mute-sfx = Mute sounds
volume-mute-ambient = Mute ambient sound
volume-mute-ui = Mute UI sounds
volume-mute-music = Mute music
volume-mute-media = Mute media
volume-mute-voice = Mute voice

## The Nearby Media window (viewer-streaming-audio): every media source around
## the agent — the parcel music stream and the media-on-a-prim faces — with
## per-item controls; the reference's `panel_nearby_media`, opened from the
## parcel-audio bar's ▲.
nearby-media-title = Nearby Media
nearby-media-stop-all = Stop All
nearby-media-start-all = Start All
nearby-media-show = Show:
nearby-media-show-all = All
nearby-media-show-within-parcel = In this Parcel
nearby-media-show-outside-parcel = Outside this Parcel
nearby-media-show-on-others = On other Avatars
nearby-media-col-playing = On
nearby-media-col-name = Name
# The list's name for the parcel's music stream row.
nearby-media-parcel-audio = Parcel Streaming Audio
nearby-media-parcel-media = Parcel Streaming Media
# A media face with neither a title nor a URL.
nearby-media-empty = <empty>
# Appended to the name of media that is playing.
nearby-media-playing = (playing)
nearby-media-copy-url = Copy URL
nearby-media-copy-data = Copy Data

## The Stand Up / Stop flycam / Stop Flying state button
## (viewer-sit-target-and-stand-button) — the reference's combined stand /
## stop-flying panel, in the toolbar's reserved leading slot. Only one is ever
## shown: Stand while seated, Stop flycam in flycam, Stop Flying while flying.

stand-button-stand = Stand Up
stand-button-stop-flycam = Stop flycam
stand-button-stop-flying = Stop Flying
## The inventory filters floater (viewer-inventory-advanced-filters).

inventory-filters-title = Inventory Filters
inventory-filter-animations = Animations
inventory-filter-calling-cards = Calling cards
inventory-filter-clothing = Clothing
inventory-filter-gestures = Gestures
inventory-filter-landmarks = Landmarks
inventory-filter-materials = Materials
inventory-filter-notecards = Notecards
inventory-filter-objects = Objects
inventory-filter-scripts = Scripts
inventory-filter-sounds = Sounds
inventory-filter-textures = Textures
inventory-filter-snapshots = Snapshots
inventory-filter-settings = Settings
inventory-filter-all = All
inventory-filter-none = None
inventory-filter-worn = Worn only
inventory-filter-since-login = Since login
inventory-filter-newer-than = Newer than
inventory-filter-older-than = Older than
inventory-filter-hours-label = Hours
inventory-filter-days-label = Days
inventory-filter-reset = Reset

## The avatar picker floater (viewer-inventory-share-picker).

avatar-picker-title = Choose Resident
avatar-picker-tab-search = Search
avatar-picker-tab-friends = Friends
avatar-picker-tab-near-me = Near me
avatar-picker-go = Go
# Shown in the results list when a search matched nobody.
avatar-picker-not-found = No residents found
avatar-picker-ok = OK
avatar-picker-cancel = Cancel

## The group picker floater (viewer-region-estate-group-picker).

group-picker-title = Choose Group
group-picker-tab-mine = My groups
group-picker-tab-search = Search
group-picker-go = Go
# The row that answers "no group at all", offered only where a control may
# clear the group it sets.
group-picker-none = (none)
# Shown in the list when the agent belongs to no groups at all.
group-picker-no-groups = You are not in any groups
# Shown in the list when a directory search matched nothing.
group-picker-not-found = No groups found
group-picker-ok = OK
group-picker-cancel = Cancel
## The item properties floater + Open previews
## (viewer-inventory-open-and-properties).

item-properties-title = Item Properties
item-properties-name = Name:
item-properties-description = Description:
item-properties-creator = Creator:
item-properties-owner = Owner:
item-properties-acquired = Acquired:
item-properties-you-can = You can:
item-properties-modify = Modify
item-properties-copy = Copy
item-properties-transfer = Transfer
item-properties-group = Group:
item-properties-share = Share
item-properties-anyone = Anyone:
item-properties-next-owner = Next owner:
item-properties-for-sale = For sale
item-properties-sale-original = Original
item-properties-sale-copy = Copy
item-properties-sale-contents = Contents
landmark-teleport = Teleport
animation-play-inworld = Play in world
animation-stop = Stop

## The About Landmark floater (viewer-about-landmark-floater).

about-landmark-title = About Landmark
about-landmark-name = Title:
about-landmark-notes = Notes:
about-landmark-region = Region:
about-landmark-parcel = Parcel:
about-landmark-maturity = Rating:
about-landmark-maturity-pg = General
about-landmark-maturity-mature = Moderate
about-landmark-maturity-adult = Adult
about-landmark-owner = Owner:
about-landmark-traffic = Traffic:
about-landmark-area = Area:
about-landmark-creator = Creator:
about-landmark-acquired = Acquired:
about-landmark-slurl = SLURL:
about-landmark-show-on-map = Show on Map
about-landmark-copy-slurl = Copy SLURL
about-landmark-loading = (loading)
about-landmark-no-image = (no image)
about-landmark-unavailable = (parcel details unavailable)
about-landmark-unreadable = (unreadable landmark)
about-landmark-parcel-unnamed = (no name)

## The Places window (viewer-places-landmarks, floater_places.xml).

places-title = Places
places-tab-favorites = Favorites
places-tab-landmarks = Landmarks
places-tab-history = Teleport History
places-filter-placeholder = Filter My Places
places-col-name = Name
places-col-position = Position
places-col-date = Date
places-teleport = Teleport
places-show-on-map = Map
places-about = Profile
# Spoken names of the glyph buttons.
places-add-name = Add a landmark or a folder
places-delete-name = Delete the selected places
places-options-name = Places options
places-no-match = No matching places found.
places-empty-favorites = Move landmarks to the Favorites folder to see them here.
places-empty-landmarks = You have no landmarks yet.
places-empty-history = You have not teleported anywhere yet.
places-folder-landmarks = Landmarks
places-folder-favorites = Favorites
places-history-today = Today
places-history-yesterday = Yesterday
places-history-two-days = 2 days ago
places-history-three-days = 3 days ago
places-history-four-days = 4 days ago
places-history-five-days = 5 days ago
places-history-six-days = 6 days and older
places-history-month = 1 month and older
places-history-six-months = 6 months and older
places-menu-teleport = Teleport
places-menu-about = About Landmark
places-menu-view = View
places-menu-show-on-map = Show on Map
places-menu-copy-slurl = Copy SLurl
places-menu-create-pick = Create Pick
places-menu-rename = Rename
places-menu-move = Move to Folder
places-menu-delete = Delete
places-menu-forget = Remove from History
places-menu-landmark-here = Landmark This Place
places-menu-new-folder = New Folder
places-menu-expand-all = Expand all folders
places-menu-collapse-all = Collapse all folders
places-menu-sort-date = Sort by Date
places-menu-zone = Time Zone
places-menu-zone-utc = UTC
places-menu-zone-slt = Second Life Time
places-menu-zone-local = Local Time
places-menu-show-position = Show Position
places-menu-show-date = Show Date
places-menu-clear-history = Clear Teleport History

## The Create Landmark window (viewer-places-landmarks,
## floater_create_landmark.xml).

create-landmark-title = Create Landmark
create-landmark-name = Name:
create-landmark-folder = Landmark location:
create-landmark-notes = My notes:
create-landmark-new-folder = Create new folder
create-landmark-ok = OK
create-landmark-cancel = Cancel

## The notecard viewer & editor floater (viewer-notecard-editor).

notecard-save = Save
notecard-readonly-note = You do not have permission to modify this notecard.
notecard-status-loading = Loading…
notecard-status-saving = Saving…
notecard-status-saved = Saved.
notecard-status-save-failed = Save failed.
notecard-status-decode-failed = This notecard could not be read.
menu-embedded-item = Open
menu-embedded-open = Open
menu-embedded-copy-to-inventory = Copy to Inventory
notecard-status-drop-restricted = That item's next-owner permissions are restricted, so it cannot go in a notecard.

## The LSL script editor floater (viewer-lsl-editor-save-compile).

script-save = Save & Compile
script-readonly-note = You do not have permission to modify this script.
script-running = Running
script-reset = Reset
script-experience = Experience: { $name }
script-status-loading = Loading…
# The grid refused to send the script's source.
script-status-load-failed = The script could not be loaded.
script-status-saving = Saving & compiling…
script-status-saved = Saved.
script-status-compile-failed = Compilation failed.
script-status-save-failed = Save failed.
script-error-at = Line { $line }, column { $column }: { $message }
script-error-at-line = Line { $line }: { $message }
script-error-nopos = { $message }
script-find = Search / Replace…
script-go-to-line = Go to line…
script-outline = Jump to…
script-outline-name = Outline
# The code editor's signature and hover tips: what else is worth knowing about
# a library function.
code-assist-sleep = Sleeps { $seconds } s after each call
code-assist-deprecated = Deprecated
code-assist-god-mode = Only a grid god may use this

# The code editor's Search / Replace and Go to Line windows
# (sl-viewer-ui-widgets ui_code_editor), after the reference's
# floater_search_replace.xml and floater_goto_line.xml.
find-replace-title = Search / Replace
find-replace-search = Search
find-replace-replace = Replace
find-replace-case-insensitive = Case Insensitive
find-replace-search-up = Search Up
find-replace-search-button = Search
find-replace-replace-button = Replace
find-replace-replace-all-button = Replace All
go-to-line-title = Go to Line
go-to-line-label = Go to line
go-to-line-ok = OK

## The inventory gallery (viewer-inventory-gallery).

inventory-gallery-title = Inventory Gallery

## The avatar profile floater (viewer-social-profiles). Labels follow the
## reference's legacy in-viewer profile (the Vintage skin's panel_profile_*).

profile-title = Profile
profile-tab-second-life = 2nd Life
profile-tab-web = Web
profile-tab-picks = Picks
profile-tab-classifieds = Classifieds
profile-tab-first-life = 1st Life
profile-tab-notes = Notes
profile-name = Name:
profile-key = Key:
profile-online = Online
profile-offline = Offline
profile-online-unknown = Unknown
profile-birthdate = Birthdate:
profile-account = Account:
profile-account-resident = Resident
profile-account-trial = Trial
profile-account-charter = Charter Member
profile-account-employee = Linden Lab Employee
profile-payment-on-file = Payment Info On File
profile-payment-used = Payment Info Used
profile-payment-none = No Payment Info On File
profile-partner = Partner:
profile-partner-none = None
profile-groups = Groups:
profile-groups-none = None
profile-about = About:
profile-show-in-search = Show in search
profile-save = Save
profile-discard = Discard
profile-im = Instant Message
profile-offer-teleport = Offer Teleport
profile-add-friend = Add Friend
profile-remove-friend = Remove Friend
profile-block = Block
# Files the shown avatar under one of the user's own contact sets.
profile-add-to-contact-set = Add to Set…
profile-copy-slurl = Copy SLURL
profile-find-on-map = Find on Map
profile-invite-to-group = Invite to Group
profile-pay = Pay
profile-web-url = URL:
profile-web-none = (no profile URL)
profile-web-loading = Loading…
profile-web-loaded = Page loaded in { $seconds } s
profile-first-life-about = About:
profile-notes-hint = Make notes about this person here. No one else can see your notes.
profile-loading = (loading)
# Shown for a pick / classified location that moves to the agent's current
# parcel on the next save.
profile-location-pending = (will update after save)
profile-picks-header = Tell everyone about your favorite places.
profile-picks-none = No Picks
profile-pick-new = New…
profile-pick-delete = Delete…
profile-pick-name = Name:
profile-pick-desc = Description:
profile-pick-location = Location:
profile-pick-teleport = Teleport
profile-pick-show-on-map = Show on Map
profile-pick-set-location = Set Location
profile-pick-save = Save Pick
profile-classifieds-none = No Classifieds
profile-classified-new = New…
profile-classified-delete = Delete…
profile-classified-name = Title:
profile-classified-desc = Description:
profile-classified-location = Location:
profile-classified-category = Category:
profile-classified-content-type = Content Type:
profile-classified-general = General Content
profile-classified-moderate = Moderate Content
profile-classified-auto-renew = Auto renew each week
profile-classified-price = Price for listing:
profile-classified-creation-date = Creation date:
profile-classified-teleport = Teleport
profile-classified-map = Map
profile-classified-set-location = Set to Current Location
profile-classified-save = Save
profile-classified-publish = Publish
profile-classified-cancel = Cancel
profile-category-any = Any Category
profile-category-shopping = Shopping
profile-category-land-rental = Land Rental
profile-category-property-rental = Property Rental
profile-category-special-attraction = Special Attraction
profile-category-new-products = New Products
profile-category-employment = Employment
profile-category-wanted = Wanted
profile-category-service = Service
profile-category-personal = Personal
# The People list's per-friend Profile action button.
people-action-profile = Profile
# The Share area: the whole profile floater accepts inventory drops.
profile-share = Share:
profile-share-hint = Drop inventory items here to give them to this person.
# An unset profile / pick / classified image box.
profile-image-none = (no image)

## The in-viewer web browser floater (web_floater.rs).

web-floater-title = Web Browser

## The minimap floater (minimap.rs).

minimap-floater-title = Mini-map
# Compass labels around the map edge.
minimap-compass-north = N
minimap-compass-north-east = NE
minimap-compass-east = E
minimap-compass-south-east = SE
minimap-compass-south = S
minimap-compass-south-west = SW
minimap-compass-west = W
minimap-compass-north-west = NW
# Hover tooltip: an avatar's name and distance in metres.
minimap-tooltip-avatar = { $name } ({ $distance } m)
# Hover tooltip: an avatar whose altitude is unknown (beyond draw distance).
minimap-tooltip-avatar-far = { $name } (> { $distance } m)
minimap-tooltip-region = Region: { $name }
minimap-tooltip-parcel = Parcel: { $name }
minimap-tooltip-owner = Owner: { $name }
# A for-sale parcel's price and area.
minimap-tooltip-sale = For sale: L$ { $price } ({ $area } m²)
minimap-tooltip-hint-teleport = Double-click to teleport
minimap-tooltip-hint-map = Double-click to open the world map
# A View Profiles line for an avatar whose name has not arrived yet.
minimap-menu-name-loading = (loading)

## The avatar radar floater (radar.rs, viewer-avatar-radar): the nearby-avatar
## table, its enter / leave reports, and the row actions.

radar-title = Radar
radar-filter-placeholder = Filter by name
# The label beside the range-limit checkbox and its metres field.
radar-limit-range = Limit range (m)
# The counts line above the table.
radar-counts = { $total } nearby — { $region } in region, { $chat } in chat range
# Column headers. Region and status are glyph columns: the region dot is
# filled for a fully-streamed avatar and hollow for a coarse-only one, and the
# status column shows T (typing), S (sitting) and A (away) letter glyphs.
radar-col-name = Name
radar-col-region = ●
radar-col-status = TSA
radar-col-title = Title
radar-col-payment = $
radar-col-age = Age
radar-col-seen = Seen
radar-col-range = Range
# The avatar's render cost (ARC), dimmed while the viewer is drawing them as a
# flat jellydoll instead (viewer-avatar-complexity-limit).
radar-col-complexity = Cost
# The avatar's complexity as the region states it from every viewer's reports
# (Second Life only; empty elsewhere — protocol-avatar-render-info).
radar-col-reported = Reported
# What the region column's dot says to a screen reader: a fully-streamed
# avatar's position is exact, a coarse-only one's approximate.
radar-position-exact = Position exact
radar-position-approximate = Position approximate
# The trailing action buttons, acting on the selected row.
radar-action-profile = Profile
radar-action-im = IM
# Alert lines; each is prefixed with the avatar's name by the reporter. The
# -unknown variants are used when the distance is unknown (coarse altitude).
radar-alert-chat-enter = entered chat range ({ $distance } m).
radar-alert-chat-enter-unknown = entered chat range.
radar-alert-chat-leave = left chat range.
radar-alert-draw-enter = entered draw distance ({ $distance } m).
radar-alert-draw-enter-unknown = entered draw distance.
radar-alert-draw-leave = left draw distance.
radar-alert-sim-enter = entered the region ({ $distance } m).
radar-alert-sim-enter-unknown = entered the region.
radar-alert-sim-leave = left the region.
radar-alert-age = triggered the age alert. Age: { $days } day(s).

## The world-map floater (world_map.rs).

worldmap-floater-title = World Map
worldmap-tooltip-region = Region: { $name }
# The region's agent count from the map data.
worldmap-tooltip-region-agents = { $count } avatars
worldmap-maturity-general = Rating: General
worldmap-maturity-moderate = Rating: Moderate
worldmap-maturity-adult = Rating: Adult
worldmap-maturity-above-preference = Above your content rating preference
# An avatar-locations marker's count.
worldmap-tooltip-agents = { $count } avatars here
worldmap-tooltip-telehub = Telehub: { $name }
worldmap-tooltip-infohub = Infohub: { $name }
# A land-for-sale marker's parcel name, price and area.
worldmap-tooltip-land-sale = For sale: { $name } — L$ { $price } ({ $area } m²)
worldmap-tooltip-event = Event: { $name }
worldmap-location-none = Click the map to select a location
# The clicked spot is being asked about; the map knows no region there yet.
worldmap-location-loading = Loading…
# The grid says there is no region at the clicked spot.
worldmap-location-invalid = Invalid location
# Runs the region-name search in the field beside it.
worldmap-button-find = Find
# The grid finished a search and no region matched.
worldmap-results-none-found = None found.
worldmap-button-teleport = Teleport
worldmap-button-copy-slurl = Copy SLURL
worldmap-button-show-selection = Show Selection
worldmap-button-clear = Clear
# The first entry of the map's list of friends to track, chosen while none is.
worldmap-friends-none = My Friends Online
# What a screen reader calls that list.
worldmap-friends-name = Friend to track
# The first entry of the map's list of landmarks to track.
worldmap-landmarks-none = My Landmarks
worldmap-landmarks-name = Landmark to track
worldmap-layer-people = People
worldmap-layer-infohubs = Telehubs
worldmap-layer-land-sale = Land for Sale
worldmap-layer-events = Events
worldmap-layer-mature-events = Moderate Events
worldmap-layer-adult-events = Adult Events
worldmap-layer-region-names = Region Names

# The Search floater (viewer-search-floater): the Firestorm fsfloatersearch
# reproduction — a tab strip of result tables plus a shared details pane.
search-title = Search
# What a search box with no prompt of its own is called, for a screen reader
# and a test locator.
search-field-name = Search
search-query-label = Search:
search-button = Search
search-maturity-label = Show:
search-maturity-general = General
search-maturity-moderate = Moderate
search-maturity-adult = Adult
search-online-only = Online only
search-tab-web = Web
search-tab-people = People
search-tab-groups = Groups
search-tab-events = Events
search-tab-places = Places
search-tab-land = Land
search-tab-classifieds = Classifieds
search-label-category = Category:
search-label-saletype = For sale:
search-label-sort = Sort by:
search-prev = ‹ Prev
search-next = Next ›
# The result-table column headers.
search-col-name = Name
search-col-members = Members
search-col-traffic = Traffic
search-col-price = Price
search-col-area = Area
search-col-ppm = L$/m²
search-col-type = Type
search-col-date = Date
search-land-ascending = Ascending
search-label-price-max = Max price:
search-label-area-min = Min area:
# The Events tab date-mode radio.
search-events-current = Upcoming
search-events-bydate = By date
# The shared details pane's action buttons.
search-detail-profile = Open Profile
search-detail-message = Send Message
search-detail-friend = Add Friend
search-detail-chat = Join Chat
search-detail-join = Join Group
search-detail-teleport = Teleport
search-detail-map = Show on Map
search-detail-remind = Remind me
# The shared details pane's value lines. A date, a duration, a traffic figure
# and an amount arrive already formatted by the grid or the viewer.
search-detail-born = Born { $date }
search-detail-partnered = Partnered
search-detail-members = { $count ->
    [one] { $count } member
   *[other] { $count } members
}
search-detail-open-enrollment = Open enrollment
search-detail-invitation-only = Invitation only
search-detail-traffic = Traffic: { $traffic }
search-detail-event-when = { $date } • { $minutes } min
search-detail-cover = Cover: { $amount }
search-detail-free = Free
search-detail-classified-price = { $price } / wk
# A result table's status line under it.
search-count-showing = Showing { $first }–{ $last }
search-count-no-results = No results
search-count-disabled = Search is disabled on this grid
search-count-banned-word = The search text holds a word the grid refuses
search-count-too-short = The search text is too short
# No rating the account is shown is ticked.
search-count-no-rating = Tick at least one content rating you can see
search-count-nothing-found = Nothing found
search-count-no-answer = The grid did not answer this search
search-count-searching = Searching…
# The Events tab's day stepper label, in By date mode.
search-events-today = Today
search-events-tomorrow = Tomorrow
search-events-yesterday = Yesterday
search-events-days-ahead = { $days ->
    [one] +{ $days } day
   *[other] +{ $days } days
}
search-events-days-ago = { $days ->
    [one] { $days } day ago
   *[other] { $days } days ago
}
# A land result's type when the grid's land products do not name it.
search-land-type-unknown = Unknown
# The Land tab's sale-type and sort filters.
search-land-sale-all = All
search-land-sale-auction = Auction
search-land-sale-mainland = Mainland
search-land-sale-estate = Estate
search-land-sort-price = Price
search-land-sort-name = Name
search-land-sort-area = Area
search-land-sort-ppm = Price / m²
# The Places tab's category filter.
search-places-category-any = Any
search-places-category-linden = Linden
search-places-category-residential = Residential
search-places-category-commercial = Commercial
search-places-category-industrial = Industrial
search-places-category-parks = Parks & Rec
search-places-category-other = Other
search-places-category-adult = Adult
# The Classifieds tab's category filter, and a classified's category in the
# details pane.
search-classified-category-any = Any
search-classified-category-shopping = Shopping
search-classified-category-land-rental = Land Rental
search-classified-category-property-rental = Property Rental
search-classified-category-attraction = Attraction
search-classified-category-new-products = New Products
search-classified-category-employment = Employment
search-classified-category-wanted = Wanted
search-classified-category-service = Service
search-classified-category-personal = Personal
search-classified-category-unknown = Category { $number }
# The Events tab's category filter.
search-event-category-any = Any
search-event-category-discussion = Discussion
search-event-category-sports = Sports
search-event-category-live-dj = Live DJ
search-event-category-live-music = Live Music
search-event-category-commercial = Commercial
search-event-category-nightlife = Nightlife
search-event-category-games = Games/Contests
search-event-category-pageants = Pageants
search-event-category-education = Education
search-event-category-arts = Arts and Culture
search-event-category-charity = Charity/Support
search-event-category-miscellaneous = Miscellaneous

# Build tools (the object edit floater, viewer-object-edit-floater-shell).
build-tools-floater-title = Build Tools
build-tool-move = Move
build-tool-rotate = Rotate
build-tool-stretch = Stretch
build-toggle-snap = Snap to grid
build-toggle-local-frame = Local axes
build-toggle-edit-linked = Edit linked parts
build-toggle-stretch-both = Stretch both sides
build-grid-unit-label = Grid unit (m)
build-position-label = Position
build-rotation-label = Rotation
build-size-label = Size
build-tab-general = General
build-tab-object = Object
build-tab-features = Features
build-tab-texture = Texture
build-tab-content = Content
build-tab-placeholder = Not implemented yet

# Content tab + Object Contents floater (viewer-prim-inventory-editing).
build-content-no-target = No object selected
build-content-loading = Loading contents…
build-content-unreadable = Could not read the contents
build-content-count = { $count ->
    [one] { $count } item
   *[other] { $count } items
}
build-content-new-script = New Script
build-content-new-script-name = New Script
build-content-rename = Rename
build-content-remove = Remove
build-content-refresh = Refresh
build-content-no-modify = You do not have permission to modify this object's contents.
build-content-item-no-modify = That item is not modifiable.
build-content-state-adding = …adding
build-content-state-deleting = …deleting
build-content-state-refreshing = …refreshing
object-contents-floater-title = Object Contents

## Buy and Buy Contents (viewer-object-pie-buy-take-chain): the floaters a
## purchase opens (floater_buy_object.xml, floater_buy_contents.xml).
buy-object-title = Buy { $name }
buy-object-copy-title = Buy a copy of { $name }
buy-object-list = Object for sale
buy-object-contains = Contains:
buy-item-list = Contents
buy-object-price = Buy for { $currency }{ $amount } from:
buy-object-owner = { $name }?
buy-contents-title = Buy Contents
buy-contents-contains = { $name } contains:
buy-contents-price = Buy for { $currency }{ $amount } from { $name }?
buy-contents-wear = Wear clothing now
buy-no-copy = {" "}(no copy)
buy-no-modify = {" "}(no modify)
buy-no-transfer = {" "}(no transfer)
buy-owner-loading = (loading…)
buy-loading = Loading…
buy-button-buy = Buy
buy-button-cancel = Cancel
object-contents-none = Nothing to show
object-contents-copy = Copy To Inventory
object-contents-copy-wear = Copy And Wear
object-contents-no-folder = Your inventory is not ready yet — try again in a moment.
object-contents-wear-note = Copied to your inventory; wear them from there.

## Pay Resident and the object's Pay (viewer-money-economy-ui): the pay windows
## (floater_pay.xml, floater_pay_object.xml).
pay-title-resident = Pay Resident
pay-title-group = Pay Group
pay-name-loading = (loading…)
pay-via-object = Via object:
pay-amount-text = Or, choose amount:
pay-message-label = Payment message (optional):
# The amount and message fields' names, as a screen reader says them.
pay-amount-name = Amount to pay
pay-message-name = Payment message
pay-button-pay = Pay
pay-button-cancel = Cancel
pay-giving = You want to give

## Buy L$ (viewer-money-economy-ui): the legacy currency window
## (floater_buy_currency.xml) and the packs page (floater_buy_currency_html.xml).
buy-currency-title = Buy L$
buy-currency-html-title = Buy Currency
buy-currency-need-more = You need more { $symbol }
buy-currency-buying = Buy { $symbol }
buy-currency-you-need = You need
buy-currency-balance = You now have
buy-currency-required = You should buy at least
buy-currency-choose = Choose amount to buy
buy-currency-amount-name = Amount to buy
buy-currency-estimate = Approx. { $amount }
buy-currency-estimating = Estimating...
buy-currency-total = Your new balance will be
buy-currency-exchange-note = Re-enter amount to see the latest exchange rate.
buy-currency-repurchase = After you receive your L$, you should try your purchase again.
buy-currency-contacting = Contacting LindeX...
buy-currency-buy = Buy now
buy-currency-cancel = Cancel
buy-currency-cannot-buy = Unable to Buy
# The confirmation's [ACTION] (llfloaterbuycurrency.cpp's "Buy L$ [LINDENS]
# for approx. [LOCALAMOUNT]").
buy-currency-action = Buy { $symbol } { $lindens } for approx. { $amount }
buy-object-this-item-costs = This item costs
# The status bar's button beside the balance (panel_status_bar.xml's buyL).
status-buy-currency = BUY L$

## Sell Land (viewer-land-transactions, floater_sell_land.xml).

sell-land-title = Sell Land
sell-land-parcel = Parcel:
sell-land-size = Size:
# The parcel's size: { $area } square metres.
sell-land-area = { $area } m²
sell-land-to-sell = To sell this parcel:
sell-land-step-price = 1. Set a price:
sell-land-step-price-help = Choose an appropriate price.
sell-land-currency = L$
# The price field's accessible name.
sell-land-price-name = Sale price in L$
# The rate under a typed price: { $rate } L$ per square metre, to two places.
sell-land-per-meter = (L${ $rate } per m²)
sell-land-step-buyer = 2. Sell the land to:
sell-land-step-buyer-help = Choose whether to sell to anyone or a particular buyer.
sell-land-select-one = - Select one -
sell-land-anyone = Anyone
sell-land-specific-person = Specific person:
sell-land-select = Select
sell-land-step-objects = 3. Sell the objects with the land?
sell-land-step-objects-help = Land owner's transferable objects on parcel will change ownership.
# The hidden "nothing chosen yet" option of the objects choice.
sell-land-objects-none = None
sell-land-objects-no = No, keep ownership of objects
sell-land-objects-yes = Yes, sell objects with land
sell-land-show-objects = Show Objects
sell-land-final = REMEMBER: All sales are final.
sell-land-set-for-sale = Set Land For Sale
sell-land-cancel = Cancel

## Buy Land (viewer-money-economy-ui, floater_buy_land.xml).

buy-land-title = Buy Land
buy-land-region = Region: { $name } ({ $rating })
buy-land-region-type = Type: { $product }
buy-land-estate = Estate: { $name }
buy-land-estate-owner = Estate Owner: { $name }
buy-land-rating-pg = General
buy-land-rating-mature = Moderate
buy-land-rating-adult = Adult
buy-land-rating-unknown = Unknown
buy-land-unknown = (unknown)
buy-land-name-loading = (loading…)
buy-land-purchased-land = Purchased land in this region:
buy-land-can-resell = May be resold.
buy-land-can-not-resell = May not be resold.
buy-land-can-change = May be joined or subdivided.
buy-land-can-not-change = May not be joined or subdivided.
buy-land-covenant-text = You must agree to the Estate Covenant:
buy-land-covenant-name = Estate covenant
buy-land-level-name = Membership level
buy-land-agree = I Agree to the Covenant Defined Above.
buy-land-loading = (loading…)
buy-land-no-parcel-selected = (no parcel selected)
buy-land-no-land-selected = No land selected.
buy-land-cant-buy-for-group = You do not have permission to buy land for your active group.
buy-land-parcel-not-for-sale = The selected parcel is not for sale.
buy-land-group-already-owns = The group already owns the parcel.
buy-land-you-already-own = You already own the parcel.
buy-land-set-to-sell-to-other = The selected parcel is set to sell to another party.
buy-land-no-public-land = The selected area has no public land.
buy-land-processing =
    Processing your purchase...

    (This may take a minute or two.)
# Followed directly by the economy helper's own message.
buy-land-fetching-error = There has been an error while fetching land buying information.{ " " }
buy-land-waiting = Asking the grid what this purchase takes…
buy-land-buying-will = Buying this land will:
buy-land-buying-for-group = Buying land for group will:
buy-land-cannot-buy-now = Cannot buy now:
buy-land-not-for-sale = Not for sale:
buy-land-must-upgrade = Your account must be upgraded to own land.
buy-land-cant-own-land = Your account can own land.
buy-land-land-holdings = You hold { $area } m² of land.
buy-land-pay-to-for-land = Pay { $amount } to { $seller } for this land
buy-land-buy-for-us = Buy { $amount } for approx. { $estimate },
buy-land-currency-action = Buy additional { $symbol }
buy-land-currency-estimate = for approx. { $estimate }
buy-land-currency-estimating = (estimating…)
buy-land-currency-amount-name = Amount to buy
buy-land-parcel-meters = This parcel is { $area } m²
buy-land-premium-land = This land is premium, and will charge as { $area } m².
buy-land-discounted-land = This land is discounted, and will charge as { $area } m².
buy-land-meters-supports-object = { $area } m² supports { $objects } objects
buy-land-sold-with-objects = sold with objects
buy-land-sold-without-objects = objects not included
buy-land-info-price = { $symbol } { $price } ({ $symbol } { $persqm }/m²) { $objects }
buy-land-insufficient-land-credits = The group { $group } will need sufficient contributed land use credits to cover this parcel before the purchase will complete.
buy-land-have-enough = You have { $amount }, which is enough to buy this land.
buy-land-not-enough = You have only { $amount }, and need { $needed } more.
buy-land-balance-left = After the purchase, you will have { $amount } left.
buy-land-balance-needed = You need to buy at least { $amount } to afford this land.
buy-land-remove-contribution = Remove { $area } m² of contribution from group.
buy-land-error-web = Go to website
buy-land-purchase = Purchase
buy-land-cancel = Cancel

## The Money Tracker (viewer-money-economy-ui, floater_fs_money_tracker.xml).
money-tracker-title = Money Tracker
money-tracker-col-time = Time
money-tracker-col-name = Name
money-tracker-col-amount = Amount
money-tracker-name-waiting = (Waiting)
money-tracker-summary = Paid { $paid }, received { $received }
money-tracker-always-track = Track when closed
money-tracker-clear = Clear
money-tracker-copy = Copy as CSV
money-tracker-delete = Delete

## The Animation Overrider window (viewer-animation-overrider, floater_ao.xml
## and panel_ao.xml).
ao-title = Animation Overrider
ao-no-sets-loaded = No Sets Loaded
ao-no-animations-loaded = No Animations Loaded
ao-track-main = Main
ao-more = more
ao-less = less
ao-previous = <
ao-next = >
ao-sits-small = Sits
ao-activate = { "✓" }
ao-default = Default
ao-add = +
ao-remove = -
ao-sit-override = Override Sits
ao-smart = Be smart
ao-disable-stands-in-mouselook = Disable Stands in Mouselook
ao-move-up = { "▲" }
ao-move-down = { "▼" }
ao-rename = Rename
ao-trash = Delete
ao-track-add = +
ao-cycle = Cycle
ao-randomize = Randomize order
ao-cycle-time-label = Cycle time (secs):
ao-reload = Reload
ao-reloading = Reloading Config
ao-please-wait = Please Wait
ao-cm-expand = Expand
ao-cm-collapse = Collapse
ao-cm-rename-group = Rename group...
ao-cm-move-out = Move out of group
ao-cm-find-original = Find Original
ao-cm-delete = Delete
ao-add-blank = New empty set...
ao-add-clone = Clone current set...
# Spoken names of the glyph buttons and the list, from the reference's
# tooltips.
ao-list-name = Animations
ao-activate-name = Activate this animation set now.
ao-add-name = Create a new animation set.
ao-remove-name = Remove this animation set.
ao-move-up-name = Move the selected animation or animation group up in the list.
ao-move-down-name = Move the selected animation or animation group down in the list.
ao-track-add-name = Add a new independent animation track to this state.
ao-previous-name = Switch to previous animation of the current state.
ao-next-name = Switch to next animation of the current state.

## The Appearance window (viewer-outfit-editor, floater_my_appearance.xml).
appearance-title = Appearance
appearance-tab-outfits = Outfits
appearance-tab-wearing = Wearing
appearance-tab-add-more = Add More
appearance-filter-placeholder = Filter outfits and items
appearance-col-name = Name
# Where a saved outfit is worn, unchanged.
appearance-status-worn = Now wearing: { $name }
appearance-status-unsaved = Now wearing: { $name } (unsaved changes)
appearance-status-none = Now wearing no saved outfit
# After the name of an item or an outfit in the lists.
appearance-worn = (worn)
# After the name of a clothing type nothing is worn of.
appearance-slot-empty = nothing worn
appearance-attachments = Attachments
appearance-clothing = Clothing
appearance-body-parts = Body Parts
appearance-add-all = All
appearance-add-objects = Objects
appearance-type-shape = Shape
appearance-type-skin = Skin
appearance-type-hair = Hair
appearance-type-eyes = Eyes
appearance-type-shirt = Shirt
appearance-type-pants = Pants
appearance-type-shoes = Shoes
appearance-type-socks = Socks
appearance-type-jacket = Jacket
appearance-type-gloves = Gloves
appearance-type-undershirt = Undershirt
appearance-type-underpants = Underpants
appearance-type-skirt = Skirt
appearance-type-alpha = Alpha
appearance-type-tattoo = Tattoo
appearance-type-physics = Physics
appearance-type-universal = Universal
appearance-wear = Wear
appearance-take-off = Take Off
appearance-save = Save
appearance-save-as = Save As
appearance-undo = Undo Changes
appearance-options = Options
# The name Save As proposes when no saved outfit is worn.
appearance-new-outfit = New Outfit
# The arrows of a clothing layer; the outermost layer is on top of the list.
appearance-move-out = Move this layer up, further from the body
appearance-move-in = Move this layer down, closer to the body
appearance-menu-replace = Wear - Replace Current Outfit
appearance-menu-add = Wear - Add to Current Outfit
appearance-menu-remove = Take Off - Remove from Current Outfit
appearance-menu-rename = Rename Outfit
appearance-menu-overwrite = Save to this Outfit
appearance-menu-delete = Delete Outfit
appearance-menu-wear = Wear
appearance-menu-take-off = Take Off
appearance-menu-edit = Edit
appearance-menu-show-original = Show Original
appearance-menu-expand-all = Expand all folders
appearance-menu-collapse-all = Collapse all folders
appearance-menu-sort-name = Sort by Name
appearance-menu-sort-newest = Sort by Most Recent
appearance-menu-whole-outfit = Show entire outfit in search
appearance-menu-copy-list = Copy outfit list to clipboard

## The Favorite Wearables window (viewer-wearable-favorites,
## floater_fs_wearable_favorites.xml).
favorites-title = Favorite Wearables
favorites-all = All Favorites
favorites-col-name = Name
favorites-worn = (worn)
favorites-filter-placeholder = Filter Wearables
favorites-empty = Drag wearable items here to add to list.
favorites-no-match = No matching items found.
# Spoken names of the glyph buttons, from the reference's tooltips.
favorites-new-folder-name = Create new favorites folder
favorites-rename-folder-name = Rename selected favorites folder
favorites-delete-folder-name = Delete selected favorites folder
favorites-options-name = Wearable favorites options
favorites-remove-name = Remove wearable from favorites list
favorites-menu-wear = Wear
favorites-menu-take-off = Take Off
favorites-menu-edit = Edit
favorites-menu-show-original = Show Original
favorites-menu-assign = Assign to Folder
favorites-menu-remove = Remove from Favorites
favorites-menu-sort-name = Sort by Name
favorites-menu-sort-newest = Sort by Most Recent
favorites-menu-sort-type = Sort by Type

## The Gestures window (viewer-gesture-management-ui, floater_gesture.xml).
gestures-title = Gestures
gestures-col-active = {""}
gestures-col-name = Name
gestures-col-trigger = Chat
gestures-col-key = Key
gestures-active-mark = •
gestures-playing = (Playing)
gestures-filter-placeholder = Filter gestures
gestures-show-active-only = Show active only
gestures-enabled = My gestures are enabled
gestures-new = New
gestures-activate = Activate
gestures-deactivate = Deactivate
gestures-play = Play
gestures-stop = Stop
gestures-edit = Edit
gestures-delete = Delete
gestures-menu-activate = Activate/Deactivate selected gesture
gestures-menu-rename = Rename
gestures-menu-copy = Copy
gestures-menu-paste = Paste
gestures-menu-copy-uuid = Copy UUID
gestures-menu-save-to-outfit = Save to current outfit
gestures-menu-edit = Edit

## The gesture editor (viewer-gesture-management-ui,
## floater_preview_gesture.xml).
gesture-editor-title = Gesture: { $name }
gesture-description = Description:
gesture-trigger = Trigger:
gesture-replace = Replace with:
gesture-shortcut-key = Shortcut Key:
gesture-none = None
gesture-modifier-shift = Shift
gesture-modifier-ctrl = Ctrl
gesture-library = Library:
gesture-library-animation = Animation
gesture-library-sound = Sound
gesture-library-chat = Chat
gesture-library-wait = Wait
gesture-add = Add >>
gesture-steps = Steps:
gesture-up = Up
gesture-down = Down
gesture-remove = Remove
gesture-options-none = (options)
gesture-options-animation = Animation to play:
gesture-options-sound = Sound to play:
gesture-options-chat = Chat to say:
gesture-options-wait = Wait:
gesture-animation-start = Start
gesture-animation-stop = Stop
gesture-wait-key-release = until key is released
gesture-wait-animations = until animations are done
gesture-wait-time = time in seconds:
gesture-help = All steps happen simultaneously, unless you add wait steps.
gesture-active = Active
gesture-preview = Preview
gesture-stop = Stop
gesture-save = Save
gesture-step-start-animation = Start Animation: { $detail }
gesture-step-stop-animation = Stop Animation: { $detail }
gesture-step-sound = Sound: { $detail }
gesture-step-chat = Chat: { $detail }
gesture-step-wait = Wait: { $detail }
gesture-step-none = -- None --
gesture-step-wait-seconds = { $seconds } seconds
gesture-hello-avatar = Hello, avatar!
gesture-status-loading = Loading…
gesture-status-unreadable = This gesture could not be read.
gesture-status-empty = {""}
gesture-status-saving = Saving…
gesture-status-saved = Saved.
gesture-status-save-failed = The gesture could not be saved.
gesture-anim-afraid = Afraid
gesture-anim-angry = Angry
gesture-anim-away = Away
gesture-anim-backflip = Backflip
gesture-anim-belly-laugh = Belly Laugh
gesture-anim-big-smile = Big Smile
gesture-anim-blow-kiss = Blow Kiss
gesture-anim-bored = Bored
gesture-anim-bow = Bow
gesture-anim-clap = Clap
gesture-anim-court-bow = Court Bow
gesture-anim-cry = Cry
gesture-anim-dance1 = Dance 1
gesture-anim-dance2 = Dance 2
gesture-anim-dance3 = Dance 3
gesture-anim-dance4 = Dance 4
gesture-anim-dance5 = Dance 5
gesture-anim-dance6 = Dance 6
gesture-anim-dance7 = Dance 7
gesture-anim-dance8 = Dance 8
gesture-anim-disdain = Disdain
gesture-anim-drink = Drink
gesture-anim-embarrassed = Embarrassed
gesture-anim-finger-wag = Finger Wag
gesture-anim-fist-pump = Fist Pump
gesture-anim-floating-yoga = Floating Yoga
gesture-anim-frown = Frown
gesture-anim-impatient = Impatient
gesture-anim-jump-for-joy = Jump For Joy
gesture-anim-kiss-my-butt = Kiss My Butt
gesture-anim-kiss = Kiss
gesture-anim-laugh = Laugh
gesture-anim-muscle-beach = Muscle Beach
gesture-anim-no-unhappy = No (Unhappy)
gesture-anim-no = No
gesture-anim-nyah-nyah = Nya-nya-nya
gesture-anim-one-two-punch = One-Two Punch
gesture-anim-open-mouth = Open Mouth
gesture-anim-peace = Peace
gesture-anim-point-you = Point at Other
gesture-anim-point-me = Point at Self
gesture-anim-punch-left = Punch Left
gesture-anim-punch-right = Punch Right
gesture-anim-rps-countdown = RPS count
gesture-anim-rps-paper = RPS paper
gesture-anim-rps-rock = RPS rock
gesture-anim-rps-scissors = RPS scissors
gesture-anim-repulsed = Repulsed
gesture-anim-roundhouse-kick = Roundhouse Kick
gesture-anim-sad = Sad
gesture-anim-salute = Salute
gesture-anim-shout = Shout
gesture-anim-shrug = Shrug
gesture-anim-smile = Smile
gesture-anim-smoke-idle = Smoke Idle
gesture-anim-smoke-inhale = Smoke Inhale
gesture-anim-smoke-throw-down = Smoke Throw Down
gesture-anim-surprise = Surprise
gesture-anim-sword-strike = Sword Strike
gesture-anim-tantrum = Tantrum
gesture-anim-tongue-out = Tongue Out
gesture-anim-wave = Wave
gesture-anim-whisper = Whisper
gesture-anim-whistle = Whistle
gesture-anim-wink = Wink
gesture-anim-wink-hollywood = Wink (Hollywood)
gesture-anim-worry = Worry
gesture-anim-yes-happy = Yes (Happy)
gesture-anim-yes = Yes
build-selection-none = Nothing selected
build-selection-count = { $count ->
    [one] { $count } object selected
   *[other] { $count } objects selected
}
build-selection-prims = { $count ->
    [one] { $count } prim
   *[other] { $count } prims
}
build-selection-link = link { $number }
build-selection-no-modify = no modify
build-link-part-label = Linked part

# Build tools parameter tabs (viewer-prim-parameter-editing).
build-info-creator = Creator
build-info-owner = Owner
build-info-land-impact = Land Impact
build-info-you-can = You can
build-group-label = Group
build-group-none = (none)
# The button beside the object's group name, which opens the group picker.
build-set-group = Set…
build-deed = Deed
build-share-group = Share with group
build-next-owner-label = Next owner can
build-anyone-label = Anyone
build-perm-modify = Modify
build-perm-copy = Copy
build-perm-transfer = Transfer
build-perm-move = Move
build-object-name-label = Name
build-object-desc-label = Description
build-flag-physical = Physical
build-flag-temporary = Temporary
build-flag-phantom = Phantom
# The Object tab's lock: the owner may not move or modify the object.
build-flag-locked = Locked
# The General tab's click action, sale and search controls
# (viewer-build-general-sale-clickaction).
build-click-action-label = Click to
build-click-touch = Touch (default)
build-click-sit = Sit on object
build-click-buy = Buy object
build-click-pay = Pay object
build-click-open = Open
build-click-zoom = Zoom
build-click-ignore = Ignore object
build-click-none = None
build-for-sale = For Sale
build-sale-copy = Copy
build-sale-contents = Contents
build-sale-original = Original
build-sale-price-label = Price
# Puts the ticked sale, its type and its price on the object.
build-sale-apply = Apply
build-include-in-search = Show in search
build-type-label = Type
build-type-box = Box
build-type-cylinder = Cylinder
build-type-prism = Prism
build-type-sphere = Sphere
build-type-torus = Torus
build-type-tube = Tube
build-type-ring = Ring
build-type-sculpt = Sculpted
build-type-mesh = Mesh
build-cut-label = Path Cut (B/E)
build-hollow-label = Hollow (%)
build-hole-default = Default
build-hole-circle = Circle
build-hole-square = Square
build-hole-triangle = Triangle
build-twist-label = Twist (B/E)
build-taper-label = Taper
build-hole-size-label = Hole Size
build-shear-label = Top Shear
build-adv-profile-cut-label = Profile Cut (B/E)
build-adv-dimple-label = Dimple (B/E)
build-adv-slice-label = Slice (B/E)
build-taper2-label = Taper Profile
build-radius-offset-label = Radius
build-revolutions-label = Revolutions
build-skew-label = Skew
build-material-label = Material
build-material-stone = Stone
build-material-metal = Metal
build-material-glass = Glass
build-material-wood = Wood
build-material-flesh = Flesh
build-material-plastic = Plastic
build-material-rubber = Rubber
build-material-light = Light (legacy)
build-feature-flexi = Flexible Path
build-flex-softness-label = Softness
build-flex-gravity-label = Gravity
build-flex-friction-label = Drag
build-flex-wind-label = Wind
build-flex-tension-label = Tension
build-flex-force-label = Force (X/Y/Z)
build-feature-light = Light
build-light-color-label = Color (sRGB)
build-light-intensity-label = Intensity
build-light-radius-label = Radius (m)
build-light-falloff-label = Falloff
build-spot-label = Spot (FOV/Focus/Amb)
build-feature-animesh = Animated Mesh
build-feature-probe = Reflection Probe
build-probe-volume-label = Volume
build-probe-volume-sphere = Sphere
build-probe-volume-box = Box
build-probe-dynamic = Dynamic
build-probe-update-label = Probe Update
build-probe-update-static = Static
build-probe-update-dynamic = Dynamic
build-probe-update-mirror = Mirror (Environment)
build-probe-update-dynamic-mirror = Mirror (Everything)
build-probe-ambiance-label = Ambiance
build-probe-near-clip-label = Near Clip
build-physics-shape-label = Physics Shape Type
build-physics-shape-none = None
build-physics-shape-prim = Prim
build-physics-shape-convex = Convex Hull
build-physics-gravity-label = Gravity
build-physics-friction-label = Friction
build-physics-density-label = Density (kg/m³)
build-physics-restitution-label = Bounciness
build-tool-select-face = Select Face
build-tool-select-land = Land
build-land-select = Select Land
build-land-flatten = Flatten
build-land-raise = Raise
build-land-lower = Lower
build-land-smooth = Smooth
build-land-roughen = Roughen
build-land-revert = Revert
build-land-size-label = Size
build-land-strength-label = Strength
build-land-apply = Apply to selection
build-land-about = About Land
build-land-subdivide = Subdivide
build-land-join = Join
build-land-show-owners = Show owners
build-land-selection-none = No land selected
build-land-selection-area = Area: { $area } m²
build-tool-create = Create
build-create-box = Box
build-create-cylinder = Cylinder
build-create-prism = Prism
build-create-sphere = Sphere
build-create-torus = Torus
build-create-tube = Tube
build-create-ring = Ring
build-create-tree = Tree
build-create-grass = Grass
build-create-tree-species-label = Tree species
build-create-grass-species-label = Grass species
build-create-hint = Click a surface to create. Hold Shift to keep creating.
build-tex-selection-none = Select a face to edit its texture
build-tex-faces-all = All faces
build-tex-faces-count = { $count ->
    [one] { $count } face
   *[other] { $count } faces
}
build-tex-matmedia-label = Material type
build-tex-matmedia-material = Materials (Blinn-Phong)
build-tex-matmedia-pbr = PBR Metallic Roughness
build-tex-matmedia-media = Media
build-tex-mattype-label = Map
build-tex-mattype-diffuse = Texture
build-tex-mattype-normal = Bumpiness
build-tex-mattype-specular = Shininess
build-tex-pbrtype-label = Channel
build-tex-pbrtype-material = Material
build-tex-pbrtype-base = Base
build-tex-pbrtype-metallic = Metallic
build-tex-pbrtype-emissive = Emissive
build-tex-pbrtype-normal = Normal
build-tex-texture-id-label = Texture
build-tex-color-label = Color (R/G/B)
build-tex-transparency-label = Transparency (%)
build-tex-glow-label = Glow
build-tex-fullbright = Full Bright
build-tex-bump-label = Bumpiness
build-tex-shiny-label = Shininess
build-tex-mapping-label = Mapping
build-tex-repeats-label = Repeats (U/V)
build-tex-offset-label = Offset (U/V)
build-tex-rotation-label = Rotation (°)
build-tex-align = Align planar faces
build-tex-media-label = Media
build-tex-media-choose = Choose…
build-tex-media-remove = Remove
build-tex-media-align = Align
build-tex-normal-label = Normal map
build-tex-specular-label = Specular map
build-tex-glossiness-label = Glossiness
build-tex-environment-label = Environment
build-tex-shiny-color-label = Shiny color (R/G/B)
build-tex-alpha-mode-label = Alpha mode
build-tex-alpha-none = None
build-tex-alpha-blend = Alpha blending
build-tex-alpha-mask = Alpha masking
build-tex-alpha-emissive = Emissive mask
build-tex-mask-cutoff-label = Mask cutoff
build-tex-pbr-material-label = Material
build-pbr-new = New
build-pbr-save = Save
build-pbr-alpha-opaque = None
build-pbr-alpha-mask = Alpha masking
build-pbr-alpha-blend = Alpha blending
build-pbr-double-sided = Double-sided
build-pbr-base-texture-label = Base color
build-pbr-base-tint-label = Base tint (R/G/B)
build-pbr-metallic-texture-label = Metallic-roughness
build-pbr-metallic-factor-label = Metallic
build-pbr-roughness-factor-label = Roughness
build-pbr-emissive-texture-label = Emissive
build-pbr-emissive-tint-label = Emissive tint (R/G/B)
build-pbr-normal-texture-label = Normal map
build-bump-none = None
build-bump-bright = Brightness
build-bump-dark = Darkness
build-bump-woodgrain = Woodgrain
build-bump-bark = Bark
build-bump-bricks = Bricks
build-bump-checker = Checker
build-bump-concrete = Concrete
build-bump-crustytile = Crusty
build-bump-cutstone = Cutstone
build-bump-discs = Discs
build-bump-gravel = Gravel
build-bump-petridish = Petridish
build-bump-siding = Siding
build-bump-stonetile = Stonetile
build-bump-stucco = Stucco
build-bump-suction = Suction
build-bump-weave = Weave
build-shiny-none = None
build-shiny-low = Low
build-shiny-medium = Medium
build-shiny-high = High
build-texgen-default = Default
build-texgen-planar = Planar
color-picker-title = Color Picker
color-picker-preview = Preview
color-picker-original = Original
color-picker-ok = OK
color-picker-cancel = Cancel
# The eyedropper: arms a one-click sample of whatever is under the pointer,
# anywhere on screen.
color-picker-pipette = Pick
# Dragging the current-colour swatch onto a palette cell below saves it there.
color-picker-drag-hint = (Drag below to save.)
# One saved colour of the palette, for a screen reader — the cell shows only
# its colour.
color-picker-palette-cell = Saved color
# Hand the colour to whatever is being tinted while it is still being chosen,
# rather than only when OK is pressed.
color-picker-apply-now = Apply now
# The virtual trackball's compass ring: the four cardinal points, drawn round
# the disc a sun or moon is aimed on. Single letters in English; a translation
# uses whatever its own compass does (German O for east, not E).
trackball-north = N
trackball-east = E
trackball-south = S
trackball-west = W
# What each trackball is called, for a screen reader and a test locator — the
# control itself shows only the compass letters.
trackball-sun = Sun direction
trackball-moon = Moon direction
# A slider's value as a percentage, in its readout and at the ends of its
# track. $percent is the number already written for the locale; the sign's
# side and spacing are the translation's.
slider-percent = { $percent }%
# The tooltip over a slider's track: how far one notch (an arrow key) moves
# it. $step is the number already written as the slider writes its value.
slider-step = Step: { $step }
texture-picker-title = Pick: Texture
texture-picker-title-material = Pick: Material
texture-picker-search = Search
texture-picker-none = None
texture-picker-blank = Blank
texture-picker-default = Default
texture-picker-ok = OK
texture-picker-cancel = Cancel
# The picker tree's count read-out when it holds more rows than it draws.
texture-picker-count-capped = { $shown } / { $total } — refine search

# The material editor (viewer-key-material-editor): one window per material.
material-editor-title = Edit: { $name }
material-editor-loading = Loading material…
material-editor-save = Save
material-editor-revert = Revert
material-editor-notecard-note = In a notecard: copy it to your inventory to save changes.
material-editor-base-color = Base Color
material-editor-metallic = Metallic
material-editor-roughness = Roughness
material-editor-metal-rough-map = Metal/Rough Map
material-editor-normal-map = Normal Map
material-editor-emissive = Emissive
material-editor-alpha-mode = Alpha Mode
material-editor-alpha-cutoff = Alpha Cutoff
material-editor-double-sided = Double Sided
material-editor-alpha-opaque = Opaque
material-editor-alpha-mask = Mask
material-editor-alpha-blend = Blend
material-editor-status-saving = Saving…
material-editor-status-reverted = Reverted.
material-editor-status-saved = Saved.
material-editor-status-failed = Save failed.

# The appearance (wearable) editor (viewer-key-wearable-editor): one window
# per wearable.
wearable-editor-title = Edit: { $name }
wearable-editor-save = Save
wearable-editor-save-as = Save As
wearable-editor-revert = Revert
wearable-editor-height = Height
wearable-editor-gender = Gender
wearable-editor-female = Female
wearable-editor-male = Male
wearable-editor-tint = Color/Tint
wearable-editor-status-saving = Saving…
wearable-editor-status-saving-copy = Saving a copy…
wearable-editor-status-reverted = Reverted.
wearable-editor-status-saved = Saved.
wearable-editor-status-failed = Save failed.
wearable-editor-status-copy-saved = Saved a copy to inventory.
wearable-editor-status-copy-failed = Saving a copy failed.
# A layer texture slot of a wearable, by its avatar_lad layer name; the words
# are the reference's panel_edit_*.xml texture-picker labels.
wearable-texture-head-bodypaint = Head
wearable-texture-upper-bodypaint = Upper body
wearable-texture-lower-bodypaint = Lower body
wearable-texture-eyes-iris = Iris
wearable-texture-hair-grain = Texture
wearable-texture-upper-shirt = Fabric
wearable-texture-lower-pants = Fabric
wearable-texture-lower-shoes = Fabric
wearable-texture-lower-socks = Fabric
wearable-texture-upper-jacket = Upper Fabric
wearable-texture-lower-jacket = Lower Fabric
wearable-texture-upper-gloves = Fabric
wearable-texture-upper-undershirt = Fabric
wearable-texture-lower-underpants = Fabric
wearable-texture-skirt = Fabric
wearable-texture-head-alpha = Head Alpha
wearable-texture-upper-alpha = Upper Alpha
wearable-texture-lower-alpha = Lower Alpha
wearable-texture-eyes-alpha = Eye Alpha
wearable-texture-hair-alpha = Hair Alpha
wearable-texture-head-tattoo = Head Tattoo
wearable-texture-upper-tattoo = Upper Tattoo
wearable-texture-lower-tattoo = Lower Tattoo
wearable-texture-head-universal-tattoo = Head Tattoo
wearable-texture-upper-universal-tattoo = Upper Tattoo
wearable-texture-lower-universal-tattoo = Lower Tattoo
wearable-texture-skirt-tattoo = Skirt Tattoo
wearable-texture-hair-tattoo = Hair Tattoo
wearable-texture-eyes-tattoo = Eyes Tattoo
wearable-texture-leftarm-tattoo = Left Arm Tattoo
wearable-texture-leftleg-tattoo = Left Leg Tattoo
wearable-texture-aux1-tattoo = Aux1 Tattoo
wearable-texture-aux2-tattoo = Aux2 Tattoo
wearable-texture-aux3-tattoo = Aux3 Tattoo
# An avatar parameter slider, by its avatar_lad label (or its name where it
# has none) — the strings the reference looks up with LLTrans::getString.
avatar-param-arm-length = Arm Length
avatar-param-attached-earlobes = Attached Earlobes
avatar-param-back-fringe = Back Fringe
avatar-param-belly-physics-drag = Belly Physics Drag
avatar-param-belly-physics-gravity = Belly Physics Gravity
avatar-param-belly-physics-mass = Belly Physics Mass
avatar-param-belly-physics-updown-damping = Belly Physics UpDown Damping
avatar-param-belly-physics-updown-gain = Belly Physics UpDown Gain
avatar-param-belly-physics-updown-max-effect = Belly Physics UpDown Max Effect
avatar-param-belly-physics-updown-spring = Belly Physics UpDown Spring
avatar-param-belly-size = Belly Size
avatar-param-big-hair-back = Big Hair Back
avatar-param-big-hair-front = Big Hair Front
avatar-param-big-hair-top = Big Hair Top
avatar-param-blonde-hair = Blonde Hair
avatar-param-blush = Blush
avatar-param-blush-color = Blush Color
avatar-param-blush-opacity = Blush Opacity
avatar-param-body-definition = Body Definition
avatar-param-body-fat = Body Fat
avatar-param-body-freckles = Body Freckles
avatar-param-body-thickness = Body Thickness
avatar-param-bottom = Bottom
avatar-param-breast-buoyancy = Breast Buoyancy
avatar-param-breast-cleavage = Breast Cleavage
avatar-param-breast-physics-drag = Breast Physics Drag
avatar-param-breast-physics-gravity = Breast Physics Gravity
avatar-param-breast-physics-inout-damping = Breast Physics InOut Damping
avatar-param-breast-physics-inout-gain = Breast Physics InOut Gain
avatar-param-breast-physics-inout-max-effect = Breast Physics InOut Max Effect
avatar-param-breast-physics-inout-spring = Breast Physics InOut Spring
avatar-param-breast-physics-leftright-damping = Breast Physics LeftRight Damping
avatar-param-breast-physics-leftright-gain = Breast Physics LeftRight Gain
avatar-param-breast-physics-leftright-max-effect = Breast Physics LeftRight Max Effect
avatar-param-breast-physics-leftright-spring = Breast Physics LeftRight Spring
avatar-param-breast-physics-mass = Breast Physics Mass
avatar-param-breast-physics-updown-damping = Breast Physics UpDown Damping
avatar-param-breast-physics-updown-gain = Breast Physics UpDown Gain
avatar-param-breast-physics-updown-max-effect = Breast Physics UpDown Max Effect
avatar-param-breast-physics-updown-spring = Breast Physics UpDown Spring
avatar-param-breast-size = Breast Size
avatar-param-bridge-width = Bridge Width
avatar-param-brow-size = Brow Size
avatar-param-bustle-skirt = bustle skirt
avatar-param-butt-physics-drag = Butt Physics Drag
avatar-param-butt-physics-gravity = Butt Physics Gravity
avatar-param-butt-physics-leftright-damping = Butt Physics LeftRight Damping
avatar-param-butt-physics-leftright-gain = Butt Physics LeftRight Gain
avatar-param-butt-physics-leftright-max-effect = Butt Physics LeftRight Max Effect
avatar-param-butt-physics-leftright-spring = Butt Physics LeftRight Spring
avatar-param-butt-physics-mass = Butt Physics Mass
avatar-param-butt-physics-updown-damping = Butt Physics UpDown Damping
avatar-param-butt-physics-updown-gain = Butt Physics UpDown Gain
avatar-param-butt-physics-updown-max-effect = Butt Physics UpDown Max Effect
avatar-param-butt-physics-updown-spring = Butt Physics UpDown Spring
avatar-param-butt-size = Butt Size
avatar-param-cheek-bones = Cheek Bones
avatar-param-chin-angle = Chin Angle
avatar-param-chin-cleft = Chin Cleft
avatar-param-chin-curtains = Chin Curtains
avatar-param-chin-depth = Chin Depth
avatar-param-chin-neck = Chin-Neck
avatar-param-collar-back = Collar Back
avatar-param-collar-front = Collar Front
avatar-param-crooked-nose = Crooked Nose
avatar-param-cuff-flare = Cuff Flare
avatar-param-ear-angle = Ear Angle
avatar-param-ear-size = Ear Size
avatar-param-ear-tips = Ear Tips
avatar-param-egg-head = Egg Head
avatar-param-eye-bags = Eye Bags
avatar-param-eye-color = Eye Color
avatar-param-eye-depth = Eye Depth
avatar-param-eye-lightness = Eye Lightness
avatar-param-eye-opening = Eye Opening
avatar-param-eye-pop = Eye Pop
avatar-param-eye-size = Eye Size
avatar-param-eye-spacing = Eye Spacing
avatar-param-eyebrow-arc = Eyebrow Arc
avatar-param-eyebrow-density = Eyebrow Density
avatar-param-eyebrow-height = Eyebrow Height
avatar-param-eyebrow-points = Eyebrow Points
avatar-param-eyebrow-size = Eyebrow Size
avatar-param-eyelash-length = Eyelash Length
avatar-param-eyeliner = Eyeliner
avatar-param-eyeliner-color = Eyeliner Color
avatar-param-face-shear = Face Shear
avatar-param-facial-definition = Facial Definition
avatar-param-foot-size = Foot Size
avatar-param-forehead-angle = Forehead Angle
avatar-param-freckles = Freckles
avatar-param-front-fringe = Front Fringe
avatar-param-full-hair-sides = Full Hair Sides
avatar-param-glove-fingers = Glove Fingers
avatar-param-glove-length = Glove Length
avatar-param-hair-back = Hair Back
avatar-param-hair-front = Hair Front
avatar-param-hair-sides = Hair Sides
avatar-param-hair-sweep = Hair Sweep
avatar-param-hair-thickness = Hair Thickness
avatar-param-hair-tilt = Hair Tilt
avatar-param-hair-volume = Hair Volume
avatar-param-hand-size = Hand Size
avatar-param-head-length = Head Length
avatar-param-head-shape = Head Shape
avatar-param-head-size = Head Size
avatar-param-head-stretch = Head Stretch
avatar-param-heel-height = Heel Height
avatar-param-heel-shape = Heel Shape
avatar-param-height = Height
avatar-param-hip-length = Hip Length
avatar-param-hip-width = Hip Width
avatar-param-hover = Hover
avatar-param-in-shdw-color = In Shdw Color
avatar-param-in-shdw-opacity = In Shdw Opacity
avatar-param-inner-eye-corner = Inner Eye Corner
avatar-param-inner-shadow = Inner Shadow
avatar-param-jacket-blue = Jacket Blue
avatar-param-jacket-green = Jacket Green
avatar-param-jacket-length = Jacket Length
avatar-param-jacket-red = Jacket Red
avatar-param-jaw-angle = Jaw Angle
avatar-param-jaw-jut = Jaw Jut
avatar-param-jaw-shape = Jaw Shape
avatar-param-jowls = Jowls
avatar-param-knee-angle = Knee Angle
avatar-param-left-part = Left Part
avatar-param-leg-length = Leg Length
avatar-param-leg-muscles = Leg Muscles
avatar-param-lip-cleft = Lip Cleft
avatar-param-lip-cleft-depth = Lip Cleft Depth
avatar-param-lip-fullness = Lip Fullness
avatar-param-lip-pinkness = Lip Pinkness
avatar-param-lip-ratio = Lip Ratio
avatar-param-lip-thickness = Lip Thickness
avatar-param-lip-width = Lip Width
avatar-param-lipgloss = Lipgloss
avatar-param-lipstick = Lipstick
avatar-param-lipstick-color = Lipstick Color
avatar-param-love-handles = Love Handles
avatar-param-lower-bridge = Lower Bridge
avatar-param-lower-cheeks = Lower Cheeks
avatar-param-middle-part = Middle Part
avatar-param-moustache = Moustache
avatar-param-mouth-corner = Mouth Corner
avatar-param-mouth-position = Mouth Position
avatar-param-nail-polish = Nail Polish
avatar-param-nail-polish-color = Nail Polish Color
avatar-param-neck-length = Neck Length
avatar-param-neck-thickness = Neck Thickness
avatar-param-nose-size = Nose Size
avatar-param-nose-thickness = Nose Thickness
avatar-param-nose-tip-angle = Nose Tip Angle
avatar-param-nose-tip-shape = Nose Tip Shape
avatar-param-nose-width = Nose Width
avatar-param-nostril-division = Nostril Division
avatar-param-nostril-width = Nostril Width
avatar-param-open-front = Open Front
avatar-param-out-shdw-color = Out Shdw Color
avatar-param-out-shdw-opacity = Out Shdw Opacity
avatar-param-outer-eye-corner = Outer Eye Corner
avatar-param-outer-shadow = Outer Shadow
avatar-param-package = Package
avatar-param-pants-crotch = Pants Crotch
avatar-param-pants-fit = Pants Fit
avatar-param-pants-length = Pants Length
avatar-param-pants-waist = Pants Waist
avatar-param-part-bangs = Part Bangs
avatar-param-pectorals = Pectorals
avatar-param-pigment = Pigment
avatar-param-pigtails = Pigtails
avatar-param-platform-height = Platform Height
avatar-param-platform-width = Platform Width
avatar-param-ponytail = Ponytail
avatar-param-puffy-eyelids = Puffy Eyelids
avatar-param-rainbow-color = Rainbow Color
avatar-param-red-hair = Red Hair
avatar-param-right-part = Right Part
avatar-param-rosy-complexion = Rosy Complexion
avatar-param-ruddiness = Ruddiness
avatar-param-rumpled-hair = Rumpled Hair
avatar-param-saddle-bags = Saddle Bags
avatar-param-shear-back = Shear Back
avatar-param-shear-front = Shear Front
avatar-param-shift-mouth = Shift Mouth
avatar-param-shirt-bottom = Shirt Bottom
avatar-param-shirt-fit = Shirt Fit
avatar-param-shoe-height = Shoe Height
avatar-param-shoulders = Shoulders
avatar-param-side-fringe = Side Fringe
avatar-param-sideburns = Sideburns
avatar-param-skirt-fit = Skirt Fit
avatar-param-skirt-length = Skirt Length
avatar-param-sleeve-length = Sleeve Length
avatar-param-sleeve-looseness = Sleeve Looseness
avatar-param-slit-back = Slit Back
avatar-param-slit-front = Slit Front
avatar-param-slit-left = Slit Left
avatar-param-slit-right = Slit Right
avatar-param-socks-length = Socks Length
avatar-param-soulpatch = Soulpatch
avatar-param-spiked-hair = Spiked Hair
avatar-param-taper-back = Taper Back
avatar-param-taper-front = Taper Front
avatar-param-tattoo-blue = Tattoo Blue
avatar-param-tattoo-green = Tattoo Green
avatar-param-tattoo-red = Tattoo Red
avatar-param-tattoo-universal-blue = Tattoo Universal Blue
avatar-param-tattoo-universal-green = Tattoo Universal Green
avatar-param-tattoo-universal-red = Tattoo Universal Red
avatar-param-toe-shape = Toe Shape
avatar-param-toe-thickness = Toe Thickness
avatar-param-torso-length = Torso Length
avatar-param-torso-muscles = Torso Muscles
avatar-param-upper-bridge = Upper Bridge
avatar-param-upper-cheeks = Upper Cheeks
avatar-param-upper-chin-cleft = Upper Chin Cleft
avatar-param-upper-eyelid-fold = Upper Eyelid Fold
avatar-param-waist-height = Waist Height
avatar-param-white-hair = White Hair
bottom-toolbar-build = Build
bottom-toolbar-search = Search

## The notification / toast host (viewer-ui-notification-host). Each message
## template's body may carry [KEY] substitution tokens the host fills from the
## raised notification's arguments (the reference [NAME] substitutions).

notification-button-ok = OK
notification-button-cancel = Cancel
notification-button-leave = Leave
notification-button-quit = Quit
notification-button-view-im-chat = View IM & Chat
notification-button-log-in-again = Log In Again
notification-ignore-checkbox = Don't show me this again
# The session-only ignore variant (no current template uses it; kept for the
# reference IGNORE_WITH_DEFAULT_RESPONSE_SESSION_ONLY kind).
notification-ignore-checkbox-session = Don't show me this again (this session)
# The IGNORE_WITH_LAST_RESPONSE checkbox: replay the chosen button next time.
notification-ignore-choice = Always choose this option
# The [STATUS] values of notification-friend-online-offline.
notification-friend-status-online = online
notification-friend-status-offline = offline

## Dialog titles (the reference `label`): a header line on an alert / modal
## card. Shared across the entries that share a reference label.

notification-title-save-wearable = Save Wearable
notification-title-save-outfit = Save Outfit
notification-title-rename-outfit = Rename Outfit
notification-title-replace-existing-attachment = Replace Existing Attachment
notification-title-confirm-pose-overwrite = Confirm Pose Overwrite
notification-title-unknown-notification-message = Unknown Notification Message
notification-title-changed-region-maturity = Changed Region Maturity
notification-title-confirm-restart = Confirm restart
notification-title-message-everyone-in-this-region = Message everyone in this region
notification-title-message-everyone-in-your-estate = Message everyone in your Estate
notification-title-change-linden-estate = Change Linden Estate
notification-title-change-linden-estate-access = Change Linden Estate Access
notification-title-select-estate = Select estate
notification-title-confirm-ban = Confirm Ban
notification-title-confirm-kick = Confirm Kick
notification-title-confirm-teleport-home = Confirm Teleport Home
notification-system-tip = [MESSAGE]
notification-system-message = [MESSAGE]
notification-generic-alert = [MESSAGE]
notification-region-restart-minutes = The region you are in now will restart in [MINUTES] minutes. If you stay in this region you will be logged out.
notification-confirm-quit = Are you sure you want to quit?
# Viewer-original (no reference counterpart): a queued protocol command
# whose request never reached the simulator, so the action did nothing.
notification-viewer-command-send-failed = [COMMAND] could not be sent: [REASON]
# Viewer-original (no reference counterpart): a request the session made was
# never answered, so whatever it was for quietly did not happen.
notification-viewer-request-no-reply = The simulator never answered the [REQUEST] request; it did not take effect.

## Keyed server alerts (viewer-notification-catalogue): the AlertInfo-keyed
## messages the simulator sends. Ported from the reference notifications.xml,
## trimmed of its bracketed knowledge-base URLs (the [KEY] engine would read a
## bracketed URL as a substitution token) pending the linkification layer.

notification-region-entry-access-blocked = The region you're trying to visit has a maturity rating exceeding your maximum maturity preference. Change this preference in your maturity preferences.
notification-teleport-entry-access-blocked = The region you're trying to teleport to has a maturity rating exceeding your maximum maturity preference. Change this preference in your maturity preferences.
notification-land-claim-access-blocked = The land you're trying to claim has a maturity rating exceeding your current preferences. You can change your preferences in your maturity preferences.
notification-land-buy-access-blocked = The land you're trying to buy has a maturity rating exceeding your current preferences. You can change your preferences in your maturity preferences.
notification-region-entry-access-blocked-notify = The region you're trying to visit contains [REGIONMATURITY] content, but your current preferences are set to exclude [REGIONMATURITY] content.
notification-region-restart-seconds = The region "[NAME]" will restart in [SECONDS] seconds. If you stay in this region when it shuts down, you will be logged out.
notification-too-many-scripts = Too many scripts.
notification-failed-to-place-object = Failed to place object at specified location. Please try again.
notification-failed-to-find-wearable = Failed to find [TYPE] in the database.
notification-home-position-set = Home position set.

## Standard action-confirmation modals (viewer-notification-catalogue): shared
## confirms raised by their owning feature (inventory / people / groups / login).

notification-confirm-empty-trash = [COUNT] items and folders will be permanently deleted. Are you sure you want to permanently delete the contents of your Trash?
notification-remove-from-friends = Are you sure you want to remove [NAME] from your Friends List?
notification-group-leave-confirm-member = Leave the group '[GROUP]'? Currently, the fee to join this group again is L$[COST].
notification-you-have-been-logged-out = You have been logged out of [CURRENT_GRID]. [MESSAGE]
notification-must-agree-to-login = You must agree to the Terms and Conditions, Privacy Policy, and Terms of Service to continue logging into [CURRENT_GRID].

## Info tips / notifies not routed to nearby chat (viewer-notification-catalogue).

notification-landmark-created = You have added "[LANDMARK_NAME]" to your [FOLDER_NAME] folder.
notification-granted-modify-rights = [NAME] has given you permission to edit their objects.
notification-teleport-to-person = To open a private conversation with someone, right-click on their avatar and choose 'IM' from the menu.
## Appearance & wearables (viewer-notification-catalogue-appearance-wearables):
## outfit / wearable / attachment notifications. Bodies follow the reference
## notifications.xml; deviations are noted per entry.

notification-button-yes = Yes
notification-button-no = No
notification-button-save = Save
notification-button-save-all = Save All
notification-button-dont-save = Don't Save
notification-button-discard = Discard
notification-button-keep-editing = Keep Editing
notification-wearable-save = Save changes to current clothing/body part?
notification-save-clothing-body-changes = Save all changes to clothing/body parts?
notification-unsaved-wearable-changes = You have unsaved changes.
notification-auto-wear-new-clothing = Would you like to automatically wear the clothing you are about to create?
notification-save-wearable-as = Save item to my inventory as:
notification-save-wearable-as-default = [DESC] (new)
notification-save-outfit-as = Save what I'm wearing as a new Outfit:
notification-save-outfit-as-default = [DESC] (new)
notification-rename-outfit = New outfit name:
notification-rename-outfit-default = [NAME]
notification-confirm-overwrite-outfit = This will replace the items in the selected outfit with the items you are wearing now.
notification-delete-outfits = Delete the selected outfit?
notification-fs-wearable-favorites-new-folder = Enter a name for the new Favorite Wearables folder:
notification-fs-wearable-favorites-new-folder-default = New Folder
notification-fs-wearable-favorites-rename-folder = Enter a new name for Favorite Wearables folder [FOLDER_NAME]:
notification-fs-wearable-favorites-rename-folder-default = [FOLDER_NAME]
notification-fs-wearable-favorites-delete-folder = Delete Favorite Wearables folder "[FOLDER_NAME]"? This removes the folder and its favorite links only. Original inventory items are not deleted.
notification-fs-wearable-favorites-folder-invalid-name = Could not create Favorite Wearables folder "[FOLDER_NAME]". Folder names cannot contain / or \.
notification-delete-outfits-with-name = Delete outfit "[NAME]"?
notification-cant-delete-required-clothing = Some item(s) you wish to delete are required clothing layers (skin, shape, hair, eyes). You must replace those layers before deleting them.
notification-my-outfits-paste-failed = One or more items can't be used inside "Outfits"
notification-could-not-put-on-outfit = Could not put on outfit. The outfit folder contains no clothing, body parts, or attachments.
notification-cannot-wear-trash = You cannot wear clothes or body parts that are in the trash.
notification-cannot-wear-info-not-complete = You cannot wear this item because it has not yet loaded. Please try again in a minute.
notification-cannot-change-appearance-until-loaded = Cannot change appearance until clothing and shape are loaded.
# The reference body names the viewer via [APP_NAME]; nothing binds that token
# here, so the body says "the viewer" instead.
notification-clothing-loading = Your clothing is still downloading. You can use the viewer normally and other people will see you correctly.
# The reference's second sentence points at Firestorm's debug-settings menu
# (WearFolderLimit), which this viewer does not have; it is trimmed.
notification-too-many-wearables = You can't wear a folder containing more than [AMOUNT] items.
notification-max-attachments-on-outfit = Could not attach object. Exceeds the attachments limit of [MAX_ATTACHMENTS] objects. Please detach another object first.
notification-cannot-save-wearable-out-of-space = Unable to save '[NAME]' to wearable file. You will need to free up some space on your computer and save the wearable again.
notification-cannot-save-to-asset-store = Unable to save [NAME] to central asset store. This is usually a temporary failure. Please customize and save the wearable again in a few minutes.
notification-thumbnail-outfit-photo = To add an image to an outfit, use the Outfit Gallery window, or right-click on the outfit folder and select "Image..."
notification-outfit-photo-load-error = [REASON]
notification-large-outfits-warning = A large number of outfits were detected: [AMOUNT]. This may cause viewer hangs or disconnects. Consider reducing the number of outfits for better performance (below [MAX]). THIS IS ONLY A SUGGESTION - if your computer is functioning normally, you can safely ignore it.
notification-attachment-drop = You are about to drop your attachment. Are you sure you want to continue?
notification-replace-attachment = There is already an object attached to this point on your body. Do you want to replace it with the selected object?
notification-rigged-mesh-attached-to-hud = An object "[NAME]" attached to HUD point "[POINT]" contains rigged mesh. Rigged mesh objects are designed for attachment to the avatar. Neither you nor anyone else will see this object. If you want to see this object, remove it and re-attach it to an avatar attachment point.
notification-cancelled-attach = Cancelled Attach.
notification-replaced-missing-wearable = Replaced missing clothing/body part with default.
notification-attachment-saved = Attachment has been saved.
notification-failed-to-find-wearable-named = Failed to find [TYPE] named [DESC] in the database.
# The reference body names the viewer via [APP_NAME]; nothing binds that token
# here, so the body says "your viewer" instead.
notification-invalid-wearable = The item you are trying to wear uses a feature that your viewer cannot read. Please upgrade your viewer to wear this item.
notification-appearance-to-xml-saved = Appearance has been saved to XML to [PATH]
notification-appearance-to-xml-failed = Failed to save appearance to XML.
notification-shape-import-generic-fail = There was a problem importing [FILENAME]. Please see the log for more details.
notification-shape-import-version-fail = Shape import failed. Are you sure [FILENAME] is an avatar file?
notification-avatar-rez = ( [EXISTENCE] seconds alive ) Avatar '[NAME]' declouded after [TIME] seconds.
notification-avatar-rez-self-baked-done = ( [EXISTENCE] seconds alive ) You finished baking your outfit after [TIME] seconds.
notification-avatar-rez-self-baked-update = ( [EXISTENCE] seconds alive ) You sent out an update of your appearance after [TIME] seconds. [STATUS]
notification-avatar-rez-self-bake-force-update = The viewer has detected that you may appear as a cloud and is attempting to fix this automatically.
notification-avatar-rez-cloud = ( [EXISTENCE] seconds alive ) Avatar '[NAME]' became cloud.
notification-avatar-rez-arrived = ( [EXISTENCE] seconds alive ) Avatar '[NAME]' appeared.
notification-avatar-rez-left-cloud = ( [EXISTENCE] seconds alive ) Avatar '[NAME]' left after [TIME] seconds as cloud.
notification-avatar-rez-entered-appearance = ( [EXISTENCE] seconds alive ) Avatar '[NAME]' entered appearance mode.
notification-avatar-rez-left-appearance = ( [EXISTENCE] seconds alive ) Avatar '[NAME]' left appearance mode.
notification-avatar-rez-left = ( [EXISTENCE] seconds alive ) Avatar '[NAME]' left as fully loaded.
notification-avatar-rez-self-baked-texture-upload = ( [EXISTENCE] seconds alive ) You uploaded a [RESOLUTION] baked texture for '[BODYREGION]' after [TIME] seconds.
notification-avatar-rez-self-baked-texture-update = ( [EXISTENCE] seconds alive ) You locally updated a [RESOLUTION] baked texture for '[BODYREGION]' after [TIME] seconds.
notification-not-enough-resources-to-attach = Not enough script resources available to attach object!
notification-attachment-has-too-much-inventory = Your attachments contain too much inventory to add more.
notification-illegal-attachment = The attachment has requested a nonexistent point on the avatar. It has been attached to the chest instead.
notification-cant-attach-multiple-obj-one-spot = You can't attach multiple objects to one spot.
notification-no-perms-too-many-attached-animated-objects = Operation would cause the number of attached animated objects to exceed the limit.
notification-cant-attach-object-avatar-sitting-on-it = Cannot attach object because an avatar is sitting on it.
notification-why-are-you-trying-to-wear-shrubbery = Trees and grasses cannot be worn as attachments.
notification-cant-attach-group-owned-objs = Cannot attach group-owned objects.
notification-cant-attach-objects-not-owned = Cannot attach objects that you don't own.
notification-cant-attach-navmesh-objects = Cannot attach objects that contribute to navmesh.
notification-cant-attach-object-no-move-permissions = Cannot attach object because you do not have permission to move it.
notification-cant-attach-not-enough-script-resources = Not enough script resources available to attach object!
notification-cant-attach-object-being-removed = Cannot attach object because it is already being removed.
notification-cant-drop-item-trial-user = You can't drop objects here; try the Free Trial area.
notification-cant-drop-mesh-attachment = You can't drop mesh attachments. Detach to inventory and then rez in world.
notification-cant-drop-attachment-no-permission = Failed to drop attachment: you don't have permission to drop there.
notification-cant-drop-attachment-insufficient-land-resources = Failed to drop attachment: insufficient available land resource.
notification-cant-drop-attachment-insufficient-resources = Failed to drop attachments: insufficient available resources.
notification-cant-drop-object-full-parcel = Cannot drop object here. Parcel is full.
notification-cant-create-outfit = Cannot create outfit right now. Try again in a minute.
# Raised from the region's AvatarRenderInfo counts (protocol-avatar-render-info).
# Deviation: one line rather than two (a Fluent continuation line cannot start
# with `[`), and the knowledge-base link around "avatar complexity" is dropped.
notification-agent-complexity-with-visibility = Your avatar complexity is [AGENT_COMPLEXITY]. [OVERLIMIT_MSG]
# The sentence that ends it, by the share of the viewers reporting on us that
# render us as a jellydoll (the reference's av_render_* strings).
avatar-render-everyone-now = Everyone can see you now.
avatar-render-not-everyone = You may not be rendered by everyone around you.
avatar-render-over-half = You may not be rendered by over half of those around you.
avatar-render-most-of = You may not be rendered by most of those around you.
avatar-render-anyone = You may not be rendered by anyone around you.

## Avatar movement (viewer-notification-catalogue-avatar-movement): animation
## upload, the animation overrider (AO), movement-mode toggles and the sit /
## stand refusals. Bodies follow the reference notifications.xml; deviations
## are noted per entry.

notification-button-remove = Remove
notification-write-animation-fail = There was a problem writing animation data. Please try again later.
# The reference body names the viewer via [APP_NAME]; nothing binds that token
# here, so the body says "The viewer" instead.
notification-do-not-support-bulk-animation-upload = The viewer does not currently support bulk upload of BVH format animation files.
notification-new-ao-set = Specify a name for the new AO set: (The name may contain any ASCII character, except for ":" or "|")
notification-new-ao-set-default = New AO Set
notification-new-ao-cant-contain-non-ascii = Could not create new AO set "[AO_SET_NAME]". The name may only contain ASCII characters, excluding ":" and "|".
notification-rename-ao-must-be-ascii = Could not rename AO set "[AO_SET_NAME]". The name may only contain ASCII characters, excluding ":" and "|".
notification-rename-ao-group = Specify a new name for this animation group: (The name may contain any ASCII character, except for ":" or "|")
notification-rename-ao-group-default = [AO_GROUP_NAME]
notification-rename-ao-entry-must-be-ascii = Could not rename to "[AO_SET_NAME]". The name may only contain ASCII characters, excluding ":" and "|".
notification-ao-folder-drop-no-animations = The folder "[NAME]" does not contain any animations to add.
notification-new-ao-name-cant-exist = An animation set with this name already exists.
notification-remove-ao-set = Remove AO set "[AO_SET_NAME]" from the list?
notification-ao-foreign-items-found = The animation overrider found at least one item that did not belong in the configuration. Please check your "Lost and Found" folder for items that were moved out of the animation overrider configuration.
notification-confirm-poser-overwrite = Overwrite existing pose “[POSE_NAME]”?
notification-first-override-keys = Your movement keys are now being handled by an object. Try the arrow keys or AWSD to see what they do. Some objects (like guns) require you to go into mouselook to use them. Press 'M' to do this.
notification-sit-fail-cant-move = You cannot sit because you cannot move at this time.
notification-sit-fail-not-allowed-on-land = You cannot sit because you are not allowed on that land.
notification-sit-fail-not-same-region = Try moving closer. Can't sit on object because it is not in the same region as you.
notification-stand-denied-by-object = '[OBJECT_NAME]' will not allow you to stand at this time.
notification-resit-denied-by-object = '[OBJECT_NAME]' will not allow you to change your seat at this time.
notification-cant-sit-no-suitable-surface = There is no suitable surface to sit on, try another spot.
notification-cant-sit-no-room = No room to sit here, try another spot.
notification-ao-import-complete = Animation Overrider notecard import complete!
notification-ao-import-set-already-exists = An animation set with this name already exists.
notification-ao-import-permission-denied = Insufficient permissions to read notecard.
notification-ao-import-create-set-failed = Error while creating import set.
notification-ao-import-download-failed = Could not download notecard.
notification-ao-import-no-text = Notecard is empty or unreadable.
notification-ao-import-no-folder = Couldn't find folder to read the animations.
notification-ao-import-no-state-prefix = Notecard line [LINE] has no valid [ state prefix.
notification-ao-import-no-valid-delimiter = Notecard line [LINE] has no valid ] delimiter.
notification-ao-import-state-name-not-found = State name [NAME] not found.
notification-ao-import-animation-not-found = Couldn't find animation [NAME]. Please make sure it's present in the same folder as the import notecard.
notification-ao-import-invalid = Notecard didn't contain any usable data. Aborting import.
notification-ao-import-retry-create-set = Could not create import folder for animation set [NAME]. Retrying ...
notification-ao-import-abort-create-set = Could not create import folder for animation set [NAME]. Giving up.
notification-ao-import-link-failed = Creating animation link for animation "[NAME]" failed!
notification-phantom-on = Phantom mode on.
notification-phantom-off = Phantom mode off.
notification-movelock-enabled = Movelock enabled. Use Avatar > Movement > Movelock to disable.
notification-movelock-disabled = Movelock disabled.
notification-movelock-enabling = Enabling movelock...
notification-movelock-disabling = Disabling movelock...
notification-flight-assist-enabled = Flight Assist is enabled

## Diagnostics (viewer-notification-catalogue-diagnostics): installation /
## hardware warnings, file-handling failures and local-file watcher errors.
## Bodies follow the reference notifications.xml; [APP_NAME] / "SL" viewer
## self-references are reworded ("the viewer" / "your viewer") since nothing
## binds that token, and bracketed knowledge-base URLs are trimmed (the [KEY]
## engine reads [...] as a substitution token). Other deviations are noted per
## entry.

notification-button-send = Send
notification-missing-alert = Your viewer does not know how to display the notification it just received. Please verify that you have the latest version of the viewer installed. Error details: The notification called '[_NAME]' was not found in notifications.xml.
notification-floater-not-found = Floater error: Could not find the following controls: [CONTROLS]
notification-bad-installation = Installation of the viewer is defective. Please download a new copy of the viewer and reinstall.
notification-found-legacy-nsis-installation = The viewer found an installation of an older version [VERSION]. Please uninstall the older version.
notification-message-template-not-found = Message Template [PATH] not found.
notification-allow-multiple-viewers = Running multiple viewers is not supported. It can lead to texture cache collisions, corruption and degraded visuals and performance.
notification-unsupported-hardware = Just so you know, your computer may not meet the viewer's minimum system requirements. You may experience poor performance. Unfortunately, the [SUPPORT_SITE] can't provide technical support for unsupported system configurations. [MINSPECS] Visit [_URL] for more information?
notification-old-gpu-driver = There is likely a newer driver for your graphics chip. Updating graphics drivers can substantially improve performance. Visit [URL] to check for driver updates?
# The reference points at Firestorm's "Avatar > Preferences > Graphics" menu
# path; ours is Preferences > Graphics.
notification-unknown-gpu = Your system contains a graphics card that the viewer doesn't recognize. This is often the case with new hardware that has not been tested yet with the viewer. It will probably be ok, but you may need to adjust your graphics settings. (Preferences > Graphics)
notification-display-settings-no-shaders = The viewer crashed while initializing graphics drivers. Graphics Quality will be set to Low to avoid some common driver errors. This will disable some graphics features. We recommend updating your graphics card drivers. Graphics Quality can be raised in Preferences > Graphics.
notification-no-havok = Some functions like [FEATURE] are not included in this version of the viewer. If you would like to use [FEATURE], please download a viewer containing Havok support from [DOWNLOAD_URL]
notification-no-support-gltf-shader = GLTF scenes are not yet supported on your graphics hardware.
notification-low-memory = Your memory pool is low. Some functions of the viewer are disabled to avoid crash. Please close other applications. Restart the viewer if this persists.
notification-force-quit-due-to-low-memory = The viewer will quit in 30 seconds due to out of memory.
notification-out-of-disk-space = The system is out of disk space. You will need to free up some space on your computer or clear the cache.
notification-region-capability-request-error = Could not get region capability '[CAPABILITY]'.
notification-missing-string = The string [STRING_NAME] is missing from strings.xml.
notification-failed-requirements-check = The following required components are missing from [FLOATER]: [COMPONENTS]
notification-compression-test-results = Test result for gzip level 6 file compression with [FILE] of size [SIZE] KB: Packing: [PACK_TIME]s [PSIZE]KB Unpacking: [UNPACK_TIME]s [USIZE]KB
notification-send-sysinfo-to-im = This will send the following information to the current IM session: [SYSINFO]
notification-firestorm-req-info = [NAME] is requesting that you send them information about your viewer setup. (This is the same information that can be found by going to Help > About) [REASON] Would you like to send them this information?
# The reference wraps the token in literal brackets ([[FILE]]), which the
# [KEY] engine would misparse; the plain token is kept instead.
notification-cannot-write-file = Unable to write file [FILE]
notification-no-file-extension = No file extension for the file: '[FILE]' Please make sure the file has a correct file extension.
notification-invalid-file-extension = Invalid file extension [EXTENSION]. Expected [VALIDS].
notification-problem-with-file = Problem with file [FILE]: [REASON]
notification-cannot-encode-file = Unable to encode file: [FILE]
notification-corrupt-resource-file = Corrupt resource file: [FILE]
notification-unknown-resource-file-version = Unknown Linden resource file version in file: [FILE]
notification-unable-to-create-output-file = Unable to create output file: [FILE]
notification-cannot-upload-reason = Unable to upload [FILE] due to the following reason: [REASON] Please try again later.
notification-cannot-open-file-too-big = Unable to open file. Viewer ran out of memory while opening file. File might be too big.
notification-cannot-load = Unable to load [WHAT]. [REASON]
notification-not-regular-file-error = Expected to find a regular file at: [FILE_NAME]
notification-not-folder-error = Expected to find a regular folder at: [FILE_NAME]
notification-generic-file-empty-error = File exists but is empty: [FILE_NAME] Error message: [ERROR_MESSAGE] ([ERROR_CODE])
notification-generic-file-open-read-error = Could not open file for reading: [FILE_NAME] Error message: [ERROR_MESSAGE] ([ERROR_CODE])
notification-generic-file-open-write-error = Could not open file for writing: [FILE_NAME] Error message: [ERROR_MESSAGE] ([ERROR_CODE])
notification-generic-file-read-error = Could not read from file: [FILE_NAME] Error message: [ERROR_MESSAGE] ([ERROR_CODE])
notification-generic-file-write-error = Could not write to file: [FILE_NAME] Error message: [ERROR_MESSAGE] ([ERROR_CODE])
notification-local-bitmaps-update-file-not-found = [FNAME] could not be updated because the file could no longer be found. Disabling future updates for this file.
notification-local-bitmaps-update-failed-final = [FNAME] could not be opened or decoded for [NRETRIES] attempts, and is now considered broken. Disabling future updates for this file.
notification-local-bitmaps-verify-fail = Attempted to add an invalid or unreadable image file [FNAME] which could not be opened or decoded. Attempt canceled.
notification-local-gltf-verify-fail = Attempted to add an invalid or unreadable GLTF material [FNAME] which could not be opened or decoded. Attempt cancelled.

## Estate & region management (viewer-notification-catalogue-estate-region):
## region tools, terrain validation, estate access lists, admin / god tools,
## pathfinding and the server-keyed freeze / eject / entry refusals. Bodies
## follow the reference notifications.xml; deviations are noted per entry.

notification-button-this-estate = This Estate
notification-button-all-estates = All Estates
notification-button-kick-all-residents = Kick All Residents
notification-button-dont-ask = Don't ask
notification-button-bake = Bake
notification-button-rebake = Rebake
notification-button-close = Close
notification-button-rebake-region = Rebake region
notification-return-all-top-objects = Are you sure you want to return all listed objects back to their owner's inventory? This will return ALL scripted objects in the region!
notification-disable-all-top-objects = Are you sure you want to disable all objects in this region?
notification-unable-to-disable-outside-scripts = Cannot disable scripts. This entire region is damage enabled. Scripts must be allowed to run for weapons to work.
notification-region-no-terraforming = The region [REGION] does not allow terraforming.
notification-flush-map-visibility-caches = This will flush the map caches on this region. This is really only useful for debugging. (In production, wait 5 minutes, then everyone's map will update after they relog.)
notification-kick-users-from-region = Teleport all residents in this region home?
notification-change-object-bonus-factor = Lowering the object bonus after builds have been established in a region may cause objects to be returned or deleted. Are you sure you want to change object bonus?
notification-estate-object-return = Are you sure you want to return objects owned by [USER_NAME]?
notification-raw-upload-started = Upload started. It may take up to two minutes, depending on your connection speed.
notification-confirm-bake-terrain = Do you really want to bake the current terrain, make it the center for terrain raise/lower limits, and the default for the 'Revert' tool?
notification-confirm-texture-heights = You're about to use low values greater than high ones for Elevation Ranges. Proceed?
notification-finished-raw-download = Finished download of raw terrain file to: [DOWNLOAD_PATH].
notification-region-maturity-change = The maturity rating for this region has been changed. It may take some time for this change to be reflected on the map.
notification-confirm-restart = Do you really want to schedule this region to restart?
notification-message-region = Type a short announcement which will be sent to everyone in this region.
notification-invalid-terrain-bit-depth = Couldn't set region textures: Terrain texture [TEXTURE_NUM] has an invalid bit depth of [TEXTURE_BIT_DEPTH]. Replace texture [TEXTURE_NUM] with an RGB [MAX_SIZE]x[MAX_SIZE] or smaller image then click "Apply" again.
notification-invalid-terrain-alpha-not-fully-loaded = Couldn't set region textures: Terrain texture [TEXTURE_NUM] is not fully loaded, but is assumed to contain transparency due to a bit depth of [TEXTURE_BIT_DEPTH]. Transparency is not currently supported for terrain textures. If texture [TEXTURE_NUM] is opaque, wait for the texture to fully load and then click "Apply" again. Alpha is only supported for terrain materials (PBR Metallic Roughness), when alphaMode="MASK" and doubleSided=false.
notification-invalid-terrain-alpha = Couldn't set region textures: Terrain texture [TEXTURE_NUM] contains transparency. Transparency is not currently supported for terrain textures. Replace texture [TEXTURE_NUM] with an opaque RGB image, then click "Apply" again. Alpha is only supported for terrain materials (PBR Metallic Roughness), when alphaMode="MASK" and doubleSided=false.
notification-invalid-terrain-size = Couldn't set region textures: Terrain texture [TEXTURE_NUM] is too large at [TEXTURE_SIZE_X]x[TEXTURE_SIZE_Y]. Replace texture [TEXTURE_NUM] with an RGB [MAX_SIZE]x[MAX_SIZE] or smaller image then click "Apply" again.
notification-invalid-terrain-material-not-loaded = Couldn't set region materials: Terrain material [MATERIAL_NUM] is not loaded. Wait for the material to load, or replace material [MATERIAL_NUM] with a valid material.
notification-invalid-terrain-material-load-failed = Couldn't set region materials: Terrain material [MATERIAL_NUM] failed to load. Replace material [MATERIAL_NUM] with a valid material.
notification-invalid-terrain-material-double-sided = Couldn't set region materials: Terrain material [MATERIAL_NUM] is double-sided. Double-sided materials are not currently supported for PBR terrain. Replace material [MATERIAL_NUM] with a material with doubleSided=false.
notification-invalid-terrain-material-alpha-mode = Couldn't set region materials: Terrain material [MATERIAL_NUM] is using the unsupported alphaMode="[MATERIAL_ALPHA_MODE]". Replace material [MATERIAL_NUM] with a material with alphaMode="OPAQUE" or alphaMode="MASK".
notification-max-allowed-agent-on-region = You can only have [MAX_AGENTS] allowed residents.
notification-max-banned-agents-on-region = You can only have [MAX_BANNED] banned residents.
notification-max-agent-on-region-batch = Failure while attempting to add [NUM_ADDED] agents: Exceeds the [MAX_AGENTS] [LIST_TYPE] limit by [NUM_EXCESS].
notification-max-allowed-groups-on-region = You can only have [MAX_GROUPS] groups.
notification-max-managers-on-region = You can only have [MAX_MANAGER] estate managers.
notification-owner-cannot-be-denied = Cannot add estate owner to estate 'Banned resident' list.
notification-problem-adding-estate-manager-banned = Unable to add banned resident to estate manager list.
notification-problem-banning-estate-manager = Unable to add estate manager [AGENT] to banned list.
# The reference wraps the group name in <nolink> markup; linkification is not
# ported yet, so the plain token is kept.
notification-group-is-already-in-list = [GROUP] is already in the Allowed Groups list.
notification-agent-is-already-in-list = [AGENT] is already in your [LIST_TYPE] list.
notification-agents-are-already-in-list = [AGENT] are already in your [LIST_TYPE] list.
notification-agent-was-added-to-list = [AGENT] was added to [LIST_TYPE] list of [ESTATE].
notification-agents-were-added-to-list = [AGENT] were added to [LIST_TYPE] list of [ESTATE].
notification-agent-was-removed-from-list = [AGENT] was removed from [LIST_TYPE] list of [ESTATE].
notification-agents-were-removed-from-list = [AGENT] were removed from [LIST_TYPE] list of [ESTATE].
notification-problem-importing-estate-covenant = Problem importing estate covenant.
notification-problem-adding-estate-manager = Problems adding a new estate manager. One or more estates may have a full manager list.
notification-problem-adding-estate-ban-manager = Unable to add estate owner or manager to ban list.
notification-problem-adding-estate-generic = Problems adding to this estate list. One or more estates may have a full list.
notification-estate-parcel-access-override = Unchecking this option may remove restrictions that parcel owners have added to prevent griefing, maintain privacy, or protect underage residents from adult material. Please discuss with your parcel owners as needed.
notification-estate-parcel-environment-override = (Estate-wide change: [ESTATENAME]) Unchecking this option will remove any custom environments that parcel owners have added to their parcels. Please discuss with your parcel owners as needed. Do you wish to proceed?
notification-estate-change-covenant = Are you sure you want to change the estate covenant?
notification-region-entry-access-blocked-preferences-out-of-sync = We are having technical difficulties with your region entry because your preferences are out of sync with the server.
notification-confirm-kick = Do you REALLY want to kick all residents off the grid?
notification-kick-user = Kick this Resident with what message?
notification-kick-user-default = An administrator has logged you off.
notification-kick-all-users = Kick everyone currently on the grid with what message?
notification-freeze-user = Freeze this Resident with what message?
notification-freeze-user-default = You have been frozen. You cannot move or chat. An administrator will contact you via instant message (IM).
notification-unfreeze-user = Unfreeze this Resident with what message?
notification-unfreeze-user-default = You are no longer frozen.
notification-message-estate = Type a short announcement which will be sent to everyone currently in your estate.
notification-change-linden-estate = You are about to change a Linden owned estate (mainland, teen grid, orientation, etc.). This is EXTREMELY DANGEROUS because it can fundamentally affect the resident experience. On the mainland, it will change thousands of regions and make the spaceserver hiccup. Proceed?
notification-change-linden-access = You are about to change the access list for a Linden owned estate (mainland, teen grid, orientation, etc.). This is DANGEROUS and should only be done to invoke the hack allowing objects/L$ to be transferred in/out of a grid. It will change thousands of regions and make the spaceserver hiccup.
notification-estate-allowed-agent-add = Add to allowed list for this estate only or for [ALL_ESTATES]?
notification-estate-allowed-agent-remove = Remove from allowed list for this estate only or for [ALL_ESTATES]?
notification-estate-allowed-group-add = Add to group allowed list for this estate only or for [ALL_ESTATES]?
notification-estate-allowed-group-remove = Remove from group allowed list for this estate only or [ALL_ESTATES]?
notification-estate-banned-agent-add = Deny access for this estate only or for [ALL_ESTATES]?
notification-estate-banned-agent-remove = Remove this Resident from the ban list for access for this estate only or for [ALL_ESTATES]?
notification-estate-manager-add = Add estate manager for this estate only or for [ALL_ESTATES]?
notification-estate-manager-remove = Remove estate manager for this estate only or for [ALL_ESTATES]?
notification-estate-allowed-experience-add = Add to allowed list for this estate only or for [ALL_ESTATES]?
notification-estate-allowed-experience-remove = Remove from allowed list for this estate only or for [ALL_ESTATES]?
notification-estate-blocked-experience-add = Add to blocked list for this estate only or for [ALL_ESTATES]?
notification-estate-blocked-experience-remove = Remove from blocked list for this estate only or for [ALL_ESTATES]?
notification-estate-trusted-experience-add = Add to key list for this estate only or for [ALL_ESTATES]?
notification-estate-trusted-experience-remove = Remove from key list for this estate only or for [ALL_ESTATES]?
notification-estate-ban-user = Deny access for [EVIL_USER] for this estate only or for [ALL_ESTATES]?
notification-estate-ban-user-multiple = Deny access for the following residents this estate only or for [ALL_ESTATES]? [RESIDENTS]
notification-estate-kick-user = Kick [EVIL_USER] from this estate?
notification-estate-kick-multiple = Kick the following residents from this estate? [RESIDENTS]
notification-estate-teleport-home-user = Teleport [AVATAR_NAME] home?
notification-estate-teleport-home-multiple = Teleport the following residents home? [RESIDENTS]
notification-pathfinding-dirty = The region has pending pathfinding changes. If you have build rights, you may rebake the region by clicking on the "Rebake" button.
notification-pathfinding-dirty-rebake = The region has pending pathfinding changes. If you have build rights, you may rebake the region by clicking on the "Rebake region" button.
notification-dynamic-pathfinding-disabled = Dynamic pathfinding is not enabled on this region. Scripted objects using pathfinding LSL calls may not operate as expected on this region.
notification-pathfinding-cannot-rebake-navmesh = An error occurred. There may be a network or server problem, or you may not have build rights. Sometimes logging out and back in will solve this problem.
notification-region-about-to-shutdown = The region you're trying to enter is about to shut down.
notification-ur-banned-from-region = You are banned from the region.
notification-no-teen-grid-access = Your account cannot connect to this teen grid region.
notification-improper-payment-status = You do not have proper payment status to enter this region.
notification-must-get-age-region = You must be age 18 or over to enter this region.
notification-region-restart-minutes-toast = The region "[NAME]" will restart in [MINUTES] minutes. If you stay in this region when it shuts down, you will be logged out.
notification-region-restart-seconds-toast = The region "[NAME]" will restart in [SECONDS] seconds. If you stay in this region when it shuts down, you will be logged out.
notification-avatar-frozen = [AV_FREEZER] has frozen you. You cannot move or interact with the world.
notification-avatar-frozen-duration = [AV_FREEZER] has frozen you for [AV_FREEZE_TIME] seconds. You cannot move or interact with the world.
notification-you-froze-avatar = Avatar frozen.
notification-avatar-has-unfrozen-you = [AV_FREEZER] has unfrozen you.
notification-avatar-unfrozen = Avatar unfrozen.
notification-avatar-freeze-failure = Freeze failed because you don't have admin permission for that parcel.
notification-avatar-freeze-thaw = Your freeze expired, go about your business.
notification-avatar-cant-freeze = Sorry, can't freeze that user.
notification-eject-coming-soon = You are no longer allowed here and have [EJECT_TIME] seconds to leave.
notification-no-enter-region-maybe-full = You can't enter region "[NAME]". It may be full or restarting soon.
notification-sorry-cant-eject-user = Sorry, can't eject that user.
notification-avatar-eject-failed = Eject failed because you don't have admin permission for that parcel.
notification-full-region-cant-enter = You can't enter this region because the region is full.
notification-estate-manager-failed-ll-teleport-home = The object '[OBJECT_NAME]' at [SLURL] cannot teleport estate managers home.
notification-cant-teleport-could-not-find-user = Could not find user to teleport home
notification-terrain-upload-failed = Terrain upload failed.
notification-terrain-file-written = Terrain file written.
notification-terrain-file-written-starting-download = Terrain file written, starting download...
notification-terrain-baked = Terrain baked.
notification-god-beats-freeze = Your godlike powers break the freeze!
notification-region-entry-access-blocked-notify-adults-only = The region you're trying to visit contains [REGIONMATURITY] content, which is accessible to adults only.
notification-terrain-downloaded = Terrain.raw downloaded.
notification-entering-god-mode = Entering god mode, level [LEVEL]
notification-leaving-god-mode = Now leaving god mode, level [LEVEL]
notification-avatar-ejected = Avatar ejected.
notification-server-version-changed = The region you have entered is running a different simulator version. Current simulator: [NEWVERSION] Previous simulator: [OLDVERSION]

## Button labels for the consolidated catalogue port.

notification-button-create-a-new-account = Create a new account
notification-button-try-again = Try again
notification-button-create-account = Create Account...
notification-button-continue = Continue
notification-button-confirm-and-log-out = Confirm and log out
notification-button-help = Help
notification-button-teleport = Teleport
notification-button-confirm = Confirm
notification-button-male = Male
notification-button-female = Female
notification-button-install = Install
notification-button-skip = Skip
notification-button-not-now = Not Now
notification-button-reset = Reset
notification-button-remind-me-next-time = Remind me next time
notification-button-move-items = Move item(s)
notification-button-dont-move-items = Don't move item(s)
notification-button-deed = Deed
notification-button-unlink = Unlink
notification-button-discard-changes = Discard changes
notification-button-keep-editing-2 = Keep editing
notification-button-strip-alpha = Strip Alpha
notification-button-use-as-is = Use As Is
notification-button-replace-current-list = Replace Current List
notification-button-use-new-name = Use New Name
notification-button-delete = Delete
notification-button-accept = Accept
notification-button-decline = Decline
notification-button-mute = Mute
notification-button-respond = Respond
notification-button-later = Later
notification-button-go-to-knowledge-base = Go to Knowledge Base
notification-button-change-preferences = Change preferences
notification-button-dont-quit = Don't Quit
notification-button-fix-it = Fix it
notification-button-keep-it = Keep it
notification-button-all-modes = All modes
notification-button-current-mode = Current mode
notification-button-save-backup = Save backup
notification-button-restore-and-quit = Restore and Quit
notification-button-create = Create
notification-button-apply-changes = Apply Changes
notification-button-ignore-changes = Ignore Changes
notification-button-eject = Eject
notification-button-ban = Ban
notification-button-join = Join
notification-button-create-group-for-l-cost = Create group for L$[COST]
notification-button-info = Info
notification-button-freeze = Freeze
notification-button-unfreeze = Unfreeze
notification-button-eject-and-ban = Eject and Ban
notification-button-done = Done
notification-button-play-media-now = Play Media Now
notification-button-always-play-media = Always Play Media
notification-button-do-not-play-media = Do Not Play Media
notification-button-play = Play
notification-button-dont-play = Don't play
notification-button-enable = Enable
notification-button-disable = Disable
notification-button-allow = Allow
notification-button-deny = Deny
notification-button-action-now = [ACTION] Now
notification-button-condition-allow-this-domain = [CONDITION] Allow This Domain
notification-button-condition-allow-this-url = [CONDITION] Allow This URL
notification-button-blacklist = Blacklist
notification-button-whitelist = Whitelist
notification-button-add = Add
notification-button-pay = Pay
notification-button-upload = Upload
notification-button-details = Details
notification-button-copy = Copy
notification-button-remove-items-and-delete = Remove item(s) and delete
notification-button-check-trash-folder = Check trash folder
notification-button-i-will-empty-trash-later = I will empty trash later
notification-button-show = Show
notification-button-show-2 = (Show)
notification-button-accept-2 = (Accept)
notification-button-discard-2 = (Discard)
notification-button-mute-sender = Mute Sender
notification-button-okay = Okay
notification-button-go-to-page = Go to page
notification-button-go-now = Go Now...
notification-button-trust = Trust
notification-button-change-and-continue = Change and continue
notification-button-change-and-continue-2 = Change and Continue
notification-button-always-allow = Always Allow

## Dialog titles for the consolidated catalogue port.

notification-title-prompt-for-mfa-token = Prompt for MFA Token
notification-title-save-material = Save Material
notification-title-image-contains-empty-alpha-channel = Image Contains Empty Alpha Channel
notification-title-add-auto-replace-list = Add Auto-Replace List
notification-title-rename-auto-replace-list = Rename Auto-Replace List
notification-title-remove-auto-replace-list = Remove Auto-Replace List
notification-title-reset-all-settings = Reset all settings
notification-title-save-environmental-settings = Save Environmental Settings
notification-title-add-friend = Add Friend
notification-title-block-object-by-name-failed = Block object by name failed
notification-title-friendship-offer-from-name-label = Friendship offer from [NAME_LABEL]
notification-title-parcel-is-playing-media = Parcel is Playing Media
notification-title-cannot-buy-objects = Cannot Buy Objects
notification-title-cannot-buy-contents = Cannot Buy Contents
notification-title-unavailable-mode-warning = Unavailable Mode Warning
notification-title-create-folder = Create folder
notification-title-rename-landmark = Rename Landmark
notification-title-rename-gesture = Rename Gesture
notification-title-rename-selected-item = Rename Selected Item
notification-title-inventory-offer-from-name-label = Inventory offer from [NAME_LABEL]
notification-title-inventory-validation-errors = Inventory Validation Errors
notification-title-create-subfolder = Create subfolder
notification-title-ungroup-folder = Ungroup folder
notification-title-about-requests-for-the-debit-permission = About Requests for the Debit Permission
notification-title-teleport-offer-from-name-label = Teleport offer from [NAME_LABEL]
notification-title-voice-version-mismatch = Voice Version Mismatch
notification-title-restriction-request-from-name-label = Restriction request from [NAME_LABEL]

## UI hints (viewer-notification-catalogue-ui-hints). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-tutorial-not-found = No tutorial is currently available.
notification-teleport-to-landmark = To teleport to locations like '[NAME]', click on the "Places" button, then select the Landmarks tab in the window that opens. Click on any landmark to select it, then click 'Teleport' at the bottom of the window. (You can also double-click on the landmark, or right-click it and choose 'Teleport'.)
notification-unable-to-find-help-topic = Unable to find the help topic for this element.
notification-hint-chat = To join the conversation, type into the chat field below.
notification-hint-sit = To stand up and exit the sitting position, click the Stand button.
notification-hint-speak = Click the Speak button to turn your microphone on and off. Click on the up arrow to see the voice control panel. Hiding the Speak button will disable the voice feature.
notification-hint-destination-guide = The Destination Guide contains thousands of new places to discover. Select a location and choose Teleport to start exploring.
notification-hint-side-panel = Get quick access to your inventory, outfits, profiles and more in the side panel.
notification-hint-move = To walk or run, open the Move Panel and use the directional arrows to navigate. You can also use the directional keys on your keyboard.
notification-hint-move-click = 1. Click to Walk Click anywhere on the ground to walk to that spot. 2. Click and Drag to Rotate View Click and drag anywhere on the world to rotate your view
notification-hint-display-name = Set your customizable display name here. This is in addition to your unique username, which can't be changed. You can change how you see other people's names in your preferences.
notification-hint-view = To change your camera view, use the Orbit and Pan controls. Reset your view by pressing Escape or walking.
notification-hint-inventory = Check your inventory to find items. Newest items can be easily found in the Recent tab.
notification-hint-linden-dollar = Here's your current balance of L$. Click Buy L$ to purchase more Linden Dollars.
notification-first-use-fly-override = Caution: Use the Fly Override responsibly! Using the Fly Override without the land owner's permission may result in your avatar being banned from the parcel in which you are flying.

## Miscellaneous (viewer-notification-catalogue-misc). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-generic-alert-yes-cancel = [MESSAGE]
notification-generic-alert-ok = [MESSAGE]
notification-invalid-keystroke = There was an invalid keystroke entered. [REASON]. Please input a valid text.
notification-save-changes = Save Changes?
notification-no-frontmost-floater = No frontmost floater to save.
notification-error-message = [ERROR_MESSAGE]
notification-system-message-tip = [MESSAGE]
notification-cancelled = Cancelled.
notification-deactivated-gestures-trigger = Deactivated gestures with same trigger: [NAMES]
notification-god-message = [NAME] [MESSAGE]
notification-max-list-select-message = You may only select up to [MAX_SELECT] items from this list.
notification-godlike-request-failed = godlike request failed
notification-generic-request-failed = generic request failed
notification-special-powers-request-failed-logged = Request for special powers failed. This request has been logged.
notification-expire-explanation = The system is currently unable to process your request. The request timed out.
notification-die-explanation = The system is unable to process your request.
notification-reg-ex-fail = Error in the regular expression: [EWHAT]
notification-whitelist-reminder = To improve the viewer's performance, please whitelist it. Some antivirus programs may mistakenly block parts of the viewer, slowing down its performance and causing some features to malfunction. To prevent these issues, we strongly recommend adding the viewer to your antivirus program's whitelist (or exclusion list). This will ensure the viewer runs smoothly. For detailed instructions on how to whitelist the viewer - including a list of files and folders to exclude - please visit our guide: https://wiki.firestormviewer.org/antivirus_whitelisting

## Login & session (viewer-notification-catalogue-login-session). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-login-failed-no-network = Could not connect to the [CURRENT_GRID]. '[DIAGNOSTIC]' Make sure your Internet connection is working properly.
notification-login-failed-to-parse = Viewer received malformed response from server. Please, make sure your Internet connection is working properly and try again later. If you feel this is in error, please contact Support.
notification-must-enter-password-to-log-in = Please enter your Password to log in.
notification-must-have-account-to-log-in = You need to enter the Username name of your avatar. You need an account to enter [CURRENT_GRID]. Would you like to create one now?
notification-invalid-credential-format = You need to enter either the Username or both the First and Last name of your avatar into the Username field, then login again.
notification-invalid-grid = '[GRID]' is not a valid grid identifier.
notification-invalid-location-slurl = Your start location did not specify a valid grid.
notification-start-region-empty = Your Start Region is not defined. Please type the Region name in Start Location box or choose My Last Location or My Home as your Start Location.
notification-first-run = The viewer installation is complete. If this is your first time using [CURRENT_GRID], you will need to create an account before you can log in.
notification-login-cant-remove-username = Already remembered user can be forgotten from Me > Preferences > Advanced > Remembered Usernames.
notification-login-cant-remove-cur-username = Forgetting the logged-in user requires you to log out.
notification-login-packet-never-received = We're having trouble connecting. There may be a problem with your Internet connection or the [CURRENT_GRID]. You can either check your Internet connection and try again in a few minutes, click Help to view the [SUPPORT_SITE], or click Teleport to attempt to teleport home.
notification-login-packet-never-received-no-tp = We're having trouble connecting. There may be a problem with your Internet connection or the [CURRENT_GRID]. You can either check your Internet connection and try again in a few minutes or click Help to view the [SUPPORT_SITE].
notification-login-remove-multi-grid-user-data = Local Data you are deleting is shared between multiple grids, are you sure you want to delete it?
notification-welcome-choose-sex = Your character will appear in a moment. Use arrow keys to walk. Press the F1 key at any time for help or to learn more about [CURRENT_GRID]. Please choose the male or female avatar. You can change your mind later.
notification-required-update = Version [VERSION] is required for login. Please download from https://secondlife.com/support/downloads/
notification-pause-for-update = Version [VERSION] is required for login. Release notes: [URL] Click OK to download and install.
notification-downloading-update = Downloading update [VERSION]... The viewer will restart once the download is complete.
notification-optional-update-ready = Version [VERSION] has been downloaded and is ready to install. Release notes: [URL] Click OK to install.
notification-prompt-optional-update = Version [VERSION] has been downloaded and is ready to install. Release notes: [URL] Proceed?
notification-login-failed-unknown = Sorry, login failed for an unrecognized reason. If you continue to get this message, please check the [SUPPORT_SITE].
notification-caps-key-on = Your Caps Lock key is on. This might affect your password.
notification-failed-to-get-benefits = Unfortunately, we were unable to get benefits information for this session. This should not happen in a normal production environment. Please contact support. This session will not work normally and we recommend that you restart.
notification-no-connect = We're having trouble connecting using [PROTOCOL] [HOSTID]. Please check your network and firewall setup.
notification-socks-not-permitted = The SOCKS 5 proxy "[HOST]:[PORT]" refused the connection, not allowed by rule set.
notification-socks-connect-error = The SOCKS 5 proxy "[HOST]:[PORT]" refused the connection, could not open TCP channel.
notification-socks-not-acceptable = The SOCKS 5 proxy "[HOST]:[PORT]" refused the selected authentication system.
notification-socks-auth-fail = The SOCKS 5 proxy "[HOST]:[PORT]" reported your credentials are invalid.
notification-socks-udp-fwd-not-granted = The SOCKS 5 proxy "[HOST]:[PORT]" refused the UDP associate request.
notification-socks-host-connect-failed = Could not connect to SOCKS 5 proxy server "[HOST]:[PORT]".
notification-socks-unknown-status = Unknown proxy error with server "[HOST]:[PORT]".
notification-socks-invalid-host = Invalid SOCKS proxy address or port "[HOST]:[PORT]".
notification-confirm-remove-grid = Are you sure you want to remove [REMOVE_GRID] from the grid list?
notification-can-not-remove-connected-grid = You can not remove [REMOVE_GRID] while being connected to it.
notification-block-login-info = [REASON]
notification-testversion-expired = This test version of the viewer has expired and cannot be used any further.
notification-cant-add-grid = Could not add [GRID] to the grid list. [REASON] contact support of [GRID].
notification-confirm-remove-credential = Delete saved login for [NAME]?
notification-prompt-mfa-token = [MESSAGE]
notification-prompt-mfa-token-with-save = [MESSAGE]
notification-warn-force-login-url = Login splash screen URL is overridden for testing purposes. Reset the URL to default?

## Marketplace (viewer-notification-catalogue-marketplace). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-confirm-no-copy-to-outbox = You don't have permission to copy one or more of these items to the Merchant Outbox. You can move them or leave them behind.
notification-outbox-folder-created = A new folder has been created for each item you have transferred into the top level of your Merchant Outbox.
notification-outbox-import-complete = Success All folders were successfully sent to the Marketplace.
notification-outbox-import-had-errors = Some folders did not transfer Errors occurred when some folders were sent to the Marketplace. Those folders are still in your Merchant Outbox. See the error log for more information.
notification-outbox-import-failed = Transfer failed with error '[ERROR_CODE]' No folders were sent to the Marketplace because of a system or network error. Try again later.
notification-outbox-init-failed = Marketplace initialization failed with error '[ERROR_CODE]' Initialization with the Marketplace failed because of a system or network error. Try again later.
notification-stock-paste-failed = Copy or move to Stock Folder failed with error : '[ERROR_CODE]'
notification-merchant-paste-failed = Copy or move to Marketplace Listings failed with error : '[ERROR_CODE]'
notification-merchant-transaction-failed = The transaction with the Marketplace failed with the following error : [ERROR_REASON][ERROR_DESCRIPTION]
notification-merchant-unprocessable-entity = We are unable to list this product or activate the version folder. Usually this is caused by missing information in the listing description form, but it may be due to errors in the folder structure. Either edit the listing or check the listing folder for errors.
notification-merchant-listing-failed = Listing to Marketplace failed with error : '[ERROR_CODE]'
notification-merchant-folder-activation-failed = Activating this version folder failed with error : '[ERROR_CODE]'
notification-merchant-force-validate-listing = In order to create your listing, we fixed the hierarchy of your listing contents.
notification-confirm-merchant-active-change = This action will change the active content of this listing. Do you want to continue?
notification-confirm-merchant-move-inventory = Items dragged to the Marketplace Listings window are moved from their original locations, not copied. Do you want to continue?
notification-confirm-listing-cut-or-delete = Moving or deleting a listing folder will delete your Marketplace listing. If you would like to keep the Marketplace listing, move or delete the contents of the version folder you would like to modify. Do you want to continue?
notification-confirm-copy-to-marketplace = You don't have permission to copy one or more of these items to the Marketplace. You can move them or leave them behind.
notification-confirm-merchant-unlist = This action will unlist this listing. Do you want to continue?
notification-confirm-merchant-clear-version = This action will deactivate the version folder of the current listing. Do you want to continue?
notification-alert-merchant-listing-not-updated = This listing could not be updated. Click here to edit it on the Marketplace.
notification-alert-merchant-listing-cannot-wear = You cannot wear clothes or body parts that are in the Marketplace Listings folder.
notification-alert-merchant-listing-invalid-id = Invalid listing ID.
notification-alert-merchant-listing-activate-required = There are several or no version folders in this listing. You will need to select and activate one independently later.
notification-alert-merchant-stock-folder-split = We have separated stock items of different types into separate stock folders, so your folder is arranged in a way that we can list it.
notification-alert-merchant-stock-folder-empty = We have unlisted your listing because the stock is empty. You need to add more units to the stock folder to list the listing again.
notification-alert-merchant-version-folder-empty = We have unlisted your listing because the version folder is empty. You need to add items to the version folder to list the listing again.
notification-slm-update-folder = [MESSAGE]
notification-title-marketplace-associate-listing = Associate Listing
notification-marketplace-associate-listing = Enter the Marketplace listing ID to associate this folder with.
notification-title-marketplace-validation-report = Marketplace Validation
notification-marketplace-validation-report = No errors or warnings to report

## The Marketplace Listings folder (viewer-inventory-marketplace-operations):
## why a row may not go into a listing (the reference's TooltipOutbox* strings),
## the lines of a listing check (its "Marketplace Validation …" strings) and
## the menu entries.

marketplace-refusal-linked = You can't put linked items or folders on the marketplace
marketplace-refusal-no-transfer = One or more of these objects cannot be sold or transferred
marketplace-refusal-worn = You can't put items you are wearing in the Marketplace Listings folder
marketplace-refusal-not-in-inventory = You can only put items from your inventory on the marketplace
marketplace-refusal-calling-card = You can't put calling cards on the marketplace
marketplace-refusal-mixed-stock = All items in a stock folder must have the same type and permission
marketplace-refusal-too-many-objects = Item count exceeds { $amount }. In order to sell more than { $amount } items in one listing, you must box some of them.
marketplace-refusal-too-many-stock-items = Stock items count exceeds { $amount }.
marketplace-refusal-too-many-folders = Subfolder count exceeds { $amount }. Decrease the number of folders in your listing; box items if necessary.
marketplace-refusal-folder-levels = Depth of nested folders exceeds { $amount }. Decrease the depth of folders-within-folders; box items if necessary.
marketplace-refusal-not-accepted = Cannot move item in that folder.
marketplace-refusal-not-merchant = Before sending items to the Marketplace you will need to set yourself up as a merchant (free of charge).
marketplace-error-prefixed = Error: { $error }
marketplace-validation-no-errors = No errors or warnings to report
marketplace-validation-fine = {""}
marketplace-validation-stock-misplaced-fixed = : Warning: stock folder must be contained by a version folder
marketplace-validation-stock-misplaced = : Error: stock folder must be contained by a version folder
marketplace-validation-refused = : Error: { $reason }
marketplace-validation-mixed-stock = : Error: all items in a stock folder must be no-copy and of the same type
marketplace-validation-subfolder-in-stock = : Error: stock folder cannot contain subfolders
marketplace-validation-empty-folder = : Warning: folder doesn't contain any items
marketplace-validation-created-stock = : Warning: creating stock folder
marketplace-validation-created-version = : Warning: creating version folder
marketplace-validation-moved = : Warning : moving items
marketplace-validation-removed = : Warning: folder content transferred to stock folder, removing empty folder
marketplace-validation-stock-item = : Error: no-copy items must be contained by a stock folder
marketplace-validation-unwrapped-item = : Warning: items must be contained by a version folder
marketplace-validation-empty-version = : Warning: version folder must contain at least 1 item
marketplace-validation-empty-stock = : Warning: stock folder must contain at least 1 item
menu-inv-marketplace-create-listing = Create listing
menu-inv-marketplace-associate-listing = Associate listing
menu-inv-marketplace-get-listing = Get (Refresh) listing
menu-inv-marketplace-check-listing = Check for errors
menu-inv-marketplace-edit-listing = Edit listing
menu-inv-marketplace-list = List
menu-inv-marketplace-unlist = Unlist
menu-inv-marketplace-activate = Activate
menu-inv-marketplace-deactivate = Deactivate
menu-inv-marketplace-copy = Copy to Marketplace Listings
menu-inv-marketplace-move = Move to Marketplace Listings
inventory-received-items = Received Items
inventory-received-items-count = Received Items ({ $count })

## Snapshot & social (viewer-notification-catalogue-snapshot-social). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-upload-auction-snapshot-fail = There was a problem uploading the auction snapshot due to the following reason: [REASON]
notification-prompt-recipient-email = Please enter a valid email address for the recipient(s).
notification-prompt-self-email = Please enter your email address.
notification-prompt-missing-subj-msg = Email snapshot with the default subject or message?
notification-error-processing-snapshot = Error processing snapshot data.
notification-error-encoding-snapshot = Error encoding snapshot.
notification-error-photo-cannot-afford = You need L$[COST] to save a photo to your inventory. You may either buy L$ or save the photo to your computer instead.
notification-error-encoding-image = Failed to encode image, reason: [REASON]
notification-error-texture-cannot-afford = You need L$[COST] to save a texture to your inventory. You may either buy L$ or save the photo to your computer instead.
notification-error-uploading-postcard = There was a problem sending a snapshot due to the following reason: [REASON]
notification-error-uploading-report-screenshot = There was a problem uploading a report screenshot due to the following reason: [REASON]
notification-delete-classified = Delete classified '[NAME]'? There is no reimbursement for fees paid.
notification-classified-save = Save changes to classified [NAME]?
notification-classified-insufficient-funds = Insufficient funds to create classified.
notification-profile-delete-classified = Delete classified [CLASSIFIED]?
notification-profile-delete-pick = Delete pick [PICK]?
notification-profile-unpublished-classified = You have unpublished classifieds. They will be lost if you close the window.
notification-profile-unsaved-changes = You have unsaved changes.
notification-load-previous-report-screenshot = Do you want to use previous screenshot for your report?
notification-cannot-upload-snapshot-email-too-big = Unable to upload snapshot [FILE] due to the following reason: [REASON] File might be too big, try reducing resolution, quality or try again later.
notification-cannot-upload-snapshot-web-too-big = Unable to upload snapshot. File might be too big, try reducing resolution or try again later.
notification-blank-classified-name = You must specify a name for your classified.
notification-min-classified-price = Price to pay for listing must be at least L$[MIN_PRICE]. Please enter a higher price.
notification-classified-must-be-alphanumeric = The name of your classified must start with a letter from A to Z or a number. No punctuation is allowed.
notification-uploading-auction-snapshot = Uploading in-world and web site snapshots. (Takes about 5 minutes.)
notification-upload-web-snapshot-done = Web site snapshot upload done.
notification-upload-snapshot-done = In-world snapshot upload is done.
notification-flickr-connect = [MESSAGE]
notification-primfeed-connect = [MESSAGE]
notification-snapshot-to-computer-failed = Failed to save snapshot to [PATH]: Disk is full. [NEED_MEMORY]KB is required but only [FREE_MEMORY]KB is free.
notification-snapshot-to-local-dir-not-exist = Failed to save snapshot to [PATH]: Directory does not exist.
notification-cant-upload-postcard = Unable to upload postcard. Try again later.
notification-exodus-flickr-verification-explanation = To use the Flickr upload feature you must authorize the viewer to access your account. If you proceed, your web browser will open Flickr's website, where you will be prompted to log in and authorize the viewer. You will then be given a code to copy back into the viewer. Would you like to authorize the viewer to post to your Flickr account?
notification-exodus-flickr-verification-prompt = Please authorize the viewer to post to your Flickr account in your web browser, then type the code given by the website below:
notification-exodus-flickr-verification-failed = Flickr verification failed. Please try again, and be sure to double check the verification code.
notification-exodus-flickr-upload-complete = Your snapshot can now be viewed here].
notification-fs-primfeed-upload-complete = Your Primfeed post can now be viewed here.
notification-pick-limit-reached = Can't create another pick because the maximum number of picks have been created already.
notification-primfeed-login-request-failed = Login request denied by Primfeed.
notification-primfeed-authorization-failed = Primfeed authorization failed. The authorization sequence was not completed.
notification-primfeed-authorization-already-in-progress = Primfeed authorization is already in progress. Please complete the Primfeed authorization in your web browser before trying again.
notification-primfeed-authorization-successful = Primfeed authorization completed. You may now post images to Primfeed.
notification-primfeed-validate-failed = Primfeed user validation failed. Primfeed did not recognise this account, or the login failed.
notification-primfeed-already-authorized = You have already linked this account to Primfeed. Use the reset button if you wish to start over.
notification-primfeed-user-status-failed = Primfeed user login successful, but status checks have failed. Please check the Primfeed is working.

## Objects & edit (viewer-notification-catalogue-objects-edit). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-unable-to-view-contents-more-than-one = Unable to view the contents of more than one item at a time. Please select only one object and try again.
notification-return-objects-deeded-to-group = Are you sure you want to return all objects shared with the group '[NAME]' on this parcel of land back to their previous owner's inventory? *WARNING* This will delete the non-transferable objects deeded to the group! Objects: [N]
notification-return-objects-owned-by-user = Are you sure you want to return all objects owned by the resident '[NAME]' on this parcel of land back to their inventory? Objects: [N]
notification-return-objects-owned-by-self = Are you sure you want to return all objects owned by you on this parcel of land back to your inventory? Objects: [N]
notification-return-objects-not-owned-by-self = Are you sure you want to return all objects *NOT* owned by you on this parcel of land back to their owner's inventory? Transferable objects deeded to a group will be returned to their previous owners. *WARNING* This will delete the non-transferable objects deeded to the group! Objects: [N]
notification-return-objects-not-owned-by-user = Are you sure you want to return all objects *NOT* owned by [NAME] on this parcel of land back to their owner's inventory? Transferable objects deeded to a group will be returned to their previous owners. *WARNING* This will delete the non-transferable objects deeded to the group! Objects: [N]
notification-return-objects-not-owned-by-group = Return the objects on this parcel of land that are NOT shared with the group [NAME] back to their owners? Objects: [N]
notification-acquire-error-too-many-objects = ACQUIRE ERROR: Too many objects selected.
notification-acquire-error-object-span = ACQUIRE ERROR: Objects span more than one region. Please move all objects to be acquired onto the same region.
notification-unable-to-link-objects = Unable to link these [COUNT] objects. You can link a maximum of [MAX] objects.
notification-cannot-link-incomplete-set = You can only link complete sets of objects, and must select more than one object.
notification-cannot-link-modify = Unable to link because you do not have modify permission on all the objects. Please make sure none are locked, and that you own all of them.
notification-cannot-link-permanent = Objects cannot be linked across region boundaries.
notification-cannot-link-across-regions = Objects cannot be linked across region boundaries.
notification-cannot-link-different-owners = Unable to link because not all of the objects have the same owner. Please make sure you own all of the selected objects.
notification-model-uploader-missing-physics-apple = Model upload is not yet available on Apple Silicon, but will be supported in an upcoming release. Workaround: Right-click the the viewer app in Finder, select 'Get Info', then check 'Open using Rosetta'
notification-model-uploader-missing-physics = Physics library is not present, some of the model uploader's functionality might not work or might not work correctly.
notification-error-undefined-grasses = Error: Undefined grasses: [SPECIES]
notification-error-undefined-trees = Error: Undefined trees: [SPECIES]
notification-god-delete-all-scripted-public-objects-by-user = Are you sure you want to delete all scripted objects owned by ** [AVATAR_NAME] ** on all others land in this region?
notification-god-delete-all-scripted-objects-by-user = Are you sure you want to DELETE ALL scripted objects owned by ** [AVATAR_NAME] ** on ALL LAND in this region?
notification-god-delete-all-objects-by-user = Are you sure you want to DELETE ALL objects (scripted or not) owned by ** [AVATAR_NAME] ** on ALL LAND in this region?
notification-confirm-object-delete-lock = At least one of the items you have selected is locked. Are you sure you want to delete these items?
notification-confirm-object-delete-no-copy = At least one of the items you have selected is not copyable. Are you sure you want to delete these items?
notification-confirm-object-delete-no-own = You do not own at least one of the items you have selected. Are you sure you want to delete these items?
notification-confirm-object-delete-lock-no-copy = At least one object is locked. At least one object is not copyable. Are you sure you want to delete these items?
notification-confirm-object-delete-lock-no-own = At least one object is locked. You do not own at least one object. Are you sure you want to delete these items?
notification-confirm-object-delete-no-copy-no-own = At least one object is not copyable. You do not own at least one object. Are you sure you want to delete these items?
notification-confirm-object-delete-lock-no-copy-no-own = At least one object is locked. At least one object is not copyable. You do not own at least one object. Are you sure you want to delete these items?
notification-confirm-object-take-lock = At least one object is locked. Are you sure you want to take these items?
notification-confirm-object-take-no-own = You do not own all of the objects you are taking. If you continue, next owner permissions will be applied and possibly restrict your ability to modify or copy them. Are you sure you want to take these items?
notification-confirm-object-take-lock-no-own = At least one object is locked. You do not own all of the objects you are taking. If you continue, next owner permissions will be applied and possibly restrict your ability to modify or copy them. However, you can take the current selection. Are you sure you want to take these items?
notification-only-copy-contents-of-single-item = Unable to copy the contents of more than one item at a time. Please select only one object and try again.
notification-cant-set-buy-object = Cannot set 'Buy Object' because the object is not for sale. Please set the object for sale and try again.
notification-deed-object-to-group = Deeding this object will cause the group to: * Receive L$ paid into the object
notification-return-to-owner = Are you sure you want to return the selected objects to their owners? Transferable deeded objects will be returned to their previous owners. *WARNING* No-transfer deeded objects will be deleted!
notification-cant-modify-content-in-no-mod-task = You don't have permission to modify content of this object
notification-too-many-prims-selected = There are too many prims selected. Please select [MAX_PRIM_COUNT] or fewer prims and try again.
notification-too-many-scripts-selected = Too many scripts in the objects selected. Please select fewer objects and try again
notification-click-action-not-payable = Warning: The 'Pay object' click action has been set, but it will only work if a script is added with a money() event.
notification-confirm-unlink = Do you really want to unlink the selected object?
notification-material-missing = Material is missing from database.
notification-material-no-permissions = You don't have permission to view this material.
notification-material-images-were-scaled = One or more textures in this material were scaled to be within the allowed limits. Textures must have power of two dimensions and must not exceed [MAX_SIZE]x[MAX_SIZE] pixels.
notification-rez-item-no-permissions = Insufficient permissions to rez the object(s).
notification-unable-to-load-material = Unable to load material. Please try again.
notification-missing-material-caps = Not connected to a materials capable region.
notification-cant-select-reflection-probe = You have placed a reflection probe, but 'Select Reflection Probes' is disabled. To be able to select reflection probes, check Build > Options > Select Reflection Probes.
notification-unable-to-link-while-downloading = Unable to link while downloading object data. Please try again.
notification-owned-objects-returned = The objects you own on the selected parcel of land have been returned back to your inventory.
notification-other-objects-returned = The objects on the selected parcel of land that is owned by [NAME] have been returned to his or her inventory.
notification-other-objects-returned2 = The objects on the selected parcel of land owned by the resident '[NAME]' have been returned to their owner.
notification-group-objects-returned = The objects on the selected parcel of land shared with the group [GROUPNAME] have been returned back to their owner's inventory. Transferable deeded objects have been returned to their previous owners. Non-transferable objects that are deeded to the group have been deleted.
notification-un-owned-objects-returned = The objects on the selected parcel that are *NOT* owned by you have been returned to their owners.
notification-first-sandbox = This is a sandbox area, and is meant to help residents learn how to build. Things you build here will be deleted after you leave, so do not forget to right-click you items and choose 'Take' to move your creation into your inventory.
notification-mesh-upload-error-details = [LABEL] failed to upload: [MESSAGE] [DETAILS] See Firestorm.log for details
notification-mesh-upload-error = [LABEL] failed to upload: [MESSAGE] See Firestorm.log for details
notification-mesh-upload-perm-error = Error while requesting mesh upload permissons.
notification-cannot-upload-material = Unable to upload material file. The file may be corrupted, in an unsupported format, or contain invalid data. Please check that you're using a valid GLTF/GLB file with proper material definitions.
notification-save-material-as-default = [DESC]
notification-save-material-as = Name this material:
notification-invalid-material-name = Please enter a non-empty name
notification-usaved-material-changes = You have unsaved changes.
notification-live-preview-unavailable = We cannot display a preview of this texture because it is no-copy and/or no-transfer.
notification-live-preview-unavailable-pbr = We cannot display a preview of this material because it is no-copy, no-transfer, and/or no-modify.
notification-face-paste-failed = Paste failed. [REASON]
notification-failed-to-apply-texture-no-copy-to-multiple = Failed to apply texture. You can not apply a no-copy texture to multiple objects.
notification-failed-to-apply-gltf-no-copy-to-multiple = Failed to apply GLTF material. You can not apply a no-copy material to multiple objects.
notification-face-paste-texture-permissions = You applied a texture with limited permissions, object will inherit permissions from texture.
notification-pathfinding-linksets-warn-on-phantom = Some selected linksets will have the Phantom flag toggled. Do you wish to continue?
notification-pathfinding-linksets-mismatch-on-restricted = Some selected linksets cannot be set to be '[REQUESTED_TYPE]' because of permission restrictions on the linkset. These linksets will be set to be '[RESTRICTED_TYPE]' instead. Do you wish to continue?
notification-pathfinding-linksets-mismatch-on-volume = Some selected linksets cannot be set to be '[REQUESTED_TYPE]' because the shape is non-convex. Do you wish to continue?
notification-pathfinding-linksets-warn-on-phantom-mismatch-on-restricted = Some selected linksets will have the Phantom flag toggled. Some selected linksets cannot be set to be '[REQUESTED_TYPE]' because of permission restrictions on the linkset. These linksets will be set to be '[RESTRICTED_TYPE]' instead. Do you wish to continue?
notification-pathfinding-linksets-warn-on-phantom-mismatch-on-volume = Some selected linksets will have the Phantom flag toggled. Some selected linksets cannot be set to be '[REQUESTED_TYPE]' because the shape is non-convex. Do you wish to continue?
notification-pathfinding-linksets-mismatch-on-restricted-mismatch-on-volume = Some selected linksets cannot be set to be '[REQUESTED_TYPE]' because of permission restrictions on the linkset. These linksets will be set to be '[RESTRICTED_TYPE]' instead. Some selected linksets cannot be set to be '[REQUESTED_TYPE]' because the shape is non-convex. These linksets' use types will not change. Do you wish to continue?
notification-pathfinding-linksets-warn-on-phantom-mismatch-on-restricted-mismatch-on-volume = Some selected linksets will have the Phantom flag toggled. Some selected linksets cannot be set to be '[REQUESTED_TYPE]' because of permission restrictions on the linkset. These linksets will be set to be '[RESTRICTED_TYPE]' instead. Some selected linksets cannot be set to be '[REQUESTED_TYPE]' because the shape is non-convex. These linksets' use types will not change. Do you wish to continue?
notification-pathfinding-linksets-change-to-flexible-path = The selected object affects the navmesh. Changing it to a Flexible Path will remove it from the navmesh.
notification-no-trans-no-save-to-contents = Cannot save '[OBJ_NAME]' to object contents because you do not have permission to transfer the object's ownership.
notification-pathfinding-return-multiple-items = You are returning [NUM_ITEMS] items. Are you sure you want to continue?
notification-pathfinding-delete-multiple-items = You are deleting [NUM_ITEMS] items. Are you sure you want to continue?
notification-now-own-object = You are now the owner of object [OBJECT_NAME]
notification-now-own-object-inv = You are now the owner of object [OBJECT_NAME] and it has been placed in your inventory.
notification-cant-rez-on-land = Can't rez object at [OBJECT_POS] because the owner of this land does not allow it. Use the land tool to see land ownership.
notification-rez-fail-too-many-requests = Object can not be rezzed because there are too many requests.
notification-no-new-object-region-full = Unable to create new object. The region is full.
notification-no-own-no-gardening = You can't create trees and grass on land you don't own.
notification-no-copy-perms-no-object = Copy failed because you lack permission to copy the object '[OBJ_NAME]'.
notification-no-trans-perms-no-object = Copy failed because the object '[OBJ_NAME]' cannot be transferred to you.
notification-add-to-nav-mesh-no-copy = Copy failed because the object '[OBJ_NAME]' contributes to navmesh.
notification-dupe-with-no-roots-selected = Duplicate with no root objects selected.
notification-cant-dupe-cuz-region-is-full = Can't duplicate objects because the region is full.
notification-cant-dupe-cuz-parcel-not-found = Can't duplicate objects - Can't find the parcel they are on.
notification-cant-create-cuz-parcel-full = Can't create object because the parcel is full.
notification-rez-attempt-failed = Attempt to rez an object failed.
notification-toxic-inv-rez-attempt-failed = Unable to create item that has caused problems on this region.
notification-inv-item-is-blacklisted = That inventory item has been blacklisted.
notification-no-can-rez-objects = You are not currently allowed to create objects.
notification-save-back-to-inv-disabled = Save Back To Inventory has been disabled.
notification-no-exist-no-save-to-contents = Cannot save '[OBJ_NAME]' to object contents because the object it was rezzed from no longer exists.
notification-no-mod-no-save-to-contents = Cannot save '[OBJ_NAME]' to object contents because you do not have permission to modify the object '[DEST_NAME]'.
notification-no-save-back-to-inv-disabled = Cannot save '[OBJ_NAME]' back to inventory -- this operation has been disabled.
notification-no-copy-no-sel-copy = You cannot copy your selection because you do not have permission to copy the object '[OBJ_NAME]'.
notification-no-trans-no-sel-copy = You cannot copy your selection because the object '[OBJ_NAME]' is not transferable.
notification-no-trans-no-copy = You cannot copy your selection because the object '[OBJ_NAME]' is not transferable.
notification-no-perms-no-removal = Removal of the object '[OBJ_NAME]' from the simulator is disallowed by the permissions system.
notification-no-mod-no-save-selection = Cannot save your selection because you do not have permission to modify the object '[OBJ_NAME]'.
notification-no-copy-no-save-selection = Cannot save your selection because the object '[OBJ_NAME]' is not copyable.
notification-no-mod-no-taking = You cannot take your selection because you do not have permission to modify the object '[OBJ_NAME]'.
notification-rez-dest-internal-error = Internal Error: Unknown destination type.
notification-delete-fail-obj-not-found = Delete failed because object not found
notification-cmo-parcel-full = Can't move object '[O]' to [P] in region [R] because the parcel is full.
notification-cmo-parcel-perms = Can't move object '[O]' to [P] in region [R] because your objects are not allowed on this parcel.
notification-cmo-parcel-resources = Can't move object '[O]' to [P] in region [R] because there are not enough resources for this object on this parcel.
notification-no-parcel-perms-no-object = Copy failed because you lack access to that parcel.
notification-cmo-region-version = Can't move object '[O]' to [P] in region [R] because the other region is running an older version which does not support receiving this object via region crossing.
notification-cmo-nav-mesh = Can't move object '[O]' to [P] in region [R] because you cannot modify the navmesh across region boundaries.
notification-cmowtf = Can't move object '[O]' to [P] in region [R] because of an unknown reason. ([F])
notification-no-perm-modify-object = You don't have permission to modify that object
notification-too-much-object-inventory-selected = Too many objects with large inventory are selected. Please select fewer objects and try again.
notification-cant-enable-phys-obj-contributes-to-nav = Can't enable physics for an object that contributes to the navmesh.
notification-cant-enable-phys-keyframed-obj = Can't enable physics for keyframed objects.
notification-cant-enable-phys-not-enough-land-resources = Can't enable physics for object -- insufficient land resources.
notification-cant-enable-phys-cost-too-great = Can't enable physics for object with physics resource cost greater than [MAX_OBJECTS]
notification-phantom-with-concave-piece = This object cannot have a concave piece because it is phantom and contributes to the navmesh.
notification-unable-add-item = Unable to add item!
notification-unable-edit-item = Unable to edit this!
notification-no-perm-to-edit = Not permitted to edit this.
notification-cant-save-item-doesnt-exist = Cannot save to object contents: Item no longer exists.
notification-cant-save-item-already-exists = Cannot save to object contents: Item with that name already exists in inventory
notification-cant-save-modify-attachment = Cannot save to object contents: This would modify the attachment permissions.
notification-asset-server-timeout-obj-return = Asset server didn't respond in a timely fashion. Object returned to the region.
notification-region-disable-physics-shapes = This region does not have physics shapes enabled.
notification-no-mod-navmesh-across-regions = You cannot modify the navmesh across region boundaries.
notification-no-set-physics-properties-on-object-type = Cannot set physics properties on that object type.
notification-no-set-root-prim-with-no-shape = Cannot set root prim to have no shape.
notification-no-region-support-phys-mats = This region does not have physics materials enabled.
notification-only-root-prim-phys-mats = Only root prims may have their physics materials adjusted.
notification-no-support-character-phys-mats = Setting physics materials on characters is not yet supported.
notification-invalid-phys-mat-property = One or more of the specified physics material properties was invalid.
notification-no-perms-alter-stitching-mesh-obj = You may not alter the stitching type of a mesh object.
notification-no-perms-alter-shape-mesh-obj = You may not alter the shape of a mesh object
notification-link-failed-owners-differ = Link failed -- owners differ
notification-link-failed-no-mod-navmesh-across-regions = Link failed -- cannot modify the navmesh across region boundaries.
notification-link-failed-no-perm-to-edit = Link failed because you do not have edit permission.
notification-link-failed-too-many-prims = Link failed -- too many primitives
notification-link-failed-cant-link-no-copy-no-trans = Link failed -- cannot link no-copy with no-transfer
notification-link-failed-nothing-linkable = Link failed -- nothing linkable.
notification-link-failed-too-many-pathfinding-chars = Link failed -- too many pathfinding characters
notification-link-failed-insufficient-land = Link failed -- insufficient land resources
notification-link-failed-too-much-physics = Object uses too many physics resources -- its dynamics have been disabled.
notification-cant-create-object-region-full = Unable to create requested object. The region is full.
notification-cant-create-animated-object-too-large = Unable to create requested animated object because it exceeds the rigged triangle limit.
notification-cant-create-multiple-obj-at-loc = You can't create multiple objects here.
notification-unable-to-create-obj-time-out = Unable to create requested object. Object is missing from database.
notification-unable-to-create-obj-unknown = Unable to create requested object. The request timed out. Please try again.
notification-unable-to-create-obj-missing-from-db = Unable to create requested object. Please try again.
notification-rez-failure-took-too-long = Rez failed, requested object took too long to load.
notification-failed-to-place-obj-at-loc = Failed to place object at specified location. Please try again.
notification-cant-create-plants-on-land = You cannot create plants on this land.
notification-cant-restore-object-no-world-pos = Cannot restore object. No world position found.
notification-cant-rez-object-invalid-mesh-data = Unable to rez object because its mesh data is invalid.
notification-cant-rez-object-too-many-scripts = Unable to rez object because there are already too many scripts in this region.
notification-cant-create-object-no-access = Your access privileges don't allow you to create objects there.
notification-cant-create-object = You are not currently allowed to create objects.
notification-invalid-object-params = Invalid object parameters
notification-cant-duplicate-object-no-access = Your access privileges don't allow you to duplicate objects here.
notification-cant-change-shape = You are not allowed to change this shape.
notification-no-perms-link-animated-object-too-large = Can't link these objects because the resulting animated object would exceed the rigged triangle limit.
notification-no-perms-set-flag-animated-object-too-large = Can't make this object into an animated object because it would exceed the rigged triangle limit.
notification-cant-change-animated-object-state-insufficient-land = Can't change animated object state for this object because it would cause parcel limit to be exceeded.
notification-error-no-mesh-data = Server error: cannot complete this operation because mesh data is not loaded.
notification-no-access-to-claim-objects = Your access privileges don't allow you to claim objects here.
notification-deed-failed-no-perm-to-deed-for-group = Deed failed because you do not have permission to deed objects for your group.
notification-cant-touch-object-banned-from-parcel = Can't touch/grab this object because you are banned from the land parcel.
notification-plz-narrow-delete-params = Please narrow your delete parameters.
notification-ten-objects-disabled-plz-refresh = Only the first 10 selected objects have been disabled. Refresh and make additional selections if required.
notification-cant-build-overflow-parcel = You cannot build objects here because doing so would overflow the parcel.
notification-claim-object-failed-no-permission = Claim object failed because you don't have permission
notification-cant-create-object-parcel-full = Can't create object because the parcel is full.
notification-failed-placing-object = Failed to place object at specified location. Please try again.
notification-cant-derez-inventory-error = Cannot derez object due to inventory fault.
notification-cant-find-object = Unable to find object.
notification-inventory-creation-in-world-object-failed = Inventory creation on in-world object failed.
notification-large-prim-agent-intersect = Cannot create large prims that intersect other residents. Please re-try when other residents have moved.
notification-default-object-permissions = There was a problem saving the default object permissions: [REASON]. Please try setting the default permissions later.
notification-export-finished = Export finished and saved to [FILENAME].
notification-export-failed = Export failed unexpectedly. Please see the log for details.
notification-export-collada-success = Successfully saved [OBJECT] to [FILENAME].
notification-export-collada-failure = Export of [OBJECT] to [FILENAME] failed.
notification-import-success = Successfully imported [COUNT] [OBJECT].
notification-cant-restore-to-world-no-copy = Restore to Last Position is not allowed for no copy items to prevent possible content loss.
notification-reflection-probe-applied = WARNING: You have made your object a Reflection Probe. This will implicitly change the object to mimic its influence volume and will make irreversible changes to the object. Do you want to continue?
notification-gltf-open-selection = You must select an object to act as a handle to the GLTF asset you are previewing.
notification-gltf-load-failed = Failed to load GLTF file. See log for details.
notification-gltf-save-failed = Failed to save GLTF file. See log for details.
notification-gltf-save-selection = You must select an object that has a GLTF asset associated with it.
notification-gltf-upload-selection = You must select an object that has local-only GLTF asset associated with it.
notification-gltf-upload-in-progress = Upload is currently in progress. Please try again later.
notification-water-exclusion-surfaces-warning = Checking the hide water box will overwrite the texture, bumpiness, and shininess choices.
notification-water-exclusion-no-material = Unable to apply material to the water exclusion surface.
notification-image-upload-resized = The texture you are uploading has been resized from [ORIGINAL_WIDTH]x[ORIGINAL_HEIGHT] to [NEW_WIDTH]x[NEW_HEIGHT] in order to to fit the maximum size of [MAX_WIDTH]x[MAX_HEIGHT] pixels.
notification-image-empty-alpha-layer = The image you are trying to upload contains an empty, or almost empty alpha channel (transparency information). This is almost always not desired and should be stripped off. Adding an alpha channel to an image will lead to textures flipping on top of each other at different camera angles, and it makes rendering slower. So, unless you really need this texture to have an empty / almost empty alpha channel, consider stripping it out.

## IM & chat (viewer-notification-catalogue-im-chat). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-friends-and-groups-only = Non-friends won't know that you've chosen to ignore their calls and instant messages.
notification-add-auto-replace-list = Name for the new list:
notification-rename-auto-replace-list = The name '[DUPNAME]' is in use Enter a new unique name:
notification-remove-auto-replace-list = '[LIST_NAME]' contains [MAP_SIZE] entries. Are you sure you want to delete this list?
notification-invalid-auto-replace-entry = The keyword must be a single word, and the replacement may not be empty. Allowed punctuation in keywords: ( ) . , - _
notification-invalid-auto-replace-list = That replacement list is not valid.
notification-do-not-disturb-mode-set = Unavailable mode is on. You will not be notified of incoming communications. - Other residents will receive your Unavailable mode response (set in Preferences > Privacy > Autoresponse). - Voice calls will be rejected.
notification-autorespond-mode-set = Autorespond mode is on. Incoming instant messages will now be answered with your configured autoresponse.
notification-autorespond-non-friends-mode-set = Autorespond mode for non-friends is on. Incoming instant messages from anyone who is not your friend will now be answered with your configured autoresponse.
notification-confirm-adding-chat-participants = When you add a person to an existing conversation, a new conversation will be created. All participants will receive new conversation notifications.
notification-chatter-box-session-start-error = Unable to start a new chat session with [RECIPIENT]. [REASON]
notification-chatter-box-session-event-error = [EVENT]
notification-force-close-chatter-box-session = Your chat session with [NAME] must close. [REASON]
notification-chat-system-message-tip = [MESSAGE]
notification-im-system-message-tip = [MESSAGE]
notification-im-across-parent-estates = Unable to send IM across parent estates.
notification-object-message = [NAME]: [MESSAGE]
notification-server-object-message = Message from [NAME]: [MSG]
notification-invite-ad-hoc = [NAME] is inviting you to a conference chat. Click Accept to join the chat or Decline to decline the invitation. Click mute to permanently block all messages this caller.
notification-im-toast = [MESSAGE]
notification-confirm-close-all = Are you sure you want to close all IMs?
notification-text-chat-is-muted-by-moderator = Your text chat has been muted by a moderator.
notification-chat-history-is-busy-alert = Chat history file is busy with previous operation. Please try again in a few minutes or choose chat with another person.
notification-preference-chat-clear-log = This will delete the logs of previous conversations, and any backups of that file.
notification-preference-chat-delete-transcripts = This will delete the transcripts for all previous conversations. The list of past conversations will not be affected. All files with the suffixes .txt and txt.backup in the folder [FOLDER] will be deleted.
notification-preference-chat-path-changed = Unable to move files. Restored previous path.
notification-anti-spam-blocked = AntiSpam: Blocked [SOURCE] for spamming a [QUEUE] ([COUNT]) times in [PERIOD] seconds.
notification-anti-spam-im-new-line-flood-blocked = AntiSpam: Blocked [SOURCE] for sending an instant message with more than [COUNT] lines.
notification-anti-spam-chat-new-line-flood-blocked = AntiSpam: Blocked [SOURCE] for sending a chat message with more than [COUNT] lines.
notification-snooze-duration-default = [DURATION]
notification-snooze-duration = Time in seconds to snooze group chat:
notification-snooze-duration-invalid-input = Please enter a valid number for the snooze duration!
notification-chat-history-is-missing = Chat transcript file is missing. Either there are no transcripts for this chat, or transcripts aren't being saved. You can enable saving transcripts under Preferences > Privacy > Logs & Transcripts

## Preferences (viewer-notification-catalogue-preferences). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-favorites-on-login = Note: When you turn on this option, anyone who uses this computer can see your list of favorite locations.
notification-cache-will-clear = Cache will be cleared after restarting the viewer.
notification-disable-javascript-breaks-search = If you disable Javascript, the search function will not work properly, and you will not be able to use it.
# Reworded: this viewer does not move the old cache (the reference's "moved
# ... will also clear the cache"); it just uses the new directory from then on.
notification-cache-will-be-moved = The cache will use the new location after restarting the viewer. Nothing is copied there; the old cache stays where it was.
notification-sound-cache-will-be-moved = Sound cache will be moved after restarting the viewer.
notification-change-connection-port = Port settings take effect after restarting the viewer.
# Reworded: raised for every restart-scoped preference, not only debug ones.
notification-change-deferred-debug-setting = This setting change will take effect after you restart the viewer.
notification-auto-fps-confirm-disable = Changing this setting will disable automatic adjustment and turn off 'Automatic settings'. Are you sure you want to continue?
notification-advanced-lighting-confirm = To turn on advanced lighting, we need to increase quality to level 4.
notification-shadows-confirm = To enable shadows, we need to increase quality to level 4.
notification-resolution-switch-fail = Failed to switch resolution to [RESX] by [RESY].
notification-spelling-dict-import-required = You must specify a file, a name, and a language.
notification-spelling-dict-is-secondary = The dictionary [DIC_NAME] does not appear to have an "aff" file; this means that it is a "secondary" dictionary. It can be used as an additional dictionary, but not as your Main dictionary. See https://wiki.secondlife.com/wiki/Adding_Spelling_Dictionaries
notification-spelling-dict-import-failed = Unable to copy [FROM_NAME] to [TO_NAME]
notification-display-set-to-safe = Display settings have been set to safe levels because you have specified the -safe option.
notification-display-set-to-recommended-gpu-change = Display settings have been set to recommended levels because your graphics card changed from '[LAST_GPU]' to '[THIS_GPU]'
notification-display-set-to-recommended-feature-change = Display settings have been set to recommended levels because of a change to the rendering subsystem.
notification-region-entry-access-blocked-adults-only-content = The region you're trying to visit contains [REGIONMATURITY] content, which is accessible to adults only.
notification-region-entry-access-blocked-change = The region you're trying to visit contains [REGIONMATURITY] content, but your current preferences are set to exclude [REGIONMATURITY] content. We can change your preferences, or you can cancel. After your preferences are changed, you may attempt to enter the region again.
notification-preferred-maturity-changed = You won't receive any more notifications that you're about to visit a region with [RATING] content. You may change your content preferences in the future by using Avatar > Preferences > General from the menu bar.
notification-maturity-change-error = We were unable to change your preferences to view [PREFERRED_MATURITY] content at this time. Your preferences have been reset to view [ACTUAL_MATURITY] content. You may attempt to change your preferences again by using Avatar > Preferences > General from the menu bar.
notification-confirm-restore-toybox = This action will restore your default buttons and toolbars. You cannot undo this action.
notification-confirm-clear-all-toybox = This action will return all buttons to the toolbox and your toolbars will be empty. You cannot undo this action.
notification-confirm-clear-browser-cache = Are you sure you want to delete your travel, web, and search history?
notification-confirm-clear-cache = Are you sure you want to clear your viewer cache? It will be emptied the next time you start the viewer.
notification-confirm-clear-inventory-cache = Are you sure you want to clear your inventory cache?
notification-confirm-clear-web-browser-cache = Are you sure you want to clear your web browser cache (Requires Restart)?
notification-confirm-clear-cookies = Are you sure you want to clear your cookies?
notification-confirm-clear-media-url-list = Are you sure you want to clear your list of saved URLs?
notification-wl-save-preset-alert = Do you wish to overwrite the saved preset?
notification-wl-no-edit-default = You cannot edit or delete a default preset.
notification-wl-missing-sky = This day cycle file references a missing sky file: [SKY].
notification-wl-region-apply-fail = Sorry, the settings couldn't be applied to the region. Reason: [FAIL_REASON]
notification-wl-local-texture-day-block = A Local texture is in use on track [TRACK], frame #[FRAMENO] ([FRAME]%) in field [FIELD]. Settings may not be saved using local textures.
notification-wl-local-texture-fixed-block = A local texture is in use in field [FIELD]. Settings may not be saved using local textures.
notification-env-cannot-delete-last-day-cycle-key = Unable to delete the last key in this day cycle because you cannot have an empty day cycle. You should modify the last remaining key instead of attempting to delete it and then to create a new one.
notification-day-cycle-too-many-keyframes = You cannot add any more keyframes to this day cycle. The maximum number of keyframes for day cycles of [SCOPE] scope is [MAX].
notification-env-update-rate = You may only update region environmental settings every [WAIT] seconds. Wait at least that long and then try again.
notification-pp-save-effect-alert = PostProcess Effect exists. Do you still wish overwrite it?
notification-preset-not-saved = Error saving preset [NAME].
notification-default-preset-not-saved = Can not overwrite default preset.
notification-preset-already-exists = '[NAME]' is in use. You may replace this preset or choose another name.
notification-preset-not-deleted = Error deleting preset [NAME].
notification-bottom-tray-button-can-not-be-shown = Selected button cannot be shown right now. The button will be shown when there is enough space for it.
notification-socks-bad-creds = Invalid SOCKS 5 username or password.
notification-proxy-invalid-http-host = Invalid HTTP proxy address or port "[HOST]:[PORT]".
notification-proxy-invalid-socks-host = Invalid SOCKS proxy address or port "[HOST]:[PORT]".
notification-change-proxy-settings = Proxy settings take effect after you restart the viewer.
notification-mode-change = Changing modes requires you to quit and restart. Change mode and quit?
notification-no-classifieds = Creation and editing of Classifieds is only available in Advanced mode. Would you like to quit and change modes? The mode selector can be found on the login screen.
notification-no-group-info = Creation and editing of Groups is only available in Advanced mode. Would you like to quit and change modes? The mode selector can be found on the login screen.
notification-no-place-info = Viewing place profile is only available in Advanced mode. Would you like to quit and change modes? The mode selector can be found on the login screen.
notification-no-picks = Creation and editing of Picks is only available in Advanced mode. Would you like to quit and change modes? The mode selector can be found on the login screen.
notification-no-world-map = Viewing of the world map is only available in Advanced mode. Would you like to quit and change modes? The mode selector can be found on the login screen.
notification-no-voice-call = Voice calls are only available in Advanced mode. Would you like to logout and change modes?
notification-no-avatar-share = Sharing is only available in Advanced mode. Would you like to logout and change modes?
notification-no-avatar-pay = Paying other residents is only available in Advanced mode. Would you like to logout and change modes?
notification-no-inventory = Viewing inventory is only available in Advanced mode. Would you like to logout and change modes?
notification-no-appearance = The appearance editor is only available in Advanced mode. Would you like to logout and change modes?
notification-no-search = Search is only available in Advanced mode. Would you like to logout and change modes?
notification-confirm-hide-ui = This action will hide all menu items and buttons. To get them back, click [SHORTCUT] again.
notification-confirm-clear-debug-search-url = Are you sure you want to clear the debug search url?
notification-confirm-pick-debug-search-url = Are you sure you want to pick the current search url as debug search url?
notification-firestorm-clear-settings-prompt = Resetting all settings may be helpful if you are experiencing problems; however, you will need to redo any customizations you have made to the default configuration. Are you sure you want to reset all settings?
notification-settings-will-clear = Settings will be cleared after restarting the viewer.
notification-debug-settings-warning = Warning! The use of the Debug Settings window is unsupported! Changing debug settings can severely impact your experience and might lead to loss of data, functionality or even access to the service. Please do not change any values without knowing exactly what you are doing.
notification-control-name-copied-to-clipboard = This debug setting's name has been copied to your clipboard. You can now paste it somewhere else to use it.
notification-sanity-check = The viewer has detected a possible issue with your settings: [SANITY_MESSAGE] Reason: [SANITY_COMMENT] Current setting: [CURRENT_VALUE]
notification-cache-empty = Your viewer cache is currently empty. Please be aware that you may experience slow framerates and inventory loading for a short time while new content downloads.
notification-preference-controls-defaults = Do you want to restore default values for controls?
notification-preference-quality-with-low-memory = Your system has [TOTAL_MEM]MB of memory, which might not be enough to run viewer at higher settings and might result in issues.
notification-fsbw-too-high = We strongly recommend that you not set the bandwidth above 1500 KBPS. This is unlikely to work well and will almost certainly not improve your performance.
notification-backup-finished = Your settings have been backed up.
notification-backup-path-empty = The backup path is empty. Please provide a location to back up and restore your settings first.
notification-backup-path-does-not-exist-or-create-failed = The backup path could not be found or created.
notification-backup-path-does-not-exist = The backup path could not be found.
notification-settings-confirm-backup = Are you sure you want to save a backup to this directory? [DIRECTORY] Any existing backups in that location will be overwritten!
notification-settings-restore-needs-logout = Settings restore requires a viewer restart. Do you want to restore your settings and quit the viewer now?
notification-restore-finished = Restore complete! Please restart your viewer now.
notification-confirm-restore-quick-prefs-defaults = This action will immediately restore your quick preferences to their default settings. You cannot undo this action.
notification-quick-prefs-duplicate-control = Setting has already been added. Please select a different one.
notification-mesh-max-concurrent-req-too-high = The value you set, [VALUE], for the number of concurrent requests to load mesh objects (debug setting [DEBUGNAME]) is higher than the maximum of [MAX]. It has been reset to the default of [DEFAULT].
notification-skin-defaults-change-settings = [MESSAGE]
notification-render-volume-lod-factor-warning = WARNING: The Level of Detail (LOD) Factor is set high For everyday use, LOD Factor in the range of 1-3 suffices. Consider replacing objects that look deformed at such values. LOD Factor >3: Adds to lag. Advised only for photography. LOD Factor >4: Use in special circumstances. Reverts after relog. LOD Factor >8: Has no real effect. May cause errors.
notification-override-vram-warning = WARNING: Overriding the VRAM detection may cause instability. Most users should leave this setting disabled and let the viewer and operating system determine the correct value. This setting is intended for cases where VRAM detection is reporting incorrect values. Use with caution, seek support advice in case of doubt.
notification-enable-hi-dpi = Enabling HiDPI support may have adverse effects and may impair performance.
notification-failed-to-find-settings = Could not load the settings for [NAME] from the database.
notification-failed-to-load-settings-apply = Unable to apply those settings to the environment.
notification-failed-to-build-settings-day = Unable to apply those settings to the environment.
notification-no-environment-settings = This Region does not support environmental settings.
notification-save-setting-as-default = [DESC] (new)
notification-save-setting-as = Save current environmental settings as:
notification-wl-import-fail = Unable to import legacy Windlight settings [NAME] from [FILE]. [REASONS]
notification-wl-parcel-apply-fail = Unable to set the environment for this parcel. Please enter or select a parcel that you have rights to modify.
notification-settings-unsupported = Settings are not supported on this region. Please move to a settings enabled region and retry your action.
notification-settings-confirm-loss = You are about to lose the changes you have made to this [TYPE] named "[NAME]". Are you sure you want to continue?
notification-settings-confirm-reset = You are about to remove all applied settings. Are you sure you want to continue?
notification-personal-settings-confirm-reset = You are about to remove all applied Personal lighting settings. Are you sure you want to continue?
notification-settings-make-no-trans = You are about to import non-transferable settings into this daycycle. Continuing will cause the settings you are editing to become non-transferable also. This change can not be undone. Are you sure you want to continue?
notification-no-edit-from-library = You may not edit settings directly from the libary. Please copy to your own inventory and try again.
notification-environment-apply-failed = We have encountered an issue with these settings. They can not be saved or applied at this time.
notification-track-load-failed = Unable to load the track into [TRACK].
notification-track-load-mismatch = Unable to load the track from [TRACK1] into [TRACK2].
notification-auto-adjust-hdr-sky = You are editing a non-HDR sky that has been automatically converted to HDR. To remove HDR and tone mapping, set Reflection Probe Ambiance to zero.
notification-enable-auto-fps-warning = You are about to enable AutoFPS. All unsaved graphics settings will be lost. Would you like to save them first?
notification-no-valid-env-setting-found = No valid environment setting selected. Please note that "Shared Environment" and "Day cycle based" cannot be selected!
notification-windlight-bulk-import-finished = Bulk import of Windlights has finished.
# The reference says this in a modal "please wait" dialog for the length of the
# run; a tip says it once and leaves the viewer usable.
notification-windlight-bulk-import-started = Importing [COUNT] Windlight presets…
# Not in the reference, which reports only that a bulk import finished and
# raises one modal WLImportFail per file that did not — a notification storm on
# a folder where nothing converts. This says the same thing once.
notification-windlight-bulk-import-summary = Bulk import of Windlights has finished: [FILED] imported, [FAILED] not. [REASONS]

## Friends & people (viewer-notification-catalogue-friends-people). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-grant-modify-rights = Granting modify rights to another resident allows them to change, delete or take ANY objects you may have in-world. Be VERY careful when handing out this permission. Do you want to grant modify rights for [NAME]?
notification-grant-modify-rights-multiple = Granting modify rights to another Resident allows them to change ANY objects you may have in-world. Be VERY careful when handing out this permission. Do you want to grant modify rights for the selected Residents?
notification-revoke-modify-rights = Do you want to revoke modify rights for [NAME]?
notification-revoke-modify-rights-multiple = Do you want to revoke modify rights for the selected Residents?
notification-mute-limit-reached = Unable to add new entry to block list because you reached the limit of [MUTE_LIMIT] entries.
notification-add-friend-with-message-default = Would you be my friend?
notification-add-friend-with-message = Friends can give permissions to track each other on the map and receive online status updates. Offer friendship to [NAME]?
notification-remove-multiple-from-friends = Are you sure you want to remove multiple friends from your Friends list?
notification-revoked-modify-rights = Your privilege to modify [NAME]'s objects has been revoked.
notification-mute-linden = Sorry, you cannot block a Linden.
notification-mute-by-name-failed = You already have blocked/muted this name.
notification-cant-offer-calling-card = Cannot offer a calling card at this time. Please try again in a moment.
notification-cant-offer-friendship = Cannot offer friendship at this time. Please try again in a moment.
notification-reject-friendship-requests-mode-set = Reject all incoming friendship requests mode is on. Incoming friendship requests from anyone will now be rejected with your configured autoresponse. You will not be notified because of that fact.
notification-friend-online-offline = [NAME] is [STATUS].
notification-add-self-friend = Although you're very nice, you can't add yourself as a friend.
notification-add-self-render-exceptions = You can't add yourself to the rendering exceptions list.
notification-offered-card = You have offered a calling card to [NAME].
notification-calling-card-accepted = Your calling card was accepted.
notification-calling-card-declined = Your calling card was declined.
notification-offer-friendship-no-message = [NAME_SLURL] is offering friendship. (By default, you will be able to see each other's online status.)
# The reference names the recipient with an agent SLURL; a notification body is
# plain text here, so [TO_NAME] is the resident's shown label.
notification-friendship-offered = You have offered friendship to [TO_NAME]
notification-friendship-accepted = [NAME] accepted your friendship offer.
notification-friendship-declined = [NAME] declined your friendship offer.
notification-friendship-accepted-by-me = Friendship offer accepted.
notification-friendship-declined-by-me = Friendship offer declined.
notification-auto-unmute-by-im = [NAME] was sent an instant message and has been automatically unblocked.
notification-auto-unmute-by-money = [NAME] was given money and has been automatically unblocked.
notification-auto-unmute-by-inventory = [NAME] was offered inventory and has been automatically unblocked.
notification-zoom-to-avatar-not-possible = Cannot zoom to this avatar, because it is out of reach.
notification-track-avatar-not-possible = Cannot track this avatar, because it is beyond radar range.
notification-radar-alert = [NAME] [MESSAGE]
notification-add-new-contact-set-default = New Contact Set
notification-add-new-contact-set = Create new contact set with the name:
notification-remove-contact-set = Are you sure you want to remove [SET_NAME]? You won't be able to restore it.
notification-remove-contact-from-set = Are you sure you want to remove [TARGET] from [SET_NAME]?
notification-remove-contacts-from-set = Are you sure you want to remove these [TARGET] avatars from [SET_NAME]?
notification-add-to-contact-set-single-success = [NAME] was added to [SET].
notification-add-to-contact-set-multiple-success = [COUNT] avatars were added to [SET].
notification-set-avatar-pseudonym = Enter an alias for [AVATAR]:
notification-set-avatar-pseudonym-multiple = Enter an alias for [COUNT] avatars:
notification-rename-contact-set-failure = Could not rename set '[SET]' to '[NEW_NAME]' because a set with the same name already exists or the new name is invalid.
notification-confirm-global-online-status-toggle = Are you sure you want to change your online status visibility for all friends at once? Due to server load, this mass change can take a while to become effective and may cause temporary issues for some friends seeing your online status.
notification-global-online-status-toggle = Due to server load, mass toggling online status visibility can take a while to become effective. Please be patient.

## Groups (viewer-notification-catalogue-groups). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-group-name-length-warning = A group name must be between [MIN_LEN] and [MAX_LEN] characters.
notification-unable-to-create-group = Unable to create group. [MESSAGE]
notification-panel-group-apply = [NEEDS_APPLY_MESSAGE] [WANT_APPLY_MESSAGE]
notification-must-specify-group-notice-subject = You must specify a subject to send a group notice.
notification-add-group-owner-warning = You are about to add group members to the role of [ROLE_NAME]. Members cannot be removed from that role. The members must resign from the role themselves. Are you sure you want to continue?
notification-assign-dangerous-action-warning = You are about to add the Ability '[ACTION_NAME]' to the Role '[ROLE_NAME]'. *WARNING* Any Member in a role with this ability can assign themselves -- and any other member -- to roles that have more powers than they currently have, potentially elevating themselves to near-Owner power. Be sure you know what you are doing before assigning this ability. Add this ability to '[ROLE_NAME]'?
notification-assign-dangerous-ability-warning = You are about to add the ability '[ACTION_NAME]' to the role '[ROLE_NAME]'. *WARNING* Any Member in a role with this ability can assign themselves -- and any other member -- all abilities, elevating themselves to near-Owner power. Add this ability to '[ROLE_NAME]'?
notification-assign-ban-ability-warning = You are about to add the Ability '[ACTION_NAME]' to the Role '[ROLE_NAME]'. *WARNING* Any Member in a Role with this Ability will also be granted the Abilities '[ACTION_NAME_2]' and '[ACTION_NAME_3]'
notification-remove-ban-ability-warning = You are removing the Ability '[ACTION_NAME]' to the Role '[ROLE_NAME]'. *WARNING* Removing this ability will NOT remove the Abilities '[ACTION_NAME_2]' and '[ACTION_NAME_3]'. If you no longer wish to have these abilities granted to this role, disable them immediately!
notification-eject-group-member-warning = You are about to eject [AVATAR_NAME] from the group.
notification-eject-group-members-warning = You are about to eject [COUNT] members from the group.
notification-ban-group-member-warning = You are about to ban [AVATAR_NAME] from the group.
notification-ban-group-members-warning = You are about to ban [COUNT] members from group.
notification-group-ban-user-on-banlist = Some residents have not been sent an invite due to being banned from the group.
notification-join-group-can-afford = Joining this group costs L$[COST]. Do you wish to proceed?
notification-join-group-no-cost = You are joining group [NAME]. Do you wish to proceed?
notification-join-group-cannot-afford = Joining this group costs L$[COST]. You do not have enough L$ to join this group.
notification-create-group-cost = Creating this group will cost L$[COST]. Groups need more than one member, or they are deleted forever. Please invite members within 48 hours.
notification-join-group-inaccessible = This group is not accessible to you.
notification-join-group-error = Error processing your group membership request.
notification-join-group-error-reason = Unable to join group: [reason]
notification-join-group-trial-user = Sorry, trial users can't join groups.
notification-join-group-max-groups = You cannot join '[group_name]': You are already a member of [group_count] groups, the maximum number allowed is [max_groups]
notification-join-group-closed-enrollment = You cannot join '[group_name]': The group no longer has open enrollment.
notification-join-group-insufficient-funds = Unable to transfer the required L$ [membership_fee] membership fee.
notification-select-proposal-to-view = Please select a proposal to view.
notification-select-history-item-to-view = Please select a history item to view.
notification-eject-avatar-from-group = You ejected [AVATAR_NAME] from group [GROUP_NAME].
notification-group-leave-confirm-member-no-fee = Leave the group '[GROUP]'? There is currently no fee to join this group again.
notification-owner-cannot-leave-group = Unable to leave group. You cannot leave the group because you are the last owner of the group. Please assign another member to the owner role first.
notification-group-depart-error = Unable to leave group.
notification-reject-all-group-invites-mode-set = Reject all incoming group invites mode is on. Incoming group invites from anyone will now be rejected automatically. You will not be notified because of that fact.
notification-joined-too-many-groups-member = You have reached your maximum number of groups. Please leave another group before joining this one, or decline the offer. [NAME] has invited you to join a group as a member.
notification-joined-too-many-groups = You have reached your maximum number of groups. Please leave some group before joining or creating a new one.
notification-group-limit-info = Residents with Basic memberships may join up to [MAX_BASIC] groups. Premium memberships allow up to [MAX_PREMIUM]. Learn more or upgrade
notification-group-limit-info-plus = Residents with Basic memberships may join up to [MAX_BASIC] groups. Premium memberships allow up to [MAX_PREMIUM]. Premium Plus memberships allow up to [MAX_PREMIUM_PLUS]. Learn more or upgrade
notification-set-group-mature = Does this group contain Moderate content?
notification-join-group = [MESSAGE]
notification-fs-set-title-region = Enter the exact name of a region to assign to the selected group title. The name will be verified before the assignment is saved.
notification-fs-set-title-region-not-found = The region '[REGION]' could not be found. Please check the name and try again.
notification-first-join-support-group2 = Welcome to the Phoenix/Firestorm Viewer Support Group! To make support easier, it is recommended to announce your viewer's version to the group. This information includes current viewer version, viewer skin, operating system and RLVa status. You can choose to display your viewer's version in front of any chat you send to the group. Our support members can give you more meaningful advice right away if they know the viewer version you are on. You can enable and disable this function at any time using the checkbox in the group chat floater. Do you want to enable the automatic viewer version display?
notification-cant-fetch-inventory-for-group-notice = Unable to fetch inventory details for the group notice.
notification-cant-send-group-notice-not-permitted = Unable to send group notice -- not permitted.
notification-cant-send-group-notice-cant-construct-inventory = Unable to send group notice -- could not construct inventory.
notification-cant-parce-inventory-in-notice = Unable to parse inventory in notice.

## Land & parcel (viewer-notification-catalogue-land-parcel). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-land-buy-pass = For L$[COST] you can enter this land ('[PARCEL_NAME]') for [TIME] hours. Buy a pass?
notification-sale-price-restriction = Sale price must be set to more than L$0 if selling to anyone. Please select an individual to sell to if selling for L$0.
notification-confirm-land-sale-change = The selected [LAND_SIZE] m² land is being set for sale. Your selling price will be L$[SALE_PRICE] and will be authorized for sale to [NAME].
notification-confirm-land-sale-to-anyone-change = ATTENTION: Clicking 'Sell to anyone' makes your land available to the entire [CURRENT_GRID] community, even those not in this region. The selected [LAND_SIZE] m² land is being set for sale. Your selling price will be L$[SALE_PRICE] and will be authorized for sale to [NAME].
notification-must-be-in-parcel = You must be standing inside the land parcel to set its landing point.
notification-go-to-auction-page = Go to the [CURRENT_GRID] web page to see auction details or make a bid?
notification-parcel-no-terraforming = You are not allowed to terraform parcel [PARCEL].
notification-freeze-avatar = Freeze this avatar? He or she will temporarily be unable to move, chat, or interact with the world.
notification-freeze-avatar-fullname = Freeze [AVATAR_NAME]? He or she will temporarily be unable to move, chat, or interact with the world.
notification-freeze-avatar-multiple = Freeze the following avatars? [RESIDENTS] They will temporarily be unable to move, chat, or interact with the world.
notification-eject-avatar-fullname = Eject [AVATAR_NAME] from your land?
notification-eject-avatar-no-ban = Eject this avatar from your land?
notification-eject-avatar-fullname-no-ban = Eject [AVATAR_NAME] from your land?
notification-eject-avatar-multiple = Eject the following avatars from your land? [RESIDENTS]
notification-eject-avatar-multiple-no-ban = Eject the following avatars from your land? [RESIDENTS]
notification-cannot-set-land-owner-nothing-selected = Unable to set land owner: No parcel selected.
notification-cannot-set-land-owner-multiple-regions = Unable to force land ownership because selection spans multiple regions. Please select a smaller area and try again.
notification-force-owner-auction-warning = This parcel is up for auction. Forcing ownership will cancel the auction and potentially make some residents unhappy if bidding has begun. Force ownership?
notification-cannot-contentify-nothing-selected = Unable to contentify: No parcel selected.
notification-cannot-contentify-no-region = Unable to contentify: No region selected.
notification-cannot-release-land-nothing-selected = Unable to abandon land: No parcel selected.
notification-cannot-release-land-no-region = Unable to abandon land: Cannot find region.
notification-cannot-buy-land-nothing-selected = Unable to buy land: No parcel selected.
notification-cannot-buy-land-no-region = Unable to buy land: Cannot find the region this land is in.
notification-cannot-close-floater-buy-land = You cannot close the Buy Land window until the viewer estimates the price of this transaction.
notification-cannot-deed-land-nothing-selected = Unable to deed land: No parcel selected.
notification-cannot-deed-land-no-group = Unable to deed land: No Group selected.
notification-cannot-deed-land-no-region = Unable to deed land: Cannot find the region this land is in.
notification-cannot-deed-land-multiple-selected = Unable to deed land: Multiple parcels selected. Try selecting a single parcel.
notification-cannot-deed-land-waiting-for-server = Unable to deed land: Waiting for server to report ownership. Please try again.
notification-cannot-deed-land-no-transfer = Unable to deed land: The region [REGION] does not allow transfer of land.
notification-cannot-release-land-waiting-for-server = Unable to abandon land: Waiting for server to update parcel information. Try again in a few seconds.
notification-cannot-release-land-selected = Unable to abandon land: You do not own all the parcels selected. Please select a single parcel.
notification-cannot-release-land-dont-own = Unable to abandon land: You do not have permission to release this parcel. Parcels you own appear in green.
notification-cannot-release-land-region-not-found = Unable to abandon land: Cannot find the region this land is in.
notification-cannot-release-land-no-transfer = Unable to abandon land: The region [REGION] does not allow transfer of land.
notification-cannot-release-land-partial-selection = Unable to abandon land: You must select an entire parcel to release it. Select an entire parcel, or divide your parcel first.
notification-release-land-warning = You are about to release [AREA] m² of land. Releasing this parcel will remove it from your land holdings, but will not grant any L$. Release this land?
notification-cannot-divide-land-nothing-selected = Unable to divide land: No parcels selected.
notification-cannot-divide-land-partial-selection = Unable to divide land: You have an entire parcel selected. Try selecting a part of the parcel.
notification-land-divide-warning = Dividing this land will split this parcel into two and each parcel can have its own settings. Some settings will be reset to defaults after the operation. Divide land?
notification-cannot-divide-land-no-region = Unable to divide land: Cannot find the region this land is in.
notification-cannot-join-land-no-region = Unable to join land: Cannot find the region this land is in.
notification-cannot-join-land-nothing-selected = Unable to join land: No parcels selected.
notification-cannot-join-land-entire-parcel-selected = Unable to join land: You only have one parcel selected. Select land across both parcels.
notification-cannot-join-land-selection = Unable to join land: You must select more than one parcel. Select land across both parcels.
notification-join-land-warning = Joining this land will create one large parcel out of all parcels intersecting the selected rectangle. You will need to reset the name and options of the new parcel. Join land?
notification-only-officer-can-buy-land = Unable to buy land for the group: You do not have permission to buy land for your active group.
notification-cant-buy-land-across-multiple-regions = Unable to buy land because selection spans multiple regions. Please select a smaller area and try again.
notification-deed-land-to-group = By deeding this parcel, the group will be required to have and maintain sufficient land use credits. The purchase price of the land is not refunded to the owner. If a deeded parcel is sold, the sale price will be divided evenly among group members. Deed this [AREA] m² of land to the group '[GROUP_NAME]'?
notification-deed-land-to-group-with-contribution = By deeding this parcel, the group will be required to have and maintain sufficient land use credits. The deed will include a simultaneous land contribution to the group from '[NAME]'. The purchase price of the land is not refunded to the owner. If a deeded parcel is sold, the sale price will be divided evenly among group members. Deed this [AREA] m² of land to the group '[GROUP_NAME]'?
notification-cannot-start-auction-already-for-sale = You cannot start an auction on a parcel which is already set for sale. Disable the land sale if you are sure you want to start an auction.
notification-land-claim-access-blocked-adults-only-content = Only adults can claim this land.
notification-land-claim-access-blocked-notify = The land you're trying to claim contains [REGIONMATURITY] content, but your current preferences are set to exclude [REGIONMATURITY] content.
notification-land-claim-access-blocked-notify-adults-only = The land you're trying to claim contains [REGIONMATURITY] content, which is accessible to adults only.
notification-land-claim-access-blocked-change = The land you're trying to claim contains [REGIONMATURITY] content, but your current preferences are set to exclude [REGIONMATURITY] content. We can change your preferences, then you can try claiming the land again.
notification-land-buy-access-blocked-adults-only-content = Only adults can buy this land.
notification-land-buy-access-blocked-notify = The land you're trying to buy contains [REGIONMATURITY] content, but your current preferences are set to exclude [REGIONMATURITY] content.
notification-land-buy-access-blocked-notify-adults-only = The land you're trying to buy contains [REGIONMATURITY] content, which is accessible to adults only.
notification-land-buy-access-blocked-change = The land you're trying to buy contains [REGIONMATURITY] content, but your current preferences are set to exclude [REGIONMATURITY] content. We can change your preferences, then you can try buying the land again.
notification-cant-select-land-from-multiple-regions = Selected land is not all in the same region. Try selecting a smaller piece of land.
notification-transfer-objects-highlighted = All objects on this parcel that will transfer to the purchaser of this parcel are now highlighted. * Trees and grasses that will transfer are not highlighted.
notification-not-safe = This land has damage enabled. You can be hurt here. If you die, you will be teleported to your home location.
notification-no-fly = This area has flying disabled. You cannot fly here.
notification-push-restricted = This area does not allow pushing. You can't push others here unless you own the land.
notification-no-voice = This area has voice chat disabled. You will not be able to use voice chat here.
notification-no-build = This area has building disabled. You can't build or rez objects here.
notification-see-avatars = This parcel hides avatars and text chat from another parcel. You can't see other residents outside the parcel, and those outside are not able to see you. Regular text chat on channel 0 is also blocked.
notification-claim-public-land = You can only claim public land that is in the same region as you.
notification-must-get-age-parcel = You must be age 18 or over to enter this parcel.
notification-cannot-enter-parcel-not-a-group-member = Only members of a certain group can visit this area.
notification-cannot-enter-parcel-banned = Cannot enter parcel, you have been banned.
notification-cannot-enter-parcel-not-on-access-list = Cannot enter parcel, you are not on the access list.
notification-deed-to-group-fail = Deed to group failed.
notification-release-land-throttled = The parcel [PARCEL_NAME] can not be abandoned at this time.
notification-released-land-with-reclaim = The [AREA] m² parcel '[PARCEL_NAME]' has been released. You will have [RECLAIM_PERIOD] hours to reclaim for L$0 before it is set for sale to anyone.
notification-released-land-no-reclaim = The [AREA] m² parcel '[PARCEL_NAME]' has been released. It is now available for purchase by anyone.
notification-update-viewer-buy-parcel = You need to update your viewer to buy this parcel.
notification-cant-buy-parcel-not-for-sale = Unable to buy, this parcel is not for sale.
notification-cant-buy-sale-price-or-land-area-changed = Unable to buy, the sale price or land area has changed.
notification-cant-buy-parcel-not-authorized = You are not the authorized buyer for this parcel.
notification-cant-buy-parcel-awaiting-purchase-auth = You cannot purchase this parcel because it is already awaiting purchase aut
notification-selected-multiple-owned-land = You selected land with different owners. Please select a smaller area and try again.
notification-cant-join-too-few-leased-parcels = Not enough leased parcels in selection to join.
notification-cant-divide-land-multiple-parcels-selected = Can't divide land. There is more than one parcel selected. Try selecting a smaller piece of land.
notification-cant-divide-land-cant-find-parcel = Can't divide land. Can't find the parcel. Please report with Help -> Report Problem...
notification-cant-divide-land-whole-parcel-selected = Can't divide land. Whole parcel is selected. Try selecting a smaller piece of land.
notification-land-has-been-divided = Land has been divided.
notification-pass-purchased = You purchased a pass.
notification-land-pass-expire-soon = Your pass to this land is about to expire.
notification-cant-deed-group-land = Cannot deed group-owned land.
notification-cant-buy-pass-try-again = Unable to buy pass right now. Try again later.

## Media & sound (viewer-notification-catalogue-media-sound). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-multiple-faces-selected = Multiple faces are currently selected. If you continue this action, separate instances of media will be set on multiple faces of the object. To place the media on only one face, choose Select Face and click on the desired face of that object then click 'Add'.
notification-delete-media = You have selected to delete the media associated with this face. Are you sure you want to continue?
notification-cannot-upload-sound-file = Could not open uploaded sound file for reading: [FILE]
notification-sound-file-not-riff = File does not appear to be a RIFF WAVE file: [FILE]
notification-sound-file-not-pcm = File does not appear to be a PCM WAVE audio file: [FILE]
notification-sound-file-invalid-channel-count = File has invalid number of channels (must be mono or stereo): [FILE]
notification-sound-file-invalid-sample-rate = File does not appear to be a supported sample rate (must be 44.1k): [FILE]
notification-sound-file-invalid-word-size = File does not appear to be a supported word size (must be 8 or 16 bit): [FILE]
notification-sound-file-invalid-header = Could not find 'data' chunk in WAV header: [FILE]
notification-sound-file-invalid-chunk-size = Wrong chunk size in WAV file: [FILE]
notification-sound-file-invalid-too-long = Audio file is too long ([MAX_LENGTH] second maximum): [FILE]
notification-cannot-open-temporary-sound-file = Couldn't open temporary compressed sound file for writing: [FILE]
notification-unknown-vorbis-encode-failure = Unknown Vorbis encode failure on: [FILE]
notification-parcel-can-play-media = This location provides streaming media, which may require more of your network bandwidth. Play streaming media when available? (You can change this option later under Preferences > Sound & Media.)
notification-parcel-playing-media = This location plays media: [URL] Would you like to play it?
notification-enable-media-filter = Playing media or music can expose your identity to sites outside [CURRENT_GRID]. You can enable a filter that will allow you to select which sites will receive media requests, and give you better control over your privacy. Enable the media filter? (You can change this option later under Preferences > Sound & Media.)
notification-media-alert = This parcel provides media from: Domain: [MEDIADOMAIN] URL: [MEDIAURL]
notification-media-alert2 = Do you want to remember your choice and [LCONDITION] allow media from this source? Domain: [MEDIADOMAIN] URL: [MEDIAURL]
notification-media-alert-single = This parcel provides media from: Domain: [MEDIADOMAIN] URL: [MEDIAURL]
notification-audio-alert = This parcel provides music from: Domain: [AUDIODOMAIN] URL: [AUDIOURL]
notification-audio-alert2 = Do you want to remember your choice and [LCONDITION] allow music from this source? Domain: [AUDIODOMAIN] URL: [AUDIOURL]
notification-audio-alert-single = Do you want to remember your choice and [LCONDITION] allow music from this source? Domain: [AUDIODOMAIN] URL: [AUDIOURL]
notification-no-quick-time = Apple's QuickTime software does not appear to be installed on your system. If you want to view streaming media on parcels that support it you should go to the QuickTime site and install the QuickTime Player.
notification-no-plugin = No Media Plugin was found to handle the "[MIME_TYPE]" mime type. Media of this type will be unavailable.
notification-media-plugin-failed = The following Media Plugin has failed: [PLUGIN] Please re-install the plugin or contact the vendor if you continue to experience problems.
notification-object-media-failure = Server Error: Media update or get failed. '[ERROR]'
notification-stream-list-export-success = Successfully exported stream list to XML to [FILENAME].
notification-stream-list-import-success = Successfully imported stream list from XML.
notification-stream-metadata = ♫ Now Playing: [TITLE] [ARTIST] ♫
notification-stream-metadata-no-artist = ♫ Now Playing: [TITLE] ♫
notification-add-to-media-list = Enter a domain name to be added to the [LIST]:

## Money & economy (viewer-notification-catalogue-money-economy). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-error-cannot-afford-upload = You need L$[COST] to upload this item.
notification-could-not-buy-currency = [TITLE] [MESSAGE]
notification-could-not-buy-currency-os = [TITLE] [MESSAGE]
notification-prompt-go-to-currency-page = [EXTRA] Go to [_URL] for information on purchasing L$?
notification-not-enough-currency = [NAME] L$ [PRICE] You do not have enough L$ to do that.
notification-buy-one-object-only = Unable to buy more than one object at a time. Please select only one object and try again.
notification-publish-classified = Remember: Classified ad fees are non-refundable. Publish this classified now for L$[AMOUNT]?
notification-buy-object-one-owner = Cannot buy objects from different owners at the same time. Please select only one object and try again.
notification-buy-contents-one-only = Unable to buy the contents of more than one object at a time. Please select only one object and try again.
notification-buy-contents-one-owner = Cannot buy objects from different owners at the same time. Please select only one object and try again.
notification-buy-original = Buy original object from [OWNER] for L$[PRICE]? You will become the owner of this object. You will be able to: Modify: [MODIFYPERM] Copy: [COPYPERM] Resell or Give Away: [RESELLPERM]
notification-buy-original-no-owner = Buy original object for L$[PRICE]? You will become the owner of this object. You will be able to: Modify: [MODIFYPERM] Copy: [COPYPERM] Resell or Give Away: [RESELLPERM]
notification-buy-copy = Buy a copy from [OWNER] for L$[PRICE]? The object will be copied to your inventory. You will be able to: Modify: [MODIFYPERM] Copy: [COPYPERM] Resell or Give Away: [RESELLPERM]
notification-buy-copy-no-owner = Buy a copy for L$[PRICE]? The object will be copied to your inventory. You will be able to: Modify: [MODIFYPERM] Copy: [COPYPERM] Resell or Give Away: [RESELLPERM]
notification-buy-contents = Buy contents from [OWNER] for L$[PRICE]? They will be copied to your inventory.
notification-buy-contents-no-owner = Buy contents for L$[PRICE]? They will be copied to your inventory.
notification-confirm-purchase = This transaction will: [ACTION] Are you sure you want to proceed with this purchase?
notification-confirm-purchase-password = This transaction will: [ACTION] Are you sure you want to proceed with this purchase? Please re-enter your password and click OK.
notification-pay-confirmation = Confirm that you want to pay L$[AMOUNT] to [TARGET].
notification-pay-object-failed = Payment failed: object was not found.
notification-payment-blocked-button-mismatch = Payment stopped: the price paid does not match any of the pay buttons set for this object.
notification-do-not-disturb-mode-pay = You have turned on Unavailable mode. You will not receive any items offered in exchange for this payment. Would you like to turn off Unavailable mode before completing this transaction?
notification-cannot-purchase-an-attachment = You cannot buy an object while it is attached.
notification-cannot-enter-parcel-no-payment-info-on-file = You must have payment information on file to visit this area. Do you want to go to the [CURRENT_GRID] website and set this up? [_URL]
notification-upload-payment = You paid L$[AMOUNT] to upload.
notification-unable-to-buy-while-downloading = Unable to buy while downloading object data. Please try again.
notification-cannot-buy-objects-from-different-owners = You can only buy objects from one owner at a time. Please select a single object.
notification-object-not-for-sale = This object is not for sale.
notification-payment-received = [MESSAGE]
notification-payment-sent = [MESSAGE]
notification-payment-failure = [MESSAGE]
payment-you-paid = You paid { $name } { $amount } { $reason }.
payment-you-paid-gift = You paid { $name } { $amount }: { $reason }
payment-you-paid-no-info = You paid { $amount }.
payment-you-paid-no-reason = You paid { $name } { $amount }.
payment-you-paid-no-name = You paid { $amount } { $reason }.
payment-you-failed = You failed to pay { $name } { $amount } { $reason }.
payment-you-failed-gift = You failed to pay { $name } { $amount }: { $reason }
payment-you-failed-no-info = You failed to pay { $amount }.
payment-you-failed-no-reason = You failed to pay { $name } { $amount }.
payment-you-failed-no-name = You failed to pay { $amount } { $reason }.
payment-paid-you = { $name } paid you { $amount } { $reason }.
payment-paid-you-gift = { $name } paid you { $amount }: { $reason }
payment-paid-you-no-reason = { $name } paid you { $amount }.
payment-reason-for-item = for { $item }
payment-reason-land = for a parcel of land
payment-reason-land-pass = for a land access pass
payment-reason-group-land-deed = for deeding land
payment-reason-group-create = to create a group
payment-reason-group-join = to join a group
payment-reason-upload = to upload
payment-reason-classified = to publish a classified ad
notification-buy-linden-dollar-success = Thank you for your payment! Your L$ balance will be updated when processing completes. If processing takes more than 20 mins, your transaction may be canceled. In that case, the purchase amount will be credited to your US$ balance. The status of your payment can be checked on your Transaction History page on your Dashboard
notification-not-enough-money-for-bulk-upload = Your current balance of L$[BALANCE] is not enough to upload [COUNT] items at a total cost of L$[COST].
notification-upload-cost-confirmation = This upload will cost L$[PRICE], do you wish to continue with the upload?
notification-no-privs-to-buy-object = Your access privileges don't allow you to buy objects here.
notification-claim-object-failed-no-money = Claim object failed because you don't have enough L$.
notification-buy-object-failed-no-money = Buy object failed because you don't have enough L$.
notification-buy-inventory-failed-no-money = Buy inventory failed because you do not have enough L$
notification-buy-pass-failed-no-money = You don't have enough L$ to buy a pass to this land.
notification-add-primitive-failure = Insufficient funds to create primitve.
notification-rez-object-failure = Insufficient funds to create object.
notification-cant-transfter-money-region-disabled = Money transfers to objects are currently disabled in this region.
notification-dropped-money-transfer-request = Unable to make payment due to system load.
notification-cant-pay-no-agent = Could not figure out who to pay.
notification-cant-donate-to-public-objects = You cannot give L$ to public objects.
notification-user-balance-or-land-usage-error = An internal error prevented us from properly updating your viewer. The L$ balance or parcel holdings displayed in your viewer may not reflect your actual balance on the servers.
notification-add-payment-method = On the following page, choose a L$ amount and click a place Order button. You will be able to add a payment method at checkout.
notification-currency-uri-override-received = This region has elected to specify a third-party currency portal. Please note that currency purchases made through Firestorm Viewer are transactions between you (the user) and the provider(s) or seller(s) of the currency. Neither Firestorm Viewer, the Phoenix Firestorm Viewer Project Inc., nor its team shall be liable for any cost or damage arising either directly or indirectly from any such transaction. If you do not agree to these terms of use, then no financial transactions should be conducted using this viewer.

## Landmarks & navigation (viewer-notification-catalogue-landmarks-navigation). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-prompt-go-to-events-page = Go to the [CURRENT_GRID] events web page?
notification-landmark-already-exists = You already have a landmark for this location.
notification-landmark-location-unknown = Viewer wasn't able to get region's location. Region might be temporarily unavailable or was removed.
notification-cannot-create-landmark-not-owner = You cannot create a landmark here because the owner of the land does not allow it.
notification-create-landmark-folder = Choose a name for the folder:
notification-search-filtered-on-short-words = Your search query was modified and the words that were too short were removed. Searched for: [FINALQUERY]
notification-search-filtered-on-short-words-empty = Your search terms were too short so no search was performed.
notification-rename-landmark-default = [NAME]
notification-rename-landmark = Choose a new name for [NAME]
notification-set-classified-mature = Does this classified contain Moderate content?
notification-set-pick-location = Note: You have updated the location of this pick but the other details will retain their original values.
notification-copy-slurl = The following SLurl has been copied to your clipboard: [SLURL] Link to this from a web page to give others easy access to this location, or try it out yourself by pasting it into the address bar of any web browser.
notification-landmark-missing = Landmark is missing from the database.
notification-unable-to-load-landmark = Unable to load the landmark. Please try again.
notification-search-word-banned = Some terms in your search query were excluded due to content restrictions as clarified in the Community Standards.
notification-no-content-to-search = Please select at least one type of content to search (General, Moderate, or Adult).
notification-event-notification = Event Notification: [NAME] [DATE]
notification-land-search-blocked = Land Search Blocked. You have performed too many land searches too quickly. Please try again in a minute.
notification-region-disallows-classifieds = Region does not allow classified advertisements.
notification-cant-create-landmark-for-event = Unable to create landmark for event.
notification-cant-create-landmark = Cannot create landmark.
notification-region-tracker-add-default = [LABEL]
notification-region-tracker-add = What label would you like to use for the region "[REGION]"?

## Inventory (viewer-notification-catalogue-inventory). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-delete-notecard = Are you sure you want to delete this notecard?
notification-gesture-save-failed-too-many-steps = Gesture save failed. This gesture has too many steps. Try removing some steps, then save again.
notification-gesture-save-failed-try-again = Gesture save failed. Please try again in a minute.
notification-gesture-save-failed-object-not-found = Could not save gesture because the object or the associated object inventory could not be found. The object may be out of range or may have been deleted.
notification-gesture-save-failed-reason = There was a problem saving a gesture due to the following reason: [REASON]. Please try resaving the gesture later.
notification-save-notecard-fail-object-not-found = Could not save notecard because the object or the associated object inventory could not be found. The object may be out of range or may have been deleted.
notification-save-notecard-fail-reason = There was a problem saving a notecard due to the following reason: [REASON]. Please try re-saving the notecard later.
notification-cannot-copy-warning = You do not have permission to copy the following items: [ITEMS] and will lose it from your inventory if you give it away. Do you really want to offer these items?
notification-cannot-give-item = Unable to give inventory item.
notification-transaction-cancelled = Transaction canceled.
notification-too-many-items = Cannot give more than 42 items in a single inventory transfer.
notification-no-items = You do not have permission to transfer the selected items.
notification-cannot-copy-count-items = You do not have permission to copy [COUNT] of the selected items. You will lose these items from your inventory. Do you really want to give these items?
notification-cannot-give-category = You do not have permission to transfer the selected folder.
notification-no-inventory-host = The inventory system is currently unavailable.
notification-confirm-notecard-save = This notecard needs to be saved before the item can be copied or viewed. Save notecard?
notification-confirm-item-copy = Copy this item to your inventory?
notification-inventory-unusable = There was a problem loading your inventory. First, try logging out and logging in again. If you see this message again, contact Support to correct the problem.
notification-rename-gesture-default = [NAME]
notification-rename-gesture = New gesture name:
notification-rename-item-default = [NAME]
notification-rename-item = Choose a new name for: [NAME]
notification-confirm-item-delete-has-links = At least one of the items you have selected has link items that point to it. If you delete this item, its links will permanently stop working. It is strongly advised to delete the links first. Are you sure you want to delete these items?
notification-unable-to-load-notecard-asset = Unable to load notecard's asset at this time.
notification-not-allowed-to-view-notecard = Insufficient permissions to view notecard associated with asset ID requested.
notification-missing-notecard-asset-id = Asset ID for notecard is missing from database.
notification-apply-inventory-to-object = You are applying 'no copy' inventory item. This item will be moved to object's inventory, not copied. Move the inventory item?
notification-move-inventory-from-object = You have selected 'no copy' inventory items. These items will be moved to your inventory, not copied. Move the inventory item(s)?
notification-move-inventory-from-scripted-object = You have selected 'no copy' inventory items. These items will be moved to your inventory, not copied. Because this object is scripted, moving these items to your inventory may cause the script to malfunction. Move the inventory item(s)?
notification-open-object-cannot-copy = There are no items in this object that you are allowed to copy.
notification-delete-items = [QUESTION]
notification-delete-filtered-items = Your inventory is currently filtered and not all of the items you're about to delete are currently visible. Are you sure you want to delete them?
notification-delete-worn-items = Some item(s) you wish to delete are being worn on your avatar. Remove these items from your avatar?
notification-delete-thumbnail = Delete the image for this item? There is no undo.
notification-thumbnail-dimensions-limit = Only square images from 64 to 256 pixels per side are allowed.
notification-thumbnail-insufficient-permissions = Only copy and transfer free images can be assigned as thumbnails.
notification-thumbnail-selection-too-large = You can only modify up to 50 thumbnails at a time.
notification-cant-link-notecard = You must save the notecard before creating a link to it.
notification-cant-link-material = You must save the material before creating a link to it.
notification-confirm-delete-protected-category = The folder '[FOLDERNAME]' is a system folder. Deleting system folders can cause instability. Are you sure you want to delete it?
notification-purge-selected-items = [COUNT] item(s) will be permanently deleted. Are you sure you want to permanently delete selected item(s) from your Trash?
notification-trash-is-full = Your trash is overflowing. This may cause problems logging in.
notification-inventory-limit-reached-ais = Your inventory is experiencing issues. Please contact support of your grid.
notification-inventory-limit-reached-ais-alert = Your inventory is experiencing issues. Please contact support of your grid.
notification-confirm-empty-lost-and-found = Are you sure you want to permanently delete the contents of your Lost And Found?
notification-confirm-replace-link = You're about to replace '[TYPE]' body part link with the item which doesn't match the type. Are you sure you want to proceed?
notification-gesture-missing = Gesture [NAME] is missing from the database.
notification-unable-to-load-gesture = Unable to load gesture [NAME].
notification-notecard-missing = Notecard is missing from the database.
notification-notecard-no-permissions = You do not have permission to view this notecard.
notification-transfer-inventory-across-parent-estates = Unable to transfer inventory across parent estates.
notification-unable-to-load-notecard = Unable to load the notecard. Please try again.
notification-incomplete-inventory = Some of the contents are you trying to share cannot be given/transferred just yet. Please try offering these items again in a bit.
notification-incomplete-inventory-item = The item you are accessing is not yet locally available. Please try again in a minute.
notification-cannot-modify-protected-categories = You cannot modify protected categories.
notification-cannot-remove-protected-categories = You cannot remove protected categories.
notification-copy-failed = You do not have permission to copy this.
notification-inventory-accepted = [NAME] received your inventory offer.
notification-inventory-declined = [NAME] declined your inventory offer.
notification-own-object-give-item = Your object named [OBJECTFROMNAME] has given you this [OBJECTTYPE]: [ITEM_SLURL]
notification-user-give-item-legacy = [NAME_SLURL] has given you this [OBJECTTYPE]: [ITEM_SLURL] Do you want to keep it? "Mute" will block all future offers or messages from [NAME_SLURL].
notification-bulk-upload-no-compatible-files = Selected files can not be bulk-uploaded.
notification-bulk-upload-incompatible-files = Some of the selected files can not be bulk-uploaded.
notification-share-notification = Select residents to share with.
notification-share-items-confirmation = Are you sure you want to share the following items: [ITEMS] With the following residents: [RESIDENTS]
notification-share-folder-confirmation = Only one folder at a time can be shared. Are you sure you want to share the following items: [ITEMS] With the following Residents: [RESIDENTS]
notification-items-shared = Items successfully shared.
notification-cannot-upload-texture = Unable to upload texture: '[NAME]' [REASON]
notification-no-perm-to-copy-inventory = Not permitted to copy that inventory.
notification-unable-to-upload-asset = Unable to upload asset.
notification-cant-create-requested-inv = Cannot create requested inventory.
notification-cant-create-requested-inv-folder = Cannot create requested inventory folder.
notification-cant-create-inventory = Cannot create that inventory.
notification-inventory-not-for-sale = Inventory is not for sale.
notification-cant-find-inv-item = Unable to find inventory item.
notification-inventory-validation-failed = Corruption has been found in your inventory. Please contact [HELP] with the following list of issues. They can use http://opensimulator.org/wiki/inventory to fix the issues. [ERRORS]
notification-create-subfolder-default = [DESC]
notification-create-subfolder = Name the new folder:
notification-same-folder-required = Selected items must be in the same folder.
notification-clear-inventory-thumbnails-warning = You are about to remove thumbnail images from the inventory items in the list. This change cannot be undone. Would you like to proceed?
notification-write-inventory-thumbnails-warning = You are about to overwrite thumbnail images for some or all of the inventory items in the list. This change cannot be undone. Would you like to proceed?
notification-cant-create-inventory-name = Cannot create inventory item: [NAME]
notification-ungroup-folder = Ungroup the folder "[FOLDER_NAME]"?

## Scripts (viewer-notification-catalogue-scripts). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-script-cannot-undo = Could not undo all changes in your version of the script. Would you like to load the server's last saved version? (**Warning** This operation cannot be undone.)
notification-save-script-fail-object-not-found = Could not save the script because the object it is in could not be found. The object may be out of range or may have been deleted.
notification-could-not-start-stop-script = Could not start or stop the script because the object it is on could not be found. The object may be out of range or may have been deleted.
notification-cannot-recompile-select-objects-no-scripts = Not able to perform 'recompilation'. Select an object with a script.
notification-cannot-recompile-select-objects-no-permission = Not able to perform 'recompilation'. Select objects with scripts that you have permission to modify.
notification-cannot-reset-select-objects-no-scripts = Not able to perform 'reset'. Select objects with scripts.
notification-cannotdelete-select-objects-no-scripts = Not able to perform 'remove'. Select objects with scripts.
notification-cannot-reset-select-objects-no-permission = Not able to perform 'reset'. Select objects with scripts that you have permission to modify.
notification-cannot-open-script-object-no-mod = Unable to open script in object without modify permissions.
notification-cannot-set-running-select-objects-no-scripts = Not able to set any scripts to 'running'. Select objects with scripts.
notification-cannot-set-running-not-select-objects-no-scripts = Unable to set any scripts to 'not running'. Select objects with scripts.
notification-debit-permission-details = Granting this request gives a script ongoing permission to take Linden dollars (L$) from your account. To revoke this permission, the object owner must delete the object or reset the scripts in the object.
notification-script-missing = Script is missing from the database.
notification-script-no-permissions = Insufficient permissions to view the script.
notification-unable-to-load-script = Unable to load the script. Please try again.
notification-scripts-stopped = An administrator has temporarily stopped scripts in this region.
notification-scripts-not-running = This region is not running any scripts.
notification-no-outside-scripts = This land has outside scripts disabled. No scripts will work here except those belonging to the land owner.
notification-particle-script-find-folder-failed = Could not find a folder for the new script in inventory.
notification-particle-script-creation-failed = Could not create new script for this particle system.
notification-particle-script-not-found = Could not find the newly created script for this particle system.
notification-particle-script-create-temp-file-failed = Could not create temporary file for script upload.
notification-particle-script-injected = Particle script was injected successfully.
notification-particle-script-caps-failed = Failed to inject script into object. Request for capabilities returned an empty address.
notification-particle-script-copied-to-clipboard = The LSL script to create this particle system has been copied to your clipboard. You can now paste it into a new script to use it.
notification-default-label-missing = The behavior for switch() statements without a default case was previously incorrect and has been fixed. See FIRE-17710 for details.
notification-confirm-script-modify = Are you sure you want to modify scripts in selected objects?
notification-unable-add-script = Unable to add script!
notification-lsl-color-copied-to-clipboard = The LSL color string has been copied to your clipboard. You can now paste it into your script to use it.
notification-warn-scripted-camera = Camera reset might be inhibited by the following objects: [SOURCES]

## Web browser (viewer-notification-catalogue-web-browser). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-cannot-download-file = Unable to download file
notification-media-file-download-unsupported = You have requested a file download, which is not supported within the viewer.
notification-web-launch-external-target = Do you want to open your Web browser to view this content? Opening webpages from an unknown source may place your computer at risk. URL: [UNTRUSTED_URL]
notification-web-launch-join-now = Go to your Dashboard to manage your account?
notification-web-launch-security-issues = Visit the [CURRENT_GRID] Wiki for details of how to report a security issue.
notification-web-launch-qa-wiki = Visit the [CURRENT_GRID] QA Wiki.
notification-web-launch-public-issue = Visit the [CURRENT_GRID] Public Issue Tracker, where you can report bugs and other issues.
notification-web-launch-support-wiki = Go to the Official Linden Blog, for the latest news and information.
notification-web-launch-lsl-guide = Do you want to open the Scripting Guide for help with scripting?
notification-web-launch-lsl-wiki = Do you want to visit the LSL Portal for help with scripting?
notification-web-launch-account-history = Go to your Dashboard to see your account history?
notification-goto-url = [MESSAGE] [URL]
notification-unsupported-command-slurl = The SLurl you clicked on is not supported.

## Security (viewer-notification-catalogue-security). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-corrupted-protected-data-store = We were unable to decode the file storing your saved login credentials. At this point saving or deleting credentials will erase all those that were previously stored. This may happen when you change network setup. Restarting the viewer with previous network configuration may help recovering your saved login credentials.
notification-general-certificate-error-short = Could not connect to the server. [REASON]
notification-general-certificate-error = Could not connect to the server. [REASON] SubjectName: [SUBJECT_NAME_STRING] IssuerName: [ISSUER_NAME_STRING] Valid From: [VALID_FROM] Valid To: [VALID_TO] MD5 Fingerprint: [SHA1_DIGEST] SHA1 Fingerprint: [MD5_DIGEST] Key Usage: [KEYUSAGE] Extended Key Usage: [EXTENDEDKEYUSAGE] Subject Key Identifier: [SUBJECTKEYIDENTIFIER]
notification-trust-certificate-error = The certification authority for this server is not known. Certificate Information: SubjectName: [SUBJECT_NAME_STRING] IssuerName: [ISSUER_NAME_STRING] Valid From: [VALID_FROM] Valid To: [VALID_TO] MD5 Fingerprint: [SHA1_DIGEST] SHA1 Fingerprint: [MD5_DIGEST] Key Usage: [KEYUSAGE] Extended Key Usage: [EXTENDEDKEYUSAGE] Subject Key Identifier: [SUBJECTKEYIDENTIFIER] Would you like to trust this authority?
notification-help-report-abuse-confirm = Thank you for taking the time to inform us of this issue. We will review your report for possible violations and take the appropriate action.
notification-help-report-abuse-select-category = Please select a category for this abuse report. Selecting a category helps us file and process abuse reports.
notification-help-report-abuse-abuser-name-empty = Please enter the name of the abuser. Entering an accurate value helps us file and process abuse reports.
notification-help-report-abuse-abuser-location-empty = Please enter the location where the abuse took place. Entering an accurate value helps us file and process abuse reports.
notification-help-report-abuse-summary-empty = Please enter a summary of the abuse that took place. Entering an accurate summary helps us file and process abuse reports.
notification-help-report-abuse-details-empty = Please enter a detailed description of the abuse that took place. Be as specific as you can, including names and the details of the incident you are reporting. Entering an accurate description helps us file and process abuse reports.
notification-help-report-abuse-contains-copyright = Dear Resident, You appear to be reporting intellectual property infringement. Please make sure you are reporting it correctly: (1) The Abuse Process. You may submit an abuse report if you believe a resident is exploiting the [CURRENT_GRID] permissions system, for example, by using CopyBot or similar copying tools, to infringe intellectual property rights. The Abuse Team investigates and issues appropriate disciplinary action for behavior that violates the [CURRENT_GRID] Terms of Service or Community Standards. However, the Abuse Team does not handle and will not respond to requests to remove content from the [CURRENT_GRID] world. (2) The DMCA or Content Removal Process. To request removal of content from [CURRENT_GRID], you MUST submit a valid notification of infringement as provided in our DMCA Policy. If you still wish to continue with the abuse process, please close this window and finish submitting your report. You may need to select the specific category 'CopyBot or Permissions Exploit'. Thank you, Linden Lab
notification-not-age-verified = The location you're trying to visit is restricted to residents age 18 and over.
notification-not-age-verified-notify = Location restricted to age 18 and over.
notification-blocked-slurl = A SLurl was received from an untrusted browser and has been blocked for your security.
notification-throttled-slurl = Multiple SLurls were received from an untrusted browser within a short period. They will be blocked for a few seconds for your security.

## The teleport overlay's progress line: the texts of the progress keys a
## simulator sends (the reference teleport_strings.xml "progress" set).

teleport-progress-sending-dest = Sending to destination.
teleport-progress-redirecting = Redirecting to different location.
teleport-progress-relaying = Relaying to destination.
teleport-progress-sending-home = Sending home location request.
teleport-progress-sending-landmark = Sending landmark location request.
teleport-progress-completing = Completing teleport.
teleport-progress-resolving = Resolving destination.
teleport-progress-contacting = Contacting new region.
teleport-progress-arriving = Arriving...
teleport-progress-requesting = Requesting Teleport...
teleport-progress-pending = Pending Teleport...

## Teleport (viewer-notification-catalogue-teleport). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-could-not-teleport-reason = Teleport failed. [REASON]
notification-invalid-tport = Teleport attempts are limited to 6 per minute. If you are having trouble, wait one minute and try teleporting again. If the problem persists, log out and log in again.
notification-invalid-region-handoff = Problem encountered processing your region crossing. You may need to log back in before you can cross regions. If you continue to get this message, please check the [SUPPORT_SITE].
notification-blocked-tport = Sorry, teleport is currently blocked. Try again in a moment. If you still cannot teleport, please log out and log back in to resolve the problem.
notification-nolandmark-tport = Sorry, but system was unable to locate landmark destination.
notification-timeout-tport = Sorry, but system was unable to complete the teleport connection. Try again in a moment.
notification-noaccess-tport = Sorry, you do not have access to that teleport destination.
notification-missing-attach-tport = Your attachments have not arrived yet. Try waiting for a few more seconds or log out and back in again before attempting to teleport.
notification-too-many-uploads-tport = The asset queue in this region is currently clogged so your teleport request will not be able to succeed in a timely manner. Please try again in a few minutes or go to a less busy area.
notification-expired-tport = Sorry, but the system was unable to complete your teleport request in a timely fashion. Please try again in a few minutes.
notification-expired-region-handoff = Sorry, but the system was unable to complete your region crossing in a timely fashion. Please try again in a few minutes.
notification-preexisting-tport = Sorry, but the system was unable to start your teleport. Please try again in a few minutes.
notification-no-host = Unable to find teleport destination. The destination may be temporarily unavailable or no longer exists. Please try again in a few minutes.
notification-avatar-moved-desired = Your desired location is not currently available. You have been moved into a nearby region.
notification-avatar-moved-last = Your requested location is not currently available. You have been moved into a nearby region.
notification-avatar-moved-home = Your home location is not currently available. You have been moved into a nearby region. You may want to set a new home location.
notification-cant-teleport-to-grid = Could not teleport to [SLURL] as it's on a different grid ([GRID]) than the current grid ([CURRENT_GRID]). Please close your viewer and try again.
notification-reject-teleport-offers-mode-set = Reject all incoming teleport offers and requests mode is on. Incoming teleport offers and requests from anyone will now be rejected with your configured autoresponse. You will not be notified because of that fact.
notification-reject-teleport-offers-mode-warning = You cannot send a teleport request at the moment, because 'reject all incoming teleport offers and requests' mode is on. Go to the 'Comm' > 'Online Status' menu if you wish to disable it.
notification-offer-teleport-default = Join me in [REGION]
notification-offer-teleport = Offer a teleport to your location with the following message?
notification-teleport-request-prompt = Request a teleport to [NAME] with the following message
notification-too-many-teleport-offers = You attempted to make [OFFERS] teleport offers which exceeds the limit of [LIMIT].
notification-offer-teleport-from-god-default = Join me in [REGION]
notification-offer-teleport-from-god = God summon this resident to your location?
notification-teleport-from-landmark = Are you sure you want to teleport to [LOCATION]?
notification-teleport-via-slapp = Are you sure you want to teleport to [LOCATION]?
notification-teleport-to-pick = Teleport to [PICK]?
notification-teleport-to-classified = Teleport to [CLASSIFIED]?
notification-teleport-to-history-entry = Teleport to [HISTORY_ENTRY]?
notification-teleport-entry-access-blocked-adults-only-content = The region you're trying to visit contains [REGIONMATURITY] content, which is accessible to adults only.
notification-teleport-entry-access-blocked-notify = The region you're trying to visit contains [REGIONMATURITY] content, but your current preferences are set to exclude [REGIONMATURITY] content.
notification-teleport-entry-access-blocked-notify-adults-only = The region you're trying to visit contains [REGIONMATURITY] content, which is accessible to adults only.
notification-teleport-entry-access-blocked-change-and-re-teleport = The region you're trying to visit contains [REGIONMATURITY] content, but your current preferences are set to exclude [REGIONMATURITY] content. We can change your preferences and continue with the teleport, or you can cancel this teleport.
notification-teleport-entry-access-blocked-change = The region you're trying to visit contains [REGIONMATURITY] content, but your current preferences are set to exclude [REGIONMATURITY] content. We can change your preferences, or you can cancel the teleport. After your preferences are changed, you will need to attempt the teleport again.
notification-teleport-entry-access-blocked-preferences-out-of-sync = We are having technical difficulties with your teleport because your preferences are out of sync with the server.
notification-region-tp-special-usage-blocked = Unable to enter region. '[REGION_NAME]' is a Skill Gaming Region, and you must meet certain criteria in order to enter. For details, please review the Skill Gaming FAQ.
notification-region-tp-access-blocked = The region you’re trying to visit has a maturity rating exceeding your maximum maturity preference. Change this preference using Avatar > Preferences > General. Complete information on maturity ratings can be found here.
notification-no-dest-region = No destination region found.
notification-not-allowed-in-dest = You are not allowed into the destination.
notification-region-parcel-ban = Cannot region cross into banned parcel. Try another way.
notification-telehub-redirect = You have been redirected to a telehub.
notification-couldnt-tp-closer = Could not teleport closer to destination.
notification-tp-cancelled = Teleport canceled.
notification-full-region-try-again = The region you are attempting to enter is currently full. Please try again in a few moments.
notification-general-failure = General failure.
notification-routed-wrong-region = Routed to wrong region. Please try again.
notification-no-valid-agent-id = No valid agent id.
notification-no-valid-session = No valid session id.
notification-no-valid-circuit = No valid circuit code.
notification-no-pending-connection = Unable to create pending connection.
notification-internal-usher-error = Internal error attempting to connect agent usher.
notification-no-good-tp-destination = Unable to find a good teleport destination in this region.
notification-internal-error-region-resolver = Internal error attempting to activate region resolver.
notification-no-valid-landing = A valid landing point could not be found.
notification-no-valid-parcel = No valid parcel could be found.
notification-teleport-offered-sl-url = [NAME_SLURL] has offered to teleport you to their location ([POS_SLURL]): [MESSAGE] [MATURITY_ICON] - [MATURITY_STR]
notification-teleport-offered-maturity-exceeded-sl-url = [NAME_SLURL] has offered to teleport you to their location ([POS_SLURL]): [MESSAGE] [MATURITY_ICON] - [MATURITY_STR] This region contains [REGION_CONTENT_MATURITY] content, but your current preferences are set to exclude [REGION_CONTENT_MATURITY] content. We can change your preferences and continue with the teleport, or you can cancel this teleport.
notification-teleport-offered-maturity-blocked = [NAME_SLURL] has offered to teleport you to their location: [MESSAGE] Destination rating: [MATURITY_STR]. However, this region contains content accessible to adults only.
notification-teleport-offered-maturity-blocked-sl-url =[NAME_SLURL] has offered to teleport you to their location ([POS_SLURL]): [MESSAGE] [MATURITY_ICON] - [MATURITY_STR] However, this region contains content accessible to adults only.
notification-teleport-offer-sent = Teleport offer sent to [TO_NAME]
notification-teleport-request = [NAME_SLURL] is requesting to be teleported to your location. [MESSAGE] Offer a teleport?
notification-confirm-clear-teleport-history = This will delete the entire list of places you have visited, and cannot be undone. Continue?
notification-teleport-to-avatar-not-possible = Teleport to this avatar not possible, because the exact position is unknown.
notification-you-died-and-got-tp-home = You died and have been teleported to your home location
notification-region-sez-not-a-home = This region does not allow you to set your home location here.
notification-home-location-limits = You can only set your 'Home Location' on your land or at a mainland Infohub.
notification-teleported-home-by-object-on-parcel = You have been teleported home by the object '[OBJECT_NAME]' on the parcel '[PARCEL_NAME]'
notification-teleported-home-by-object = You have been teleported home by the object '[OBJECT_NAME]'
notification-teleported-by-attachment = You have been teleported by an attachment on [ITEM_ID]
notification-teleported-by-object-on-parcel = You have been teleported by the object '[OBJECT_NAME]' on the parcel '[PARCEL_NAME]'
notification-teleported-by-object-owned-by = You have been teleported by the object '[OBJECT_NAME]' owned by [OWNER_ID]
notification-teleported-by-object-unknown-user = You have been teleported by the object '[OBJECT_NAME]' owned by an unknown user.
notification-reset-home-position-not-legal = Reset Home position since Home wasn't legal.
notification-cant-invite-region-full = You cannot currently invite anyone to your location because the region is full. Try again later.
notification-cant-set-home-at-region = This region does not allow you to set your home location here.
notification-list-valid-home-locations = You can only set your 'Home Location' on your land or at a mainland Infohub.
notification-set-home-position = Home position set.

## Premium account (viewer-notification-catalogue-premium-account). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-set-display-name-success = Hi [DISPLAY_NAME]! Just like in real life, it takes a while for everyone to learn about a new name. Please allow several days for your name to update in objects, scripts, search, etc.
notification-set-display-name-blocked = Sorry, you cannot change your display name. If you feel this is in error, please contact the grid support.
notification-set-display-name-failed-length = Sorry, that name is too long. Display names can have a maximum of [LENGTH] characters. Please try a shorter name.
notification-set-display-name-failed-generic = Sorry, we could not set your display name. Please try again later.
notification-set-display-name-mismatch = The display names you entered do not match. Please re-enter.
notification-agent-display-name-update-threshold-exceeded = Sorry, you have to wait longer before you can change your display name. See http://wiki.secondlife.com/wiki/Setting_your_display_name Please try again later.
notification-agent-display-name-set-blocked = Sorry, we could not set your requested name because it contains a banned word. Please try a different name.
notification-agent-display-name-set-invalid-unicode = The display name you wish to set contains invalid characters.
notification-agent-display-name-set-only-punctuation = Your display name must contain letters other than punctuation.
notification-display-name-update = [OLD_NAME] ([SLID]) is now known as [NEW_NAME].
notification-display-name-update-remove-alias = [OLD_NAME] ([SLID]) is now known as [NEW_NAME]. This agent has a set alias that will replace [NEW_NAME] Would you like to remove it?

## Voice (viewer-notification-catalogue-voice). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-voice-version-mismatch = This version of the viewer is not compatible with the Voice Chat feature in this region. In order for Voice Chat to function correctly you will need to update the viewer.
notification-voice-invite-p2-p = [NAME] is inviting you to a Voice Chat call. Click Accept to join the call or Decline to decline the invitation. Click mute to permanently block all messages this caller.
notification-voice-invite-group = [NAME] has joined a Voice Chat call with the group [GROUP]. Click Accept to join the call or Decline to decline the invitation. Click mute to permanently block all messages from this caller.
notification-voice-invite-ad-hoc = [NAME] has joined a voice chat call with a conference chat. Click Accept to join the call or Decline to decline the invitation. Click mute to permanently block all message from this caller.
notification-voice-channel-full = The voice call you are trying to join, [VOICE_CHANNEL_NAME], has reached maximum capacity. Please try again later.
notification-proximal-voice-channel-full = This area has reached maximum capacity for voice conversations. Please try to use voice in a different area.
notification-voice-channel-disconnected = You have been disconnected from [VOICE_CHANNEL_NAME]. You will now be reconnected to Nearby Voice Chat.
notification-voice-channel-disconnected-p2-p = [VOICE_CHANNEL_NAME] has ended the call. You will now be reconnected to Nearby Voice Chat.
notification-p2-p-call-declined = [VOICE_CHANNEL_NAME] has declined your call. You will now be reconnected to Nearby Voice Chat.
notification-p2-p-call-no-answer = [VOICE_CHANNEL_NAME] is not available to take your call. You will now be reconnected to Nearby Voice Chat.
notification-voice-channel-join-failed = Failed to connect to [VOICE_CHANNEL_NAME], please try again later. You will now be reconnected to Nearby Voice Chat.
notification-voice-effects-expired = One or more of your subscribed Voice Morphs has expired. Click here to renew your subscription. If you are a Premium Member, click here to receive your voice morphing perk.
notification-voice-effects-expired-in-use = The active Voice Morph has expired, your normal voice settings have been applied. Click here to renew your subscription. If you are a Premium Member, click here to receive your voice morphing perk.
notification-voice-effects-will-expire = One or more of your Voice Morphs will expire in less than [INTERVAL] days. Click here to renew your subscription. If you are a Premium Member, click here to receive your voice morphing perk.
notification-voice-effects-new = New Voice Morphs are available!
notification-voice-effects-not-supported = Voice Morphs are not supported by this viewer. For more information about other voice morph tools, see this article.
notification-voice-not-allowed = You do not have permission to connect to voice chat for [VOICE_CHANNEL_NAME].
notification-voice-call-generic-error = An error has occurred while trying to connect to voice chat for [VOICE_CHANNEL_NAME]. Please try again later.
notification-voice-is-muted-by-moderator = Your voice has been muted by a moderator.
notification-no-voice-connect = We are unable to connect to the voice server: [HOSTID] Ports that must be allowed for voice are: :TCP: 80, 443 :UDP: 3478, 3479, 5060, 5062, 6250, 12000-32000 Please check your network and firewall setup. Disable any SIP ALG feature in your router. Voice communications will not be available. https://wiki.firestormviewer.org/fs_voice
notification-no-voice-connect-giab = We're having trouble connecting to your voice server. Voice communications will not be available. Please check your network and firewall setup.
notification-confirm-leave-call = Are you sure you want to leave this call?
notification-confirm-mute-all = You have selected to mute all participants in a group call. This will also cause all residents that later join the call to be muted, even after you have left the call. Mute everyone?

## Experiences (viewer-notification-catalogue-experiences). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-experience-acquire-failed = Unable to acquire a new experience: [ERROR_MESSAGE]
notification-not-in-group-experience-profile-message = A change to the experience group was ignored because the owner is not a member of the selected group.
notification-uneditable-experience-profile-message = The uneditable field '[field]' was ignored when updating the experience profile.
notification-restricted-to-owner-experience-profile-message = Ignored changes to the field '[field]' which can only be set by the experience owner.
notification-maturity-rating-exceeds-owner-experience-profile-message = You may not set the maturity rating of an experience higher than that of the owner.
notification-restricted-term-experience-profile-message = The following terms prevented the update of the experience profile name and/or description: [extra_info]
notification-teleported-home-experience-removed = You have been teleported from the region [region_name] for removing the experience secondlife:///app/experience/[public_id]/profile and are no longer permitted in the region.
notification-trusted-experience-entry = You have been allowed into the region [region_name] by participating in the key experience secondlife:///app/experience/[public_id]/profile removing this experience may kick you from the region.
notification-experience-event = An object was allowed to [EventType] by the secondlife:///app/experience/[public_id]/profile experience. Owner: secondlife:///app/agent/[OwnerID]/inspect Object Name: [ObjectName] Parcel Name: [ParcelName]
notification-experience-event-attachment = An attachment was allowed to [EventType] by the secondlife:///app/experience/[public_id]/profile experience. Owner: secondlife:///app/agent/[OwnerID]/inspect
notification-viewer-experiences-unavailable = Experiences are not available on this grid: the region offers none of the services they are read through.

## RLV (viewer-notification-catalogue-rlv). Bodies follow
## the reference notifications.xml with the standard trims (KB URLs,
## [APP_NAME]/[SECOND_LIFE] self-references, <nolink> markup).

notification-rl-va-change-strings = Changes won't take effect until after you restart the viewer.
notification-rl-va-list-requested = [NAME_SLURL] has requested to be sent a list of your currently active RLV restrictions.

## The two RLV toggle warnings have no reference counterpart: there the
## setting needs a restart, so nothing has happened yet to warn about.
## This viewer applies the switch at once, and both directions leave the
## user in a state worth explaining.

notification-rl-va-toggled-on = RLV is now on, and takes effect immediately — no restart needed.
    Devices you were already wearing may not notice. A device asks the viewer whether it supports RLV
    when it is attached, and anything that asked while RLV was off was told no and will not ask again.
    Detach and re-attach anything that does not respond.
notification-rl-va-toggled-off = RLV is now off, and takes effect immediately — no restart needed.
    Every restriction an object had placed on you has been released. Commands from objects you are
    wearing are no longer obeyed either, and will appear in your chat as ordinary text from those
    objects instead of being hidden. A device will not restrain you again until you turn RLV back on
    and re-attach it.
# rlva_strings.xml's blocked_teleport, blocked_autopilot, blocked_share, blocked_startim and
# blocked_startconf, raised as the reference raises them, as a tip. The conference one names the
# invitee that stopped it, which the reference's text asks for and its call never supplies.
notification-rl-va-blocked-teleport = Unable to initiate teleport due to RLV restrictions
notification-rl-va-blocked-auto-pilot = Unable to use the autopilot due to RLV restrictions
notification-rl-va-blocked-share = Unable to share inventory with [RECIPIENT] due to RLV restrictions.
notification-rl-va-blocked-start-im = Unable to start IM session with [RECIPIENT] due to RLV restrictions
notification-rl-va-blocked-start-conference = Unable to start conference with [RECIPIENT] due to RLV restrictions
# rlva_strings.xml's blocked_permattach and blocked_permteleport: a script's permission request was
# answered without the permission RLV refused.
notification-rl-va-blocked-permission-attach = Attempt to attach '[OBJECT]' was denied due to RLV restrictions
notification-rl-va-blocked-permission-teleport = '[OBJECT]' was denied permission to teleport you due to RLV restrictions
# rlva_strings.xml's blocked_viewxxx: a preview window refused under @viewnote, @viewscript or
# @viewtexture. [TYPE] is one of the rlv-view-kind-* words.
notification-rl-va-blocked-view-xxx = Unable to open [TYPE] due to RLV restrictions

## The reference `ignoretext` lines — one per suppressible / checkbox-only
## notification, keyed notification-ignoretext-<kebab-of-name>. The alerts
## tab's row labels; for a CheckboxOnly template, the checkbox label.
notification-ignoretext-add-group-owner-warning = Confirm before I add a new group Owner
notification-ignoretext-agent-complexity-with-visibility = Warn me if my avatar complexity may be too high
notification-ignoretext-alert-merchant-listing-activate-required = Alert about version folder activation when I create a listing with several version folders
notification-ignoretext-alert-merchant-stock-folder-empty = Alert when a listing is unlisted because stock folder is empty
notification-ignoretext-alert-merchant-stock-folder-split = Alert when stock folder is being split before being listed
notification-ignoretext-alert-merchant-version-folder-empty = Alert when a listing is unlisted because version folder is empty
notification-ignoretext-apply-inventory-to-object = Warn me before I apply 'no-copy' items to an object
notification-ignoretext-attachment-drop = Confirm before dropping attachments
notification-ignoretext-auto-adjust-hdr-sky = HDR Sky adjustment warning
notification-ignoretext-auto-wear-new-clothing = Wear the clothing I create while editing My Appearance
notification-ignoretext-autorespond-mode-set = I change my status to autorespond mode
notification-ignoretext-autorespond-non-friends-mode-set = I change my status to autorespond mode for non-friends
notification-ignoretext-ban-group-member-warning = Confirm banning a participant from group
notification-ignoretext-ban-group-members-warning = Confirm banning multiple members from group
notification-ignoretext-can-not-remove-connected-grid = Warn that the grid connected to can not be removed.
notification-ignoretext-cannot-enter-parcel-no-payment-info-on-file = I lack payment information on file
notification-ignoretext-cant-select-reflection-probe = Warn if Reflection Probes selection is disabled.
notification-ignoretext-change-object-bonus-factor = Confirm changing object bonus factor
notification-ignoretext-click-action-not-payable = I set the action 'Pay object' when building an object without a money() script
notification-ignoretext-clothing-loading = Clothing is taking a long time to download
notification-ignoretext-confirm-adding-chat-participants = Confirm adding chat paticipants
notification-ignoretext-confirm-clear-debug-search-url = Confirm clearing debug search url
notification-ignoretext-confirm-close-all = Confirm before I close all IMs
notification-ignoretext-confirm-copy-to-marketplace = Confirm before I try to copy a selection containing no copy items to the marketplace
notification-ignoretext-confirm-delete-protected-category = Confirm before I delete a system folder
notification-ignoretext-confirm-empty-lost-and-found = Confirm before I empty the inventory Lost And Found folder
notification-ignoretext-confirm-hide-ui = Confirm before hiding UI
notification-ignoretext-confirm-leave-call = Confirm before I leave call
notification-ignoretext-confirm-listing-cut-or-delete = Confirm before I move or delete a listing from the marketplace
notification-ignoretext-confirm-merchant-active-change = Confirm before I change an active listing on the marketplace
notification-ignoretext-confirm-merchant-clear-version = Confirm before I deactivate the version folder of a listing on the marketplace
notification-ignoretext-confirm-merchant-move-inventory = Confirm before I move an item from the inventory to the marketplace
notification-ignoretext-confirm-merchant-unlist = Confirm before I unlist an active listing on the marketplace
notification-ignoretext-confirm-mute-all = Confirm before I mute all participants in a group call
notification-ignoretext-confirm-overwrite-outfit = Confirm before overwriting outfit
notification-ignoretext-confirm-pick-debug-search-url = Confirm picking debug search url
notification-ignoretext-confirm-quit = Confirm before I quit
notification-ignoretext-confirm-remove-grid = Confirm removing grids
notification-ignoretext-confirm-replace-link = Confirm before I replace link
notification-ignoretext-confirm-restore-quick-prefs-defaults = Confirm restore quick prefs defaults
notification-ignoretext-confirm-script-modify = Confirm before I modify scripts in selection
notification-ignoretext-control-name-copied-to-clipboard = A debug setting's name was copied to my clipboard
notification-ignoretext-copy-slurl = SLurl is copied to my clipboard
notification-ignoretext-currency-uri-override-received = When the region sets a new currency helper.
notification-ignoretext-debug-settings-warning = Debug Settings warning message
notification-ignoretext-deed-object-to-group = Confirm before I deed an object to a group
notification-ignoretext-default-label-missing = A LSL script has switch statement without a default label
notification-ignoretext-delete-filtered-items = Confirm before deleting filtered items
notification-ignoretext-delete-items = Confirm before deleting items
notification-ignoretext-delete-media = Confirm before I delete media from an object
notification-ignoretext-delete-notecard = Confirm notecard deletion
notification-ignoretext-delete-thumbnail = Warn me that thumbnail will be permanently removed
notification-ignoretext-do-not-disturb-mode-pay = I am about to pay a person or object while I am in Unavailable mode
notification-ignoretext-do-not-disturb-mode-set = I change my status to unavailable
notification-ignoretext-eject-group-member-warning = Confirm ejecting a participant from group
notification-ignoretext-eject-group-members-warning = Confirm ejecting multiple members from group
notification-ignoretext-face-paste-texture-permissions = Paste: You applied a texture with limited permissions
notification-ignoretext-first-join-support-group2 = The Phoenix/Firestorm Support Group was joined
notification-ignoretext-fs-large-outfits-warning-in-this-session = Outfit count warning
notification-ignoretext-global-online-status-toggle = Inform me that toggling online status visibility may take a while
notification-ignoretext-image-upload-resized = Image Upload Resized
notification-ignoretext-inventory-validation-failed = Warn if inventory validation errors have been detected.
notification-ignoretext-land-buy-access-blocked-adults-only-content = Only adults can buy this land.
notification-ignoretext-land-buy-access-blocked-change = The land you're trying to buy contains content excluded by your preferences.
notification-ignoretext-land-claim-access-blocked-adults-only-content = Only adults can claim this land.
notification-ignoretext-land-claim-access-blocked-change = The land you're trying to claim contains content excluded by your preferences.
notification-ignoretext-live-preview-unavailable = Warn me that Live Preview mode is not available for no-copy and/or no-transfer textures
notification-ignoretext-live-preview-unavailable-pbr = Warn me that Live Preview mode is not available for no-copy, no-transfer, and/or no-modify materials
notification-ignoretext-lsl-color-copied-to-clipboard = An LSL color string was copied to my clipboard
notification-ignoretext-material-images-were-scaled = Warn if textures will be scaled during upload.
notification-ignoretext-media-file-download-unsupported = Warn about unsupported file downloads
notification-ignoretext-media-plugin-failed = A Media Plugin fails to run
notification-ignoretext-merchant-force-validate-listing = Warn me that creating a listing fixes the hierarchy of the content
notification-ignoretext-move-inventory-from-object = Warn me before I move 'no-copy' items from an object
notification-ignoretext-move-inventory-from-scripted-object = Warn me before I move 'no-copy' items which might break a scripted object
notification-ignoretext-multiple-faces-selected = Media will be set on multiple selected faces
notification-ignoretext-no-havok = No Havok Warning
notification-ignoretext-no-voice-connect = Warn me when the viewer can't connect to the voice server
notification-ignoretext-not-age-verified = I am not old enough to visit age restricted areas.
notification-ignoretext-old-gpu-driver = My graphics driver is out of date
notification-ignoretext-outbox-folder-created = A new folder was created in the Merchant Outbox
notification-ignoretext-outbox-import-complete = All folders sent to the Marketplace
notification-ignoretext-parcel-playing-media = Always choose this option for this land.
notification-ignoretext-particle-script-copied-to-clipboard = A particle script was copied to my clipboard
notification-ignoretext-particle-script-injected = A particle script was injected to an object.
notification-ignoretext-pathfinding-delete-multiple-items = Are you sure you want to delete multiple items?
notification-ignoretext-pathfinding-linksets-change-to-flexible-path = The selected object affects the navmesh. Changing it to a Flexible Path will remove it from the navmesh.
notification-ignoretext-pathfinding-linksets-mismatch-on-restricted = Some selected linksets cannot be set because of permission restrictions on the linkset.
notification-ignoretext-pathfinding-linksets-mismatch-on-restricted-mismatch-on-volume = Some selected linksets cannot be set because of permission restrictions on the linkset and because the shape is non-convex.
notification-ignoretext-pathfinding-linksets-mismatch-on-volume = Some selected linksets cannot be set because the shape is non-convex
notification-ignoretext-pathfinding-linksets-warn-on-phantom = Some selected linksets phantom flag will be toggled.
notification-ignoretext-pathfinding-linksets-warn-on-phantom-mismatch-on-restricted = Some selected linksets phantom flag will be toggled and others cannot be set because of permission restrictions on the linkset.
notification-ignoretext-pathfinding-linksets-warn-on-phantom-mismatch-on-restricted-mismatch-on-volume = Some selected linksets phantom flag will be toggled and others cannot be set because of permission restrictions on the linkset and because the shape is non-convex.
notification-ignoretext-pathfinding-linksets-warn-on-phantom-mismatch-on-volume = Some selected linksets phantom flag will be toggled and others cannot be set because the shape is non-convex
notification-ignoretext-pathfinding-return-multiple-items = Are you sure you want to return multiple items?
notification-ignoretext-preference-chat-clear-log = Confirm before I delete the log of previous conversations.
notification-ignoretext-preference-chat-delete-transcripts = Confirm before I delete transcripts.
notification-ignoretext-preference-chat-path-changed = Unable to move files. Restored previous path.
notification-ignoretext-prompt-mfa-token-with-save = Remember this computer for 30 days.
notification-ignoretext-reflection-probe-applied = Reflection Probe tips
notification-ignoretext-region-entry-access-blocked-adults-only-content = Region crossing: The region you're trying to visit contains content which is accessible to adults only.
notification-ignoretext-region-entry-access-blocked-change = Region crossing: The region you're trying to visit contains content excluded by your preferences.
notification-ignoretext-reject-all-group-invites-mode-set = I change my status to reject all group invites mode
notification-ignoretext-reject-friendship-requests-mode-set = I change my status to reject all friendship requests mode
notification-ignoretext-reject-teleport-offers-mode-set = I change my status to reject all teleport offers and requests mode
notification-ignoretext-remove-contact-from-set = Confirm before removing someone from a contact set
notification-ignoretext-remove-contact-set = Confirm before removing a contact set
notification-ignoretext-remove-contacts-from-set = Confirm before removing multiple avatars from a contact set
notification-ignoretext-replace-attachment = Replace an existing attachment with the selected item
notification-ignoretext-return-to-owner = Confirm before I return objects to their owners
notification-ignoretext-rigged-mesh-attached-to-hud = Warn me when rigged mesh is attached to HUD point.
notification-ignoretext-rl-va-list-requested = Confirm before sending anyone a list of my current RLV restrictions.
notification-ignoretext-sanity-check = A settings control has failed the sanity check.
notification-ignoretext-settings-confirm-loss = Are you sure you want to lose changes?
notification-ignoretext-settings-make-no-trans = Are you sure you want to make settings non-transferable?
notification-ignoretext-share-items-confirmation = Confirm before I share an item
notification-ignoretext-skin-defaults-change-settings = A preferences setting was changed to the skin's default value.
notification-ignoretext-teleport-entry-access-blocked-adults-only-content = Teleport: The region you're trying to visit contains content which is accessible to adults only.
notification-ignoretext-teleport-entry-access-blocked-change = Teleport (non-restartable): The region you're trying to visit contains content excluded by your preferences.
notification-ignoretext-teleport-entry-access-blocked-change-and-re-teleport = Teleport (restartable): The region you're trying to visit contains content excluded by your preferences.
notification-ignoretext-teleport-from-landmark = Confirm that I want to teleport to a landmark
notification-ignoretext-teleport-to-classified = Confirm that I want to teleport to a location in Classifieds
notification-ignoretext-teleport-to-history-entry = Confirm that I want to teleport to a history location
notification-ignoretext-teleport-to-pick = Confirm that I want to teleport to a location in Picks
notification-ignoretext-teleport-via-slapp = Confirm that I want to teleport via SLAPP
notification-ignoretext-teleported-by-attachment = Teleport: You have been teleported by an attachment
notification-ignoretext-teleported-by-object-on-parcel = Teleport: You have been teleported by an object on a parcel
notification-ignoretext-teleported-home-experience-removed = Kicked from region for removing an experience
notification-ignoretext-trusted-experience-entry = Allowed into a region by an experience
notification-ignoretext-unknown-gpu = My graphics card could not be identified
notification-ignoretext-unsupported-hardware = My computer hardware is not supported
notification-ignoretext-usaved-wearable-changes = Confirm before I discard unsaved wearable changes
notification-ignoretext-voice-effects-not-supported = Warn me about voice morph not being supported
notification-ignoretext-voice-effects-will-expire = Warn me about voice morph expiring
notification-ignoretext-web-launch-account-history = Launch my browser to see my account history
notification-ignoretext-web-launch-external-target = Launch my browser to view a web page
notification-ignoretext-web-launch-join-now = Launch my browser to manage my account
notification-ignoretext-web-launch-lsl-guide = Launch my browser to view the Scripting Guide
notification-ignoretext-web-launch-lsl-wiki = Launch my browser to view the LSL Portal
notification-ignoretext-web-launch-public-issue = Launch my browser to use the Public Issue Tracker
notification-ignoretext-web-launch-qa-wiki = Launch my browser to view the QA Wiki
notification-ignoretext-web-launch-security-issues = Launch my browser to learn how to report a Security Issue
notification-ignoretext-web-launch-support-wiki = Launch my browser to view the blog

notification-overflow =
    { $count ->
        [one] { $count } more
       *[other] { $count } more
    }

# The `SL_VIEWER_NOTIFICATION_DEMO` sample toasts (a debug affordance).
notification-demo-tip = A transient tip — it fades away after ten seconds unless you hover it.
notification-demo-notify = An informational notice — it stays for thirty seconds, then fades.
notification-demo-alert = A sticky alert — it waits for you to acknowledge it rather than fading.

# The group-notice toast (viewer-group-notice-display): the card a received
# group notice pops.
group-notice-header = Group Notice
group-notice-sent-by = Sent by { $sender }, { $group }
group-notice-loading = (loading)
group-notice-timestamp = { $when } SLT
group-notice-button-ok = OK
group-notice-button-notices = Group Notices
group-notice-button-chat = Group Chat

# The script-dialog toast (viewer-dialog-lldialog): the card a scripted object's
# llDialog / llTextBox pops. The title reads "Owner Name's 'Object Name'".
script-dialog-from = { $owner }'s '{ $object }'
script-dialog-button-block = Block
script-dialog-button-ignore = Ignore
script-dialog-button-submit = Submit

# The script web-page request toast (viewer-dialog-script-load-url): the card a
# scripted object's llLoadURL pops, showing the object, owner and target URL so
# the user can vet the link before opening it in the embedded browser.
load-url-heading = Open a web page?
load-url-from = '{ $object }' owned by { $owner }
load-url-owner-loading = (loading…)
load-url-button-load = Load
load-url-button-block = Block
load-url-button-ignore = Ignore

# The shared URL-linkification widget (viewer-url-linkification): the
# placeholder
# an agent / group link shows until its name resolves, and the hover-tooltip
# category lines (shown above the link's actual destination URL). Mirror the
# reference Tooltip* strings.
link-loading = (loading…)
link-tooltip-http = Web page
link-tooltip-slurl = Location in Second Life
link-tooltip-slapp = Second Life command
link-tooltip-parcel = Parcel information
link-tooltip-agent = Resident profile
link-tooltip-group = Group information

# The avatar / object inspector mini-popups (viewer-inspector-popups): the small
# self-dismissing card a clicked resident / object name opens. Mirrors the
# reference LLInspectAvatar / LLInspectObject buttons and labels.
inspector-loading = (loading…)
inspector-no-bio = (no profile text)
inspector-owner = Owner:
inspector-owner-unknown = (unknown)
inspector-object-unnamed = (unnamed object)
inspector-button-profile = View Profile
inspector-button-im = IM
inspector-button-add-friend = Add Friend
inspector-button-offer-teleport = Offer Teleport
inspector-button-show-on-map = Show on Map
inspector-button-block = Block

# The script permission-request toast (viewer-permission-request-dialog): the
# card
# a scripted object's llRequestPermissions pops (the ScriptQuestion message),
# naming the object / owner and the requested permission bits.
script-permission-intro = '{ $object }', an object owned by { $owner }, would like to:
script-permission-confirm = Is this OK?
script-permission-button-yes = Yes
script-permission-button-no = No
script-permission-button-block = Block
# The caution (money-access) variant (ScriptQuestionCaution), shown when a
# script
# asks to debit the agent's L$ account.
script-permission-caution-warning = The object '{ $object }' wants access to take money from your Linden Dollar account. If you allow this, it can take any or all of your money from you at any time, with no further warning or request.
script-permission-caution-advice = Before allowing this access, make sure you know what the object is and why it is making this request, as well as whether you trust the creator. If you're not certain, click Deny.
script-permission-caution-additional = If you allow access to your account, you will also be allowing the object to:
script-permission-button-allow = Allow access
script-permission-button-deny = Deny
# The requested-permission lines (the reference ScriptQuestion [QUESTIONS]
# strings).
script-permission-q-debit = Take Linden dollars (L$) from you
script-permission-q-controls = Act on your control inputs
script-permission-q-animation = Animate your avatar
script-permission-q-attach = Attach to your avatar
script-permission-q-links = Link and delink from other objects
script-permission-q-track-camera = Track your camera
script-permission-q-control-camera = Control your camera
script-permission-q-teleport = Teleport you
script-permission-q-experience = Participate in an experience
script-permission-q-estate = Suppress alerts when managing estate access lists
script-permission-q-override-anim = Replace your default animations
script-permission-q-return-objects = Return objects on your behalf
# The nearby-chat line an answered request leaves (ScriptQuestionCautionChat*):
# for a money request, and under RLV's @acceptpermission for somebody else's
# object. The permissions are the lines above, joined by commas.
script-permission-chat-granted = '{ $object }', an object owned by '{ $owner }', located in { $region } at { $position }, has been granted permission to: { $permissions }.
script-permission-chat-denied = '{ $object }', an object owned by '{ $owner }', located in { $region } at { $position }, has been denied permission to: { $permissions }.
script-permission-chat-unknown-region = (unknown region)
script-permission-chat-unknown-position = (unknown position)
# Where the object is, hidden under RLV's @showloc (rlva_strings.xml's
# hidden_region and hidden_generic).
script-permission-chat-hidden-region = (Hidden region)
script-permission-chat-hidden-position = (Hidden)

# The experience-acceptance toast (viewer-experience-permission-dialog): the
# reference ScriptQuestionExperience card a scripted object pops to run under an
# experience. The object / owner / scope come from the ScriptQuestion; the name
# and
# scope from the fetched experience metadata; the permission lines reuse the
# script-permission-q-* strings above.
experience-permission-intro = '{ $object }', an object owned by { $owner }, requests your participation in the { $scope } experience:
experience-permission-once = Once permission is granted you will not see this message again for this experience unless it is revoked from the experience profile.
experience-permission-scripts = Scripts associated with this experience will be able to do the following on regions where the experience is active:
experience-permission-confirm = Is this OK?
experience-permission-button-yes = Yes
experience-permission-button-no = No
experience-permission-button-block-experience = Block Experience
experience-permission-button-block-object = Block Object
# Shown in place of the name when the grid cannot resolve the experience id.
experience-permission-unknown-name = (unknown experience)
# The notification-well history line summarising an experience prompt.
experience-permission-history = Experience: { $experience }
# The experience scope word, from the metadata's grid-wide vs land property
# (the reference Grid-Scope / Land-Scope substitution).
experience-scope-grid = grid-wide
experience-scope-land = land-scoped

# The Experiences floater (viewer-experiences-floater): the manage surface's
# seven tabs over the experience capabilities.
experiences-title = Experiences
experiences-refresh = Refresh
experiences-forget = Forget
experiences-profile = Profile…
experiences-find = Find
experiences-search-placeholder = Experience name
experiences-search-rating = Max rating
experiences-searching = Searching…
experiences-unavailable = Experiences are not available on this grid.
experiences-search-page = Page { $page }
experiences-page-previous = ◀ Previous
experiences-page-next = Next ▶

# The floater's tab labels, in the reference's order.
experiences-tab-search = Search
experiences-tab-allowed = Allowed
experiences-tab-blocked = Blocked
experiences-tab-admin = Admin
experiences-tab-contributor = Contributor
experiences-tab-owned = Owned
experiences-tab-events = Recent events

# The table column headers shared by the seven lists.
experiences-col-name = Experience
experiences-col-rating = Rating
experiences-col-owner = Owner
experiences-col-time = Time
experiences-col-event = Event
experiences-col-experience = Experience
experiences-col-object = Object

# The experience event log (viewer-experience-event-stream): the per-account
# record of what an experience the agent joined actually did to them, and its
# Recent events tab in the Experiences floater.
experiences-events-clear = Clear
experiences-events-notify = Notify on every event
# The Event cell when the row stands for more than one identical report.
experiences-event-kind-repeated = { $event } ×{ $count }

# The reusable "Choose Experience" picker (the reference's
# LLFloaterExperiencePicker), opened by every estate experience list's Add.
# Its query field, rating filter, result columns and paging arrows reuse the
# experiences-* keys above, because they are literally the same search.
experience-picker-title = Choose Experience
experience-picker-select = Select
experience-picker-cancel = Cancel

# The content ratings an experience can carry, shared by the profile window's
# combo and the search tab's filter.
experience-rating-general = General
experience-rating-moderate = Moderate
experience-rating-adult = Adult
# An experience the grid named with an empty string (the reference's
# ExperienceNameUntitled).
experience-name-untitled = (Untitled)

# The Experience Profile window (viewer-experiences-floater): one experience's
# page, and — for an administrator — its editable fields.
experience-profile-title = Experience Profile
experience-profile-loading = (loading)
experience-profile-rating = Rating
experience-profile-owner = Owner
experience-profile-owner-loading = (loading)
experience-profile-owner-none = (none)
experience-profile-group = Group
experience-profile-location = Home location
experience-profile-location-none = (not set)
experience-profile-location-last = (last location)
experience-profile-location-home = (home)
experience-profile-scope-grid = This experience works grid-wide.
experience-profile-scope-land = This experience works only on its own land.
experience-profile-privileged = This is a Linden experience; it cannot be blocked.
experience-profile-allow = Allow
experience-profile-forget = Forget
experience-profile-block = Block
experience-profile-edit = Edit
experience-profile-save = Save
experience-profile-cancel = Cancel
experience-profile-name-caption = Name
experience-profile-description-caption = Description
experience-profile-set-location = Set to current location
experience-profile-clear-location = Clear location
experience-profile-enabled = Enabled
experience-profile-private = Private
experience-profile-saving = Saving…
experience-profile-saved = Saved.
experience-profile-not-loaded = This experience has not loaded yet.
experience-profile-no-location = Your location is not known yet.

# What an experience did, as a notification body reads it (the reference's
# ExperiencePermission<n> strings).
experience-permission-take-controls = take over your controls
experience-permission-trigger-animation = trigger animations on your avatar
experience-permission-attach = attach to your avatar
experience-permission-track-camera = track your camera
experience-permission-control-camera = control your camera
experience-permission-teleport = teleport you
experience-permission-join-experience = automatically accept experience permissions
experience-permission-force-sit = force your avatar to sit
experience-permission-change-environment = change your environment settings
experience-permission-unknown = perform an unknown operation: { $permission }

# The same, as the events list's Event column shows it (the reference's
# ExperiencePermissionShort<n> strings).
experience-permission-short-take-controls = Take Controls
experience-permission-short-trigger-animation = Trigger Animations
experience-permission-short-attach = Attach
experience-permission-short-track-camera = Track Camera
experience-permission-short-control-camera = Control Camera
experience-permission-short-teleport = Teleport
experience-permission-short-join-experience = Permission
experience-permission-short-force-sit = Sit
experience-permission-short-change-environment = Environment
experience-permission-short-unknown = Unknown ({ $permission })

# The offers & invites toasts (viewer-dialog-offers-invites): the accept /
# decline cards the grid throws at the user over IM — an inventory offer, a
# teleport offer / lure, a friendship offer, a group-membership invitation, and
# a calling-card offer.
offer-inventory-heading = Inventory Offer
offer-inventory-from = { $name } has given you an item:
offer-teleport-heading = Teleport Offer
offer-teleport-from = { $name } has offered to teleport you to their location:
offer-teleport-rating = Destination rating: { $rating }
offer-teleport-excluded = This region contains { $rating } content, but your current preferences are set to exclude { $rating } content. We can change your preferences and continue with the teleport, or you can decline it.
# Sent to the offerer of a teleport this account may not take (TeleportMaturityExceeded in
# the reference's strings.xml).
offer-teleport-closed-reply = The Resident cannot visit this region.
# An offer's or a request's own words, hidden under an RLV restriction (rlva_strings.xml's
# hidden_generic).
offer-teleport-message-hidden = (Hidden)
offer-rating-general = General
offer-rating-moderate = Moderate
offer-rating-adult = Adult
offer-teleport-request-heading = Teleport Request
offer-teleport-request-from = { $name } is requesting to be teleported to your location.
offer-friendship-heading = Friendship Offer
offer-friendship-from = { $name } is offering to be your friend.
offer-group-heading = Group Invitation
offer-group-from = { $name } has invited you to join a group:
offer-group-fee = There is a fee of L$ { $fee } to join this group.
offer-calling-card-heading = Calling Card Offer
offer-calling-card-from = { $name } is offering their calling card.
offer-calling-card-detail = This will add a bookmark in your inventory so you can quickly IM this resident.
offer-button-accept = Accept
offer-button-decline = Decline
offer-button-teleport = Teleport
offer-button-change-and-continue = Change and Continue
offer-button-offer-teleport = Offer Teleport
offer-button-join = Join
offer-button-block = Block

## The snapshot floater (viewer-snapshot-floater) — a framed preview of the world
## (refreshed on demand), include-UI / include-HUD toggles, a format picker and a
## save-to-disk destination laid out as tabs. The postcard / e-mail, profile-feed
## and inventory destinations are placeholder tabs with their own follow-up tasks.
snapshot-title = Snapshot
snapshot-refresh = Refresh
snapshot-preview-empty = Click Refresh to update the preview.
snapshot-include-ui = Show interface in snapshot
snapshot-include-hud = Show HUD objects in snapshot
snapshot-hide-balance = Hide L$ balance in snapshot
snapshot-format-label = Format:
snapshot-save-disk = Save to Disk
snapshot-hint = Saves at the window's resolution to your Pictures folder; the path is echoed to nearby chat.
snapshot-status-ready = Ready
snapshot-status-saving = Working…
snapshot-saved = Saved snapshot to { $path }
snapshot-save-failed = Could not save the snapshot: { $error }
snapshot-no-dir = No snapshot folder is available on this system.
# The region recording's bundle has ended (nearby chat).
scene-capture-complete = Scene capture complete: { $path }
scene-capture-incomplete = Scene capture incomplete, { $missing ->
    [one] 1 asset
   *[other] { $missing } assets
} missing: { $path }
scene-capture-failed = Scene capture failed, see the log: { $path }
# The destination tabs.
snapshot-tab-disk = Disk
snapshot-tab-postcard = Postcard
snapshot-tab-profile = Profile
snapshot-tab-inventory = Inventory
snapshot-postcard-todo = Sending a snapshot as a postcard / e-mail is coming in its own task.
snapshot-profile-todo = Posting a snapshot to your profile feed is coming in its own task.
snapshot-inventory-todo = Saving a snapshot to inventory as a texture is coming in its own task.

## The 360-degree snapshot floater (viewer-360-snapshot) — a separate capture
## renderer: six cube-map faces from the camera's eye point, reprojected into an
## equirectangular panorama and written with the GPano metadata that makes a
## viewer or a platform treat it as a sphere.
panorama-title = 360° Snapshot
panorama-preview-empty = Press Capture to shoot a panorama.
panorama-quality-label = Cube faces:
panorama-width-label = Panorama:
panorama-format-label = Format:
panorama-capture = Capture
panorama-save-disk = Save to Disk
panorama-hint = The interface and your HUD are never in a panorama. Capture waits for the scene to finish loading, then freezes it while the six views are shot.
panorama-status-ready = Ready
panorama-status-settling = Waiting for the scene to finish loading…
panorama-status-shooting = Shooting view { $face } of { $total }…
panorama-status-stitching = Working…
panorama-captured = Panorama captured.
panorama-saved = Saved panorama to { $path }
panorama-save-failed = Could not save the panorama: { $error }
panorama-no-dir = No snapshot folder is available on this system.
panorama-no-camera = There is no world view to capture a panorama from.
panorama-capture-lost = The panorama capture did not come back; the camera has been restored.
panorama-nothing-captured = Capture a panorama before saving one.

## The Preferences floater shell (viewer-preferences-floater).

preferences-title = Preferences
preferences-search-placeholder = Search settings
preferences-ok = OK
preferences-cancel = Cancel
# Shown beside a control whose setting a debug environment variable is holding;
# the variable's own name follows the sentence.
preferences-env-pin-live = Disabled — overridden for this session by
preferences-env-pin-seed = This session started from
# Shown beside every control whose setting is only read at start-up (the
# labels themselves do not say so).
preferences-restart-note = Takes effect after a restart
# The tab strip.
preferences-tab-general = General
preferences-tab-graphics = Graphics
preferences-tab-audio = Sound & media
preferences-tab-chat = Chat & privacy
preferences-tab-camera-move = Camera & movement
preferences-tab-colors-skins = Colors & skins
preferences-tab-network-cache = Network & cache
preferences-tab-world-ui = UI & world display
preferences-tab-alerts = Alerts
# The general tab (viewer-preferences-general-tab): language, maturity, start
# location, UI scale, name-tag basics, away timeout.
preferences-section-language = Language
preferences-row-language = Interface language
preferences-locale-default = System default
preferences-locale-english = English
preferences-locale-japanese = 日本語 (Japanese)
preferences-locale-arabic = العربية (Arabic)
preferences-locale-polish = Polski (Polish)
preferences-locale-pseudo = Pseudolocale (testing)
preferences-section-content-rating = Content rating
preferences-row-maturity = I want to access content rated
preferences-maturity-general = General
preferences-maturity-moderate = Moderate
preferences-maturity-adult = Adult
preferences-section-start-location = Start location
preferences-row-start-location = Log in to
preferences-start-last = My last location
preferences-start-home = My home
# Which program the desktop opens secondlife:// and hop:// links with. $program
# is another program's desktop entry, $message what went wrong.
preferences-section-slurl-handler = Second Life links in other programs
preferences-slurl-handler-register = Open with this viewer
preferences-slurl-handler-working = Asking the desktop…
preferences-slurl-handler-ours = They open with this viewer.
preferences-slurl-handler-nobody = No program opens them.
preferences-slurl-handler-other = They open with { $program }.
preferences-slurl-handler-failed = The desktop could not be asked or changed: { $message }
preferences-section-interface = Interface
preferences-row-ui-scale = UI size
preferences-ui-scale-reset = Reset
preferences-row-double-click-interval = Double-click speed (seconds)
preferences-section-name-tags = Name tags
preferences-row-name-tags = Show name tags
preferences-row-own-name-tag = Show my own name tag
preferences-row-name-tag-display-names = Show display names
preferences-row-name-tag-usernames = Show usernames under display names
preferences-row-name-tag-group-titles = Show group titles
preferences-row-name-tag-typing = Show a Typing line while an avatar types
preferences-row-name-tag-distance = Show the distance line
preferences-row-name-tag-friend-color = Colour friends' name tags
preferences-row-name-tag-color-by-distance = Tint whole tags by chat range
# The render-cost (ARC) tag lines (viewer-name-tags-complexity-distance).
preferences-row-name-tag-complexity = Show avatar complexity (ARC)
preferences-row-name-tag-own-complexity = Show own complexity
preferences-row-name-tag-complexity-limited-only = Only if too complex
preferences-row-name-tag-fade-start = Fade name tags starting at (m)
preferences-row-name-tag-fade-range = Name-tag fade range (m)
preferences-row-name-tag-bubble-opacity = Name-tag bubble opacity
preferences-row-name-tag-show-briefly = Show name tags only briefly
preferences-row-name-tag-show-time = Show them for (seconds)
preferences-row-name-tag-legacy-position = Keep tags at standing height (don't follow the head)
preferences-row-name-tag-z-offset = Raise name tags by (m)
preferences-row-name-tag-hide-own-title = Hide my group title
preferences-row-name-tag-contact-set-color = Colour name tags by contact set
preferences-row-name-tag-client-tags = Client tags (OpenSim)
preferences-client-tags-off = Off
preferences-client-tags-known = Known viewers
preferences-client-tags-list = Known viewers and the tag list
preferences-client-tags-all = All viewer names
preferences-row-name-tag-client-tag-color = Colour client tags
preferences-client-tag-color-off = Never
preferences-client-tag-color-viewer = Per viewer
preferences-client-tag-color-tag = Per tag
preferences-client-tag-color-own = Viewer's own colour
preferences-row-name-tag-chat-bubbles = Show chat in bubbles above avatars
preferences-row-name-tag-typing-bubbles = Show typing dots in name tags
preferences-row-name-tag-chat-contact-set-color = Colour chat by contact set
preferences-section-away = Away
preferences-row-afk-timeout = Mark me as away after
preferences-afk-never = Never
preferences-afk-2-min = 2 minutes
preferences-afk-5-min = 5 minutes
preferences-afk-10-min = 10 minutes
preferences-afk-30-min = 30 minutes
preferences-afk-60-min = 60 minutes
preferences-row-sit-on-away = Sit down while I'm away
preferences-row-quit-after-afk = Log me out after being away for
# The chat / IM + privacy tab (viewer-preferences-chat-privacy-tab): display,
# disk logging, automatic replies (moved from the general tab), privacy.
preferences-section-chat-display = Chat display
preferences-row-chat-font-size = Chat text size
preferences-chat-font-small = Small
preferences-chat-font-medium = Medium
preferences-chat-font-large = Large
preferences-row-nearby-toast-lifetime = Nearby chat stays on screen for (s)
preferences-row-chat-max-lines = Most nearby chat lines shown at once
# How an incoming message asks for attention (viewer-announce-incoming-im).
preferences-section-im-attention = Incoming messages
preferences-row-announce-incoming-im = Announce incoming IMs as soon as the sender starts typing
preferences-row-flash-on-friend-status = Flash IM tabs when friends come online or go offline
preferences-row-notify-nearby-chat-flash = Flash the Conversations toolbar button when nearby chat arrives while it is closed
preferences-row-notify-im-flash = Flash the Conversations toolbar button when an IM arrives while it is closed
# viewer-window-title-unread-count
preferences-row-show-message-count-in-window-title = Show the number of unread IMs in the viewer's window title
preferences-section-script-errors = Script errors
preferences-row-script-errors-show-in = Show script errors and warnings in
preferences-script-errors-window = The Script Errors window
preferences-script-errors-chat = Nearby chat
preferences-script-errors-nowhere = Nowhere
preferences-row-script-errors-from-others = Show other residents' objects' script errors too
preferences-row-script-errors-owner-say = Show my objects' owner-say messages in the Script Errors window
preferences-row-script-errors-clear-on-close = Clear the Script Errors window when it is closed
preferences-section-command-line = Command line
preferences-row-cmd-line = Use the chat bar as a command line
preferences-row-cmd-line-announce = Also say command results on a channel
preferences-row-cmd-line-announce-channel = Channel for command results
preferences-row-cmd-line-map-to-keep-pos = Keep my position when teleporting with mapto
preferences-row-cmd-line-platform-size = Platform size (m)
preferences-row-cmd-line-hover-step = Hover height step (m)
preferences-row-cmd-word-calc = Calculate an expression
preferences-row-cmd-word-draw-distance = Change the draw distance
preferences-row-cmd-word-bandwidth = Change the maximum bandwidth
preferences-row-cmd-word-copy-cam = Copy the camera position
preferences-row-cmd-word-paste-cam = Restore a camera position
preferences-row-cmd-word-ao = Turn AO on/off (usage: cmd on/off)
preferences-row-cmd-word-clear-chat = Clear nearby chat
preferences-row-cmd-word-media = Play a URL as parcel media
preferences-row-cmd-word-music = Play a URL as parcel music
preferences-row-cmd-word-rez-platform = Rez a platform
preferences-row-cmd-word-key-to-name = Name an avatar by key
preferences-row-cmd-word-roll-dice = Roll dice
preferences-row-cmd-word-track-pos = Track a position or avatar on the map
preferences-row-cmd-word-pos = Teleport within the region
preferences-row-cmd-word-ground = Teleport to the ground
preferences-row-cmd-word-height = Teleport to a height
preferences-row-cmd-word-teleport-to-cam = Teleport to the camera
preferences-row-cmd-word-offer-tp = Offer a teleport
preferences-row-cmd-word-tp2 = Teleport to an avatar
preferences-row-cmd-word-teleport-home = Teleport home
preferences-row-cmd-word-map-to = Teleport to a region
preferences-section-chat-logging = Chat & IM logging
preferences-row-log-nearby-chat = Save nearby chat on my computer
preferences-row-log-instant-messages = Save IMs and group chat on my computer
preferences-row-log-timestamp = Add a timestamp to each log line
preferences-row-log-timestamp-date = Include the date in log timestamps
preferences-row-log-timestamp-seconds = Include seconds in log timestamps
preferences-row-log-filename-date = Add a date to transcript file names
preferences-row-log-legacy-names = Use legacy transcript file names
preferences-row-conversation-log = Keep a log of past conversations
preferences-row-conversation-log-retention = Forget inactive conversations after (days)
preferences-section-busy-response = Automatic replies
preferences-row-busy-response = Do Not Disturb reply
preferences-row-autorespond-response = Autorespond reply
preferences-row-autorespond-non-friends-response = Autorespond reply to non-friends
preferences-row-send-away-response = Reply automatically while I'm away
preferences-row-away-response = Away reply
preferences-row-send-muted-response = Tell blocked residents their message was not delivered
preferences-row-muted-response = Reply to blocked residents
preferences-row-autoresponse-item = Item sent with every autoresponse (item id)
preferences-section-auto-reject = Automatic rejection
preferences-row-reject-teleport-offers = Reject teleport offers and requests
preferences-row-dont-reject-teleport-from-friends = … but not from friends
preferences-row-reject-teleport-response = Rejected teleport reply
preferences-row-reject-friendship-requests = Reject friendship requests
preferences-row-reject-friendship-response = Rejected friendship reply
preferences-row-reject-group-invites = Reject group invitations
preferences-row-show-joined-group-invitations = Show invitations to groups I'm already in
preferences-row-ignore-ad-hoc-sessions = Ignore conference (ad-hoc) chat invitations
preferences-row-dont-ignore-ad-hoc-from-friends = … but not from friends
preferences-section-privacy = Privacy
preferences-row-online-status-hidden = Only friends and groups know I'm online
preferences-row-im-via-email = Email me IMs that arrive while I'm offline
# The UI & world display tab's section headings and rows.
preferences-section-world = In-world display
preferences-section-maps = Mini-map & world map
preferences-row-property-lines = Show property lines
preferences-row-status-coordinates = Show coordinates in the status bar
preferences-row-hover-text = Show floating text over objects
preferences-row-minimap-rotate = Rotate mini-map with the camera
preferences-row-minimap-auto-center = Auto-center the mini-map
preferences-row-minimap-objects = Show objects on the mini-map
preferences-row-minimap-property-lines = Show property lines on the mini-map
preferences-row-minimap-for-sale = Show for-sale parcels on the mini-map
preferences-row-minimap-chat-ring = Show chat range rings on the mini-map
preferences-row-minimap-scale = Mini-map zoom
preferences-row-minimap-opacity = Mini-map opacity
preferences-row-worldmap-people = Show people on the world map
preferences-row-worldmap-infohubs = Show infohubs on the world map
preferences-row-worldmap-land-sale = Show land for sale on the world map
preferences-row-worldmap-events = Show events on the world map
preferences-row-worldmap-region-names = Show region names on the world map
preferences-row-worldmap-keep-open = Do not close the map when teleporting
preferences-row-worldmap-scripts-show = Allow scripts to show places on the map (llMapDestination)
# The graphics tab (viewer-preferences-graphics-tab): quality tier, draw
# distance, LOD factor, shadows, reflections / mirrors, glow, tone mapping
# and the vsync / frame-rate cap.
preferences-section-render-quality = Quality & speed
preferences-row-render-quality = Quality preset
preferences-quality-low = Low
preferences-quality-medium-low = Medium-Low
preferences-quality-medium = Medium
preferences-quality-medium-high = Medium-High
preferences-quality-high = High
preferences-quality-high-ultra = High-Ultra
preferences-quality-ultra = Ultra
preferences-row-draw-distance = Draw distance (m)
preferences-row-lod-factor = Mesh detail (LOD factor)
preferences-row-max-particles = Maximum particle count
# Avatar complexity limiting (viewer-avatar-complexity-limit).
preferences-section-avatar-complexity = Avatar complexity
preferences-row-avatar-max-complexity = Maximum avatar complexity (0 = no limit)
preferences-row-avatar-complexity-mode = Apply the limit to
preferences-complexity-mode-everyone = Everyone
preferences-complexity-mode-spare-friends = Everyone except friends
preferences-complexity-mode-only-friends = Only draw friends fully
preferences-row-avatar-surface-area = Maximum attachment area (m2, 0 = no limit)
preferences-section-shadows = Shadows
preferences-row-shadow-detail = Shadows
preferences-shadows-none = None
preferences-shadows-sun-moon = Sun and moon
preferences-row-shadow-map-size = Shadow map resolution
preferences-shadow-map-1024 = 1024 (fastest)
preferences-shadow-map-2048 = 2048
preferences-shadow-map-4096 = 4096 (default)
preferences-shadow-map-8192 = 8192 (sharpest)
preferences-row-shadow-cascades = Shadow cascades
preferences-section-reflections = Reflections & mirrors
preferences-row-probe-dynamic = Show avatars in reflections
preferences-row-mirrors = Realtime mirrors
preferences-row-mirror-resolution = Mirror resolution
preferences-mirror-res-256 = 256
preferences-mirror-res-512 = 512 (default)
preferences-mirror-res-1024 = 1024
preferences-mirror-res-2048 = 2048
preferences-row-mirror-update-rate = Mirror update rate
preferences-mirror-rate-1 = Every frame
preferences-mirror-rate-2 = Every 2nd frame
preferences-mirror-rate-4 = Every 4th frame
preferences-mirror-rate-8 = Every 8th frame
preferences-section-glow = Glow
preferences-row-glow = Render glow
preferences-row-glow-strength = Glow strength
preferences-row-glow-width = Glow width
preferences-row-glow-iterations = Glow quality (blur iterations)
preferences-section-tonemap = Tone mapping & exposure
preferences-row-tonemap-type = Tone curve
preferences-tonemap-khronos = Khronos PBR Neutral
preferences-tonemap-aces = ACES
preferences-tonemap-none = None
preferences-row-tonemap-mix = Tone curve mix
preferences-row-exposure = Exposure
preferences-row-dynamic-exposure = Dynamic exposure (eye adaptation)
preferences-row-auto-adjust-legacy = Auto-adjust legacy skies
preferences-section-display = Display & frame rate
preferences-row-resolution-divisor = World render resolution
preferences-resolution-full = Full (default)
preferences-resolution-half = Half (1/2)
preferences-resolution-quarter = Quarter (1/4)
preferences-resolution-eighth = Eighth (1/8)
preferences-resolution-sixteenth = Sixteenth (1/16)
preferences-row-vsync = Vertical sync (VSync)
preferences-row-limit-framerate = Limit frame rate
preferences-row-fps-limit = Maximum frames per second
# The audio tab (viewer-preferences-audio-tab): bus volumes and mutes, the
# behaviour toggles (focus mute, ear position, collision sounds), streaming
# autoplay and the output device. Device names are their own option "keys"
# (the Fluent key-fallback renders an undefined key as itself).
preferences-section-volumes = Volumes
preferences-row-volume-master = Master volume
preferences-row-mute-master = Mute all audio
preferences-row-volume-sfx = Sound effects
preferences-row-mute-sfx = Mute sound effects
preferences-row-volume-ambient = Ambient sounds
preferences-row-mute-ambient = Mute ambient sounds
preferences-row-volume-ui = UI sounds
preferences-row-mute-ui = Mute UI sounds
preferences-row-volume-music = Music stream
preferences-row-mute-music = Mute the music stream
preferences-row-volume-media = Media
preferences-row-mute-media = Mute media
preferences-row-volume-voice = Voice
preferences-row-mute-voice = Mute voice
preferences-section-audio-behaviour = Behaviour
preferences-row-mute-when-unfocused = Mute audio when the window is minimised or unfocused
preferences-row-ear-mode = Hear sounds from
preferences-ear-camera = Camera position
preferences-ear-avatar = Avatar position
preferences-row-collision-sounds = Play collision sounds
preferences-row-gesture-sounds = Play sounds from gestures
preferences-section-streaming = Streaming
preferences-row-music-autoplay = Play the parcel's music stream automatically
preferences-row-media-autoplay = Auto-play media on objects
preferences-row-parcel-media-autoplay = Auto-play parcel media
preferences-row-scripted-media = Allow scripts to play parcel media
preferences-section-audio-device = Output device
preferences-row-output-device = Output device
preferences-audio-device-default = System default
# Shown under the output-device combo when the chosen device could not be
# opened: the choice is kept (and retried), but it is not what is playing.
preferences-audio-device-unavailable = That device is not available right now, so sound is playing on the system default. Your choice is kept and will be used again as soon as the device comes back.
# The alerts tab (viewer-preferences-alerts-tab): headline toggles, then the
# per-notification popup list.
preferences-section-alert-headlines = Notices
preferences-row-friend-online-toasts = Notify me when my friends log in or out
# The per-set path (viewer-contact-set-presence-extras): with the row above off,
# a contact set marked "Show notices for this set" is still announced.
preferences-row-contact-set-online-toasts = … and for contact sets set to notify, even when that is off
preferences-row-group-notice-toasts = Show a toast when a group notice arrives
preferences-row-auto-accept-inventory = Automatically accept incoming inventory offers
preferences-row-flash-on-message = Flash the app icon when a message arrives and the viewer is not in focus
preferences-row-flash-on-object-im = … also for instant messages from objects
# The radar's enter / leave reports (viewer-avatar-radar): opt-in per-avatar
# toggles, the output channel, and the young-account alert.
preferences-section-radar-alerts = Radar reports
preferences-row-radar-chat-enter = Report avatars entering chat range
preferences-row-radar-chat-leave = Report avatars leaving chat range
preferences-row-radar-draw-enter = Report avatars entering draw distance
preferences-row-radar-draw-leave = Report avatars leaving draw distance
preferences-row-radar-sim-enter = Report avatars entering the region
preferences-row-radar-sim-leave = Report avatars leaving the region
preferences-row-radar-age-alert = Alert me about new accounts on the radar
preferences-row-radar-output = Radar reports go to
preferences-radar-output-chat = Nearby chat
preferences-radar-output-toast = Notification toasts
preferences-row-radar-age-days = Age alert threshold (days)
preferences-section-alert-popups = Viewer alerts that can be shown or hidden
preferences-alerts-col-show = Show
preferences-alerts-col-label = Alert
# The camera & movement tab (viewer-preferences-camera-move-tab): third-person
# camera geometry / feel, mouselook feel, and the movement options.
preferences-section-camera-view = Camera
preferences-row-camera-angle = Field of view (radians)
preferences-row-camera-offset-scale = Camera distance scale
preferences-row-camera-smoothing = Camera smoothing (seconds)
preferences-row-camera-max-distance = Maximum camera distance (m)
preferences-row-camera-no-wheel-zoom = Don't let the mouse wheel zoom the camera
preferences-section-mouselook = Mouselook
preferences-row-mouse-sensitivity = Mouselook mouse sensitivity
preferences-row-invert-mouse = Invert the vertical mouse look
preferences-row-first-person-avatar = Show my avatar in mouselook
preferences-section-movement = Movement
preferences-row-tap-tap-hold-run = Double-tap and hold a walk key to run
preferences-row-automatic-fly = Fly by holding the jump key
preferences-row-avatar-turn-rate = Turn speed (radians per second)
preferences-row-double-click-action = Double-click on the ground
preferences-double-click-none = No action
preferences-double-click-teleport = Teleport to the clicked point
preferences-row-double-click-scripted-objects = Double-click on scripted objects too
preferences-row-block-click-sit = Block left-click sitting on objects
preferences-reset-default = Reset

# The network & cache tab (viewer-preferences-network-cache-tab): bandwidth
# throttle, the web sign-in, HTTP proxy, cache sizes / locations and the
# clear-cache actions.
preferences-section-network = Network
preferences-row-max-bandwidth = Maximum bandwidth (kbps)
preferences-section-web = Web
preferences-row-web-auto-login = Sign the built-in browser in to the Second Life websites
preferences-section-proxy = HTTP proxy
preferences-row-http-proxy-enabled = Route HTTP traffic through a proxy
preferences-row-http-proxy = HTTP proxy (host:port)
preferences-section-cache = Cache
preferences-row-texture-cache-size = Texture cache size (MB)
preferences-row-asset-cache-size = Asset cache size per cache (MB)
preferences-row-cache-location = Cache location (empty = default)
preferences-row-chat-log-location = Chat log location (empty = default)
preferences-row-clear-cache = Empty the texture, mesh and asset caches
preferences-clear-cache = Clear cache
preferences-row-clear-inventory-cache = Delete the saved inventory snapshots
preferences-clear-inventory-cache = Clear inventory cache

# The colors & skins tab (viewer-preferences-colors-skins-tab): the UI skin /
# theme choice and the user-tunable colour palette (chat, name tags, minimap).
preferences-section-skin = Skin & theme
preferences-row-skin = UI skin
preferences-row-theme = Color scheme
preferences-skin-graphite = Graphite
preferences-skin-azure = Azure
preferences-skin-vintage = Vintage
preferences-theme-base = Skin default
preferences-theme-dark = Dark
preferences-theme-relief = Relief
preferences-section-chat-colors = Chat colors
preferences-row-chat-color-self = My chat
preferences-row-chat-color-others = Other avatars
preferences-row-chat-color-objects = Objects
preferences-row-chat-color-im = Instant messages
preferences-row-chat-color-system = System messages
preferences-row-chat-color-script-error = Script errors
preferences-row-chat-color-friends = Friends
preferences-row-chat-color-muted = Blocked residents
preferences-row-chat-color-linden = Lindens
preferences-row-keyword-alert-color = Keyword alerts
preferences-section-name-tag-colors = Name tag colors
preferences-row-name-tag-color-default = Default
preferences-row-name-tag-color-self = My tag
preferences-row-name-tag-color-friend = Friends
preferences-row-name-tag-color-muted = Blocked
preferences-row-name-tag-color-linden = Grid staff (Lindens)
preferences-row-name-tag-color-mismatch = Custom display names
preferences-section-name-tag-distance-colors = Name tag distance colors
preferences-row-name-tag-distance-whisper = Whisper range
preferences-row-name-tag-distance-chat = Chat range
preferences-row-name-tag-distance-shout = Shout range
preferences-row-name-tag-distance-beyond = Beyond shout range
preferences-section-minimap-colors = Minimap colors
preferences-row-minimap-color-avatar = Other avatars
preferences-row-minimap-color-avatar-friend = Friends
preferences-row-minimap-color-avatar-muted = Blocked
preferences-row-minimap-color-avatar-self = My dot
preferences-row-minimap-color-avatar-linden = Grid staff (Lindens)
preferences-row-minimap-color-track = Tracking beacon

## The Quick Preferences panel (viewer-quick-preferences): the small
## bottom-right floater of the settings reached-for hourly.

quick-prefs-title = Quick Preferences
quick-prefs-environment = Environment
quick-prefs-env-preset = Preset
quick-prefs-env-time = Time of day
# The environment preset groups.
quick-prefs-env-shared = Shared (region)
quick-prefs-env-daycycle = Region day cycle
quick-prefs-env-legacy = Legacy WindLight
quick-prefs-env-modern = Modern (EEP)
# Shown, never offered: a settings asset from the three combos below is in
# force.
quick-prefs-env-custom = Custom
# The times of day.
quick-prefs-time-sunrise = Sunrise
quick-prefs-time-midday = Midday
quick-prefs-time-sunset = Sunset
quick-prefs-time-midnight = Midnight
# The three settings-asset preset combos, one per environment track.
quick-prefs-env-sky = Sky
quick-prefs-env-water = Water
quick-prefs-env-day-cycle = Day cycle
# Their two leading rows: shown as the current state, never offered as a choice.
quick-prefs-env-region-default = Region default
quick-prefs-env-day-cycle-based = Day-cycle based
quick-prefs-env-no-day-cycle = No day cycle

## The Phototools window (viewer-phototools): the photographer's tabbed view
## over the environment and the render knobs that change the look. Its setting
## rows deliberately reuse the `preferences-row-*` labels — one setting, one
## name, whichever window it was reached through — so only the window's own
## chrome is spelled here.

phototools-title = Phototools
# The four tabs.
phototools-tab-environment = Environment
phototools-tab-shadows = Shadows
phototools-tab-look = Look
phototools-tab-general = General
# The environment tab's own controls.
phototools-section-fixed-sky = Fixed sky
phototools-env-group = Preset library
phototools-env-shared = Shared Environment
phototools-personal-lighting = Personal Lighting…
phototools-pause-clouds = Pause Clouds
# The three settings-asset tracks, and the sun / moon scrubber. Their row
# labels are the shared ones (`quick-prefs-env-*`, `env-knob-*`); only the
# headings are this window's.
phototools-section-presets = Settings assets
phototools-section-sun-moon = Sun & moon

## The Personal Lighting floater — the local sky and water override.

personal-lighting-title = Personal Lighting
# The four column headings.
personal-lighting-colours = Colours & images
personal-lighting-atmosphere = Atmosphere
personal-lighting-sun-moon = Sun & moon
personal-lighting-water = Water
# Drops the whole personal environment, after a confirmation.
personal-lighting-reset = Reset

## The My Environments library — every settings asset in inventory.

my-environments-title = My Environments
# The three kind checkboxes of the filter row double as the Kind column's
# values, so a row and the checkbox that hides it read the same.
my-environments-kind-sky = Skies
my-environments-kind-water = Water
my-environments-kind-day-cycle = Days
my-environments-filter-placeholder = Filter Environments
# The list's columns. "Where" is the folder the item lives in.
my-environments-col-kind = Kind
my-environments-col-name = Name
my-environments-col-where = Where
# Prefixes the Where cell of an item from the shared read-only Library.
my-environments-library = Library
my-environments-count = { $shown } of { $total } environments
# The rename row, and the bottom action row.
my-environments-name = Name
my-environments-rename = Rename
my-environments-delete = Delete
my-environments-new-sky = New Sky
my-environments-new-water = New Water
my-environments-new-day-cycle = New Day Cycle
# The question the delete confirmation asks.
my-environments-delete-question = delete the selected environment
# Status-line replies.
my-environments-applied = Applied to you.
my-environments-not-modifiable = That item may not be changed.
my-environments-no-folder = There is nowhere to put a new environment yet.
my-environments-setenv = An object is holding the environment.

## The settings picker — the chooser a panel summons for one settings field.

# One title per kind, so two consecutive picks say which is being answered.
settings-picker-title-sky = Pick: Sky
settings-picker-title-water = Pick: Water
settings-picker-title-day-cycle = Pick: Day Cycle
# The line under the title, naming the field being picked for.
settings-picker-field = For: { $field }
settings-picker-filter-placeholder = Filter Settings
settings-picker-count = { $shown } settings
settings-picker-ok = OK
settings-picker-cancel = Cancel

## The sky and water settings editors, over an inventory settings asset.

settings-editor-sky-title = Sky Settings
settings-editor-water-title = Water Settings
settings-editor-name = Name
# Reads a pre-EEP WindLight preset off disk into the editor.
settings-editor-import = Import
settings-editor-save = Save
settings-editor-save-as = Save As
settings-editor-revert = Revert
# The titles and filters of the file-open dialog Import puts up. A legacy
# WindLight preset is an LLSD XML document, hence the .xml filter.
settings-editor-import-sky-title = Import a WindLight sky preset
settings-editor-import-water-title = Import a WindLight water preset
settings-editor-import-filter-preset = WindLight preset (.xml)
settings-editor-import-filter-all = All files
# World > Environment > Bulk Import: the titles of the folder chooser each of
# the three entries puts up, and the lines a run's summary is built from.
bulk-import-skies-title = Choose a folder of WindLight sky presets
bulk-import-water-title = Choose a folder of WindLight water presets
bulk-import-days-title = Choose a folder of WindLight day cycles
bulk-import-no-settings-folder = There is no Settings folder to file the presets in yet.
bulk-import-never-answered =
    { $count ->
        [one] { $count } item was never confirmed by the region.
       *[other] { $count } items were never confirmed by the region.
    }
bulk-import-and-more = … and { $count } more.
# The sky editor's tabs, and the water editor's one.
settings-editor-tab-atmosphere = Atmosphere
settings-editor-tab-clouds = Clouds
settings-editor-tab-sun-moon = Sun & Moon
settings-editor-tab-density = Density
settings-editor-tab-water = Water

## The day-cycle editor, over a day-cycle settings asset in inventory.

day-cycle-editor-title = Day Cycle
# The five tracks, stacked by altitude with the water below them all. The
# altitude tracks are numbered rather than named after their breakpoints: the
# breakpoints belong to a region, and this window edits an inventory item that
# has not been given to one.
day-cycle-track-water = Water
day-cycle-track-ground = Ground Level
day-cycle-track-sky-2 = Sky 2
day-cycle-track-sky-3 = Sky 3
day-cycle-track-sky-4 = Sky 4
# The keyframe verbs, acting on the selected track at the scrubber.
day-cycle-add-frame = Add Frame
day-cycle-load-frame = Load Frame
day-cycle-delete-frame = Delete Frame
# The track verbs. Copy takes another track of this cycle; Load takes the
# matching track of a day cycle in inventory.
day-cycle-copy-track = Copy Track
day-cycle-load-track = Load Track
day-cycle-clear-track = Clear Track
# The transport: one button whose label says what pressing it does now.
day-cycle-play = Play
day-cycle-pause = Pause
day-cycle-skip-back = Previous
day-cycle-skip-forward = Next
# Shown while the scrubber sits between keyframes, where there is nothing a
# knob could be written into.
day-cycle-select-a-keyframe = Select a keyframe on the timeline to edit it.
# The time readout and the timeline's tick labels. Without a day length — no
# region yet — only the percentage can be said.
day-cycle-time-percent = { $percent }%
day-cycle-time = { $percent }% ({ $hours }:{ $minutes })

## The environment knobs, shared by every window that shows them: the Personal
## Lighting floater and the sky / water settings editors.

# The colour swatches.
env-knob-ambient = Ambient
env-knob-blue-horizon = Blue horizon
env-knob-blue-density = Blue density
env-knob-sun-color = Sun colour
env-knob-cloud-color = Cloud colour
env-knob-water-fog-color = Fog colour
# The texture swatches.
env-knob-cloud-image = Cloud image
env-knob-sun-image = Sun image
env-knob-moon-image = Moon image
env-knob-bloom-image = Bloom image
env-knob-halo-image = Halo image
env-knob-rainbow-image = Rainbow image
env-knob-water-image = Water image
env-knob-water-transparent-image = Transparent image
# The atmosphere.
env-knob-haze-horizon = Haze horizon
env-knob-haze-density = Haze density
env-knob-moisture-level = Moisture level
env-knob-droplet-radius = Droplet radius
env-knob-ice-level = Ice level
env-knob-density-multiplier = Density multiplier
env-knob-distance-multiplier = Distance multiplier
env-knob-max-altitude = Maximum altitude
env-knob-probe-ambiance = Probe ambiance
env-knob-brightness = Brightness
# The clouds.
env-knob-cloud-coverage = Cloud coverage
env-knob-cloud-scale = Cloud scale
env-knob-cloud-variance = Cloud variance
env-knob-cloud-scroll-x = Cloud scroll X
env-knob-cloud-scroll-y = Cloud scroll Y
env-knob-cloud-density-x = Cloud density X
env-knob-cloud-density-y = Cloud density Y
env-knob-cloud-density-d = Cloud density
env-knob-cloud-detail-x = Cloud detail X
env-knob-cloud-detail-y = Cloud detail Y
env-knob-cloud-detail-d = Cloud detail
# Where the sun and the moon sit, and how they glow. The two "position" labels
# are the trackballs — one control aiming a whole body — over the azimuth and
# elevation sliders that say the same thing in numbers.
env-knob-sun-position = Sun position
env-knob-moon-position = Moon position
env-knob-sun-azimuth = Sun azimuth
env-knob-sun-elevation = Sun elevation
env-knob-sun-scale = Sun scale
env-knob-glow-focus = Glow focus
env-knob-glow-size = Glow size
env-knob-star-brightness = Star brightness
env-knob-moon-azimuth = Moon azimuth
env-knob-moon-elevation = Moon elevation
env-knob-moon-scale = Moon scale
env-knob-moon-brightness = Moon brightness
env-knob-sun-arc-radians = Sun disc radius
# The atmospheric-density profiles: the same terms for each of the three, so
# the profile's name leads.
env-knob-rayleigh-exp-term = Rayleigh exponential
env-knob-rayleigh-exp-scale = Rayleigh exp. scale
env-knob-rayleigh-linear = Rayleigh linear
env-knob-rayleigh-constant = Rayleigh constant
env-knob-rayleigh-width = Rayleigh max altitude
env-knob-mie-exp-term = Mie exponential
env-knob-mie-exp-scale = Mie exp. scale
env-knob-mie-linear = Mie linear
env-knob-mie-constant = Mie constant
env-knob-mie-anisotropy = Mie anisotropy
env-knob-mie-width = Mie max altitude
env-knob-absorption-exp-term = Absorption exponential
env-knob-absorption-exp-scale = Absorption exp. scale
env-knob-absorption-linear = Absorption linear
env-knob-absorption-constant = Absorption constant
env-knob-absorption-width = Absorption max altitude
env-knob-planet-radius = Planet radius
env-knob-sky-bottom-radius = Atmosphere inner radius
env-knob-sky-top-radius = Atmosphere outer radius
# The water.
env-knob-water-fog-density = Fog density
env-knob-water-underwater-mod = Underwater fog
env-knob-water-fresnel-scale = Fresnel scale
env-knob-water-fresnel-offset = Fresnel offset
env-knob-water-normal-scale-x = Wavelet X
env-knob-water-normal-scale-y = Wavelet Y
env-knob-water-normal-scale-z = Wavelet Z
env-knob-water-scale-above = Refract above
env-knob-water-scale-below = Refract below
env-knob-water-blur = Blur multiplier
env-knob-water-large-wave-x = Large wave X
env-knob-water-large-wave-y = Large wave Y
env-knob-water-small-wave-x = Small wave X
env-knob-water-small-wave-y = Small wave Y

# The curated default setting rows.
quick-prefs-draw-distance = Draw distance
quick-prefs-max-particles = Max particles
quick-prefs-lod-factor = Mesh detail
quick-prefs-quality = Quality preset
quick-prefs-master-volume = Master volume
quick-prefs-friends-only = Show friends only
quick-prefs-avatar-complexity = Max avatar complexity
quick-prefs-hover-height = Hover height
quick-prefs-probe-dynamic = Avatars in reflections

# In-world hover tooltips (viewer-hover-tooltips): the static labels the tip
# box adds around the object / owner data it fetches.
hovertip-loading = Loading…
hovertip-owner = Owner:
hovertip-flag-script = Script
hovertip-flag-physics = Physics
hovertip-flag-touch = Touch
hovertip-flag-money = L$
hovertip-flag-drop-inventory = Drop Inventory
hovertip-flag-phantom = Phantom
hovertip-flag-temporary = Temporary
hovertip-prims = Prims:
hovertip-land-impact = , Land Impact:
hovertip-position = Position:
hovertip-distance = Distance:

# The raw debug-settings editor (viewer-preferences-debug-settings-editor):
# the floater chrome, the list columns, and the detail pane's labels.
debug-settings-title = Debug settings
debug-settings-search-placeholder = Search settings
debug-settings-col-changed = *
debug-settings-col-name = Setting
debug-settings-changed-only = Changed settings only
debug-settings-copy-name = Copy name
debug-settings-type = Type
debug-settings-default = Default
debug-settings-global = Global
debug-settings-account = Account
debug-settings-effective = Effective
debug-settings-scope = Edit scope
debug-settings-scope-global = Global
debug-settings-scope-account = Account
debug-settings-reset = Reset to default
debug-settings-none-selected = Select a setting to inspect and edit it

# The About floater (Help ▸ About): viewer version, system info, credits and
# third-party licenses. The support block itself is deliberately English-only
# (grep-able for support staff), so only the chrome has keys here.
about-title = About
about-tab-info = Info
about-tab-credits = Credits
about-tab-licenses = Licenses
about-intro = Support information about this viewer, the connected grid and the host system. Use Copy to Clipboard when reporting a problem.
about-copy = Copy to Clipboard
about-release-notes = Release Notes
about-credits-intro = sl-client-bevy-viewer is an independent open-source viewer for Second Life and OpenSimulator grids, built from scratch in Rust.
about-credits-protocol = Second Life and the Second Life protocol are by Linden Research, Inc. (Linden Lab). This viewer speaks the same protocols but shares no code with the official viewer.
about-credits-reference = The Firestorm viewer project and the OpenSimulator project served as read-only behavioural references; their source made faithful reimplementation possible.
about-credits-engine = Rendering and UI are built on the Bevy engine and the wider Rust ecosystem — see the Licenses tab for every crate this viewer ships with.

## RLV information hiding (viewer-rlv-enforce-info-hiding): what a hidden place
## reads as under @showloc (rlva_strings.xml's hidden_region, hidden_parcel and
## hidden_generic), and the asset types a refused preview's notice names.
rlv-hidden-region = (Hidden region)
rlv-hidden-parcel = (Hidden parcel)
rlv-hidden-generic = (Hidden)
rlv-view-kind-notecard = notecard
rlv-view-kind-script = script
rlv-view-kind-texture = texture
# Shown in place of the nearby lists while @shownearby holds (blocked_nearby).
rlv-blocked-nearby = Unable to see the presence of nearby avatars due to RLV restrictions

## The RLVa control surface (viewer-rlva-floaters-toggles) — the four windows
## onto the live RLV restriction state, reached from the RLVa menu.

# The RLVa console: type @-commands at your own viewer.
rlv-console-title = RLVa Console
# Empties the console transcript.
rlv-console-clear = Clear

# The Restrictions window: what RLV currently holds over this viewer.
rlv-behaviours-title = RLVa Restrictions
# Its three tabs.
rlv-behaviours-tab-restrictions = Restrictions
rlv-behaviours-tab-exceptions = Exceptions
rlv-behaviours-tab-modifiers = Modifiers
# Copies the whole restriction set to the clipboard, grouped by object.
rlv-behaviours-copy = Copy
# The summary line under the tabs.
rlv-behaviours-count = { $restrictions ->
        [one] { $restrictions } restriction
       *[other] { $restrictions } restrictions
    }, { $exceptions ->
        [one] { $exceptions } exception
       *[other] { $exceptions } exceptions
    }, from { $objects ->
        [one] { $objects } object
       *[other] { $objects } objects
    }
# Shared column headers across the Restrictions window's three tables.
rlv-col-behaviour = Behaviour
rlv-col-issuer = Issued by
rlv-col-option = Option
rlv-col-modifier = Modifier
rlv-col-value = Value
rlv-col-primary = Primary object

# The Locks window: what may not be worn on or taken off.
rlv-locks-title = RLVa Locks
rlv-locks-col-type = Lock
# Which way the lock points: add (nothing new may go here) or rem (what is
# here may not come off); a folder lock also carries its permission and scope.
rlv-locks-col-direction = Direction
rlv-locks-col-target = Target
rlv-locks-col-origin = Held by
rlv-locks-count = { $locks ->
        [one] { $locks } lock in force
       *[other] { $locks } locks in force
    }
# The Lock column's values, one per registry the lock model keeps.
rlv-locks-type-attachment = Attachment
rlv-locks-type-attachment-point = Attachment point
rlv-locks-type-wearable = Wearable layer
rlv-locks-type-folder = Folder

# The Strings window: the canned texts RLVa emits.
rlv-strings-title = RLVa Strings
# Puts the reference's own wording back for the selected string.
rlv-strings-restore = Restore default

# ---------------------------------------------------------------------------
# The menus. Every `MenuCommand::label_key` / `PieAction::label_key` in the
# workspace resolves here: the two primary interaction surfaces are keys like
# everything else, so a translator reaches them without touching Rust.
#
# A surface's keys are grouped under its own heading and named after the
# English wording, so a line moving between menus is a visible diff rather
# than a silent re-use. Two surfaces that happen to share a word (Delete,
# Open, More) keep separate keys on purpose — the same English noun is often
# two different words once translated.
# ---------------------------------------------------------------------------

## The top menu bar (viewer-ui-menu-bar) — `src/menu_bar.rs`.
menu-bar-avatar = Avatar
menu-bar-preferences = Preferences…
menu-bar-inventory = Inventory
menu-bar-now-wearing = Now Wearing...
menu-bar-outfits = Outfits
menu-bar-take-off = Take Off
menu-bar-detach-all = Detach All
menu-bar-detach-hud = HUD
menu-bar-detach-center-2 = Center 2
menu-bar-detach-top-right = Top Right
menu-bar-detach-top = Top
menu-bar-detach-top-left = Top Left
menu-bar-detach-center = Center
menu-bar-detach-bottom-left = Bottom Left
menu-bar-detach-bottom = Bottom
menu-bar-detach-bottom-right = Bottom Right
menu-bar-detach = Detach
menu-bar-detach-right-arm = Right Arm
menu-bar-detach-right-shoulder = Right Shoulder
menu-bar-detach-r-upper-arm = R Upper Arm
menu-bar-detach-r-forearm = R Forearm
menu-bar-detach-right-hand = Right Hand
menu-bar-detach-head = Head
menu-bar-detach-right-ear = Right Ear
menu-bar-detach-right-eyeball = Right Eyeball
menu-bar-detach-skull = Skull
menu-bar-detach-left-eyeball = Left Eyeball
menu-bar-detach-left-ear = Left Ear
menu-bar-detach-nose = Nose
menu-bar-detach-mouth = Mouth
menu-bar-detach-chin = Chin
menu-bar-detach-left-arm = Left Arm
menu-bar-detach-left-shoulder = Left Shoulder
menu-bar-detach-l-upper-arm = L Upper Arm
menu-bar-detach-l-forearm = L Forearm
menu-bar-detach-left-hand = Left Hand
menu-bar-detach-left-leg = Left Leg
menu-bar-detach-left-hip = Left Hip
menu-bar-detach-l-upper-leg = L Upper Leg
menu-bar-detach-l-lower-leg = L Lower Leg
menu-bar-detach-left-foot = Left Foot
menu-bar-detach-torso = Torso
menu-bar-detach-avatar-center = Avatar Center
menu-bar-detach-right-pec = Right Pec
menu-bar-detach-chest = Chest
menu-bar-detach-left-pec = Left Pec
menu-bar-detach-neck = Neck
menu-bar-detach-stomach = Stomach
menu-bar-detach-pelvis = Pelvis
menu-bar-detach-spine = Spine
menu-bar-detach-right-leg = Right Leg
menu-bar-detach-right-hip = Right Hip
menu-bar-detach-r-upper-leg = R Upper Leg
menu-bar-detach-r-lower-leg = R Lower Leg
menu-bar-detach-right-foot = Right Foot
menu-bar-detach-enhanced-skeleton = Enhanced Skeleton
menu-bar-detach-left-ring-finger = Left Ring Finger
menu-bar-detach-right-ring-finger = Right Ring Finger
menu-bar-detach-tail-base = Tail Base
menu-bar-detach-tail-tip = Tail Tip
menu-bar-detach-left-wing = Left Wing
menu-bar-detach-right-wing = Right Wing
menu-bar-detach-jaw = Jaw
menu-bar-detach-alt-left-ear = Alt Left Ear
menu-bar-detach-alt-right-ear = Alt Right Ear
menu-bar-detach-alt-left-eye = Alt Left Eye
menu-bar-detach-alt-right-eye = Alt Right Eye
menu-bar-detach-tongue = Tongue
menu-bar-detach-groin = Groin
menu-bar-detach-left-hind-foot = Left Hind Foot
menu-bar-detach-right-hind-foot = Right Hind Foot
menu-bar-favorite-wearables = Favorite Wearables
menu-bar-experiences = Experiences
menu-bar-buy-currency = Buy L$
menu-bar-money-tracker = Money Tracker
menu-bar-quit = Quit
menu-bar-online-status = Online Status
menu-bar-away = Away
menu-bar-unavailable = Unavailable
menu-bar-autorespond = Autorespond
menu-bar-autorespond-to-non-friends = Autorespond to non-friends
menu-bar-reject-teleport-offers-and-requests = Reject teleport offers and requests
menu-bar-reject-all-group-invites = Reject all group invites
menu-bar-reject-all-friendship-requests = Reject all friendship requests
menu-bar-comm = Comm
menu-bar-conversations = Conversations
menu-bar-friends = Friends
menu-bar-groups = Groups
menu-bar-block-list = Block List
menu-bar-gestures = Gestures
menu-bar-day-cycle = Day Cycle
menu-bar-sunrise = Sunrise
menu-bar-midday = Midday
menu-bar-sunset = Sunset
menu-bar-midnight = Midnight
menu-bar-legacy = Legacy
menu-bar-modern = Modern
menu-bar-bulk-import = Bulk Import
menu-bar-days = Days…
menu-bar-skies = Skies…
menu-bar-water = Water…
menu-bar-environment = Environment
menu-bar-use-shared-environment = Use Shared Environment
menu-bar-personal-lighting = Personal Lighting…
menu-bar-pause-clouds = Pause Clouds
menu-bar-my-environments = My Environments…
menu-bar-photo-and-video = Photo and Video
menu-bar-phototools = Phototools…
menu-bar-360-snapshot = 360° Snapshot…
menu-bar-world = World
menu-bar-resync-animations = Resync Animations
menu-bar-teleport-history = Teleport History…
menu-bar-places = Places…
menu-bar-landmark-here = Landmark This Place…
menu-bar-set-home = Set Home to Here
menu-bar-teleport-home = Teleport Home
menu-bar-mini-map = Mini-Map
menu-bar-radar = Radar
menu-bar-world-map = World Map
menu-bar-property-lines = Property Lines
menu-bar-land-owners = Land Owners
menu-bar-about-land = About Land…
menu-bar-place-profile = Place Profile…
menu-bar-region-estate = Region / Estate…
menu-bar-buy-land = Buy This Land
menu-bar-animation-explorer = Animation Explorer…
menu-bar-asset-blacklist = Asset Blacklist…
menu-bar-avatar-render-settings = Avatar Render Settings…
menu-bar-show-friends-only = Show Friends Only
menu-bar-build = Build
menu-bar-build-tools = Build Tools
menu-bar-undo = Undo
menu-bar-redo = Redo
menu-bar-link = Link
menu-bar-unlink = Unlink
menu-bar-content = Content
menu-bar-search = Search…
menu-bar-web-browser = Web Browser
menu-bar-help = Help
menu-bar-about = About…
menu-bar-shortcuts = Shortcuts
menu-bar-joystick-flycam = Joystick Flycam
menu-bar-movement = Movement
menu-bar-sit-down = Sit Down
menu-bar-stand-up = Stand Up
menu-bar-face-nearest-avatar = Face nearest avatar
menu-bar-avatar-alignment = Avatar alignment
menu-bar-avatar-health = Avatar Health
menu-bar-stop-animations = Stop Avatar Animations
menu-bar-stop-animations-revoke = Stop Avatar Animations & Revoke Permissions
menu-bar-undeform-avatar = Undeform Avatar
menu-bar-reset-skeleton = Reset skeleton
menu-bar-reset-skeleton-animations = Reset skeleton and animations
menu-bar-rebake = Force Appearance Update (Rebake)
menu-bar-refresh-attachments = Refresh Attachments
menu-bar-advanced = Advanced
# Advanced ▸ Avatar, the reference's Develop ▸ Avatar debugging tools.
menu-bar-avatar-debug = Avatar
menu-bar-grab-baked = Grab Baked Texture
menu-bar-grab-iris = Iris
menu-bar-grab-head = Head
menu-bar-grab-upper = Upper Body
menu-bar-grab-lower = Lower Body
menu-bar-grab-skirt = Skirt
menu-bar-character-tests = Character Tests
menu-bar-appearance-to-xml = Appearance To XML
menu-bar-toggle-character-geometry = Toggle Character Geometry
menu-bar-test-male = Test Male
menu-bar-test-female = Test Female
menu-bar-allow-select-avatar = Allow Select Avatar
menu-bar-animation-speed = Animation Speed
menu-bar-animations-faster = All Animations 10% Faster
menu-bar-animations-slower = All Animations 10% Slower
menu-bar-animations-reset-speed = Reset All Animation Speed
menu-bar-slow-motion = Slow Motion Animations
menu-bar-force-params-default = Force Params to Default
menu-bar-animation-info = Animation Info
menu-bar-debug-avatar-textures = Debug Avatar Textures
menu-bar-dump-local-textures = Dump Local Textures
menu-bar-script-errors = Script Errors…
menu-bar-debug-settings = Debug settings…
menu-bar-collect-protocol-diagnostics = Collect Protocol Diagnostics
menu-bar-debug = Debug
menu-bar-show-debug-messages = Show Debug Messages
menu-bar-hide-unset-or-duplicate-messages = Hide Unset or Duplicate Messages
menu-bar-show-assertion-failures = Show Assertion Failures
menu-bar-hide-locked-layers = Hide Locked Layers
menu-bar-hide-locked-attachments = Hide Locked Attachments
menu-bar-hide-locked-inventory = Hide Locked Inventory
menu-bar-enable-legacy-naming = Enable Legacy Naming
menu-bar-enable-shared-wear = Enable Shared Wear
menu-bar-rename-shared-items-on-wear = Rename Shared Items on Wear
menu-bar-locks = Locks…
menu-bar-rlva = RLVa
menu-bar-enable-rlva = Enable RLVa
menu-bar-allow-ooc-chat = Allow OOC Chat
menu-bar-show-filtered-chat = Show Filtered Chat
menu-bar-show-redirected-chat-typing = Show Redirected Chat Typing
menu-bar-split-long-redirected-chat = Split Long Redirected Chat
menu-bar-allow-temporary-attachments = Allow Temporary Attachments
menu-bar-forbid-give-to-rlv = Forbid Give to #RLV
menu-bar-wear-replaces-unlocked = Wear Replaces Unlocked
menu-bar-console = Console…
menu-bar-restrictions = Restrictions…
menu-bar-strings = Strings…

## The inventory window's gear menu (viewer-inventory-*).
menu-inventory-gear = ⚙
menu-inventory-new-inventory-window = New Inventory Window
menu-inventory-gallery-view = Gallery View
menu-inventory-sort-by-name = Sort by Name
menu-inventory-sort-by-most-recent = Sort by Most Recent
menu-inventory-sort-folders-always-by-name = Sort Folders Always by Name
menu-inventory-sort-system-folders-to-top = Sort System Folders to Top
menu-inventory-show-filters = Show Filters...
menu-inventory-reset-filters = Reset Filters
menu-inventory-expand-all-folders = Expand All Folders
menu-inventory-collapse-all-folders = Collapse All Folders
menu-inventory-empty-lost-and-found = Empty Lost And Found
menu-inventory-save-texture-as = Save Texture As
menu-inventory-share = Share
menu-inventory-find-original = Find Original
menu-inventory-find-all-links = Find All Links
menu-inventory-replace-links = Replace Links
menu-inventory-show-links = Show Links
menu-inventory-show-only-links = Show Only Links
menu-inventory-hide-links = Hide Links
menu-inventory-empty-trash = Empty Trash

## The inventory's + / folder / item menus (viewer-inventory-actions).
menu-inv-new-clothes = New Clothes
menu-inv-new-shirt = New Shirt
menu-inv-new-pants = New Pants
menu-inv-new-shoes = New Shoes
menu-inv-new-socks = New Socks
menu-inv-new-jacket = New Jacket
menu-inv-new-skirt = New Skirt
menu-inv-new-gloves = New Gloves
menu-inv-new-undershirt = New Undershirt
menu-inv-new-underpants = New Underpants
menu-inv-new-alpha-mask = New Alpha Mask
menu-inv-new-tattoo = New Tattoo
menu-inv-new-universal = New Universal
menu-inv-new-physics = New Physics
menu-inv-new-body-parts = New Body Parts
menu-inv-new-shape = New Shape
menu-inv-new-skin = New Skin
menu-inv-new-hair = New Hair
menu-inv-new-eyes = New Eyes
menu-inv-upload = Upload
menu-inv-image = Image...
menu-inv-sound = Sound...
menu-inv-animation = Animation...
menu-inv-model = Model...
menu-inv-material = Material...
menu-inv-bulk = Bulk...
menu-inv-new-settings = New Settings
menu-inv-new-sky = New Sky
menu-inv-new-water = New Water
menu-inv-new-day-cycle = New Day Cycle
menu-inv-add-button = +
menu-inv-new-folder = New Folder
menu-inv-new-script = New Script
menu-inv-new-notecard = New Notecard
menu-inv-new-gesture = New Gesture
menu-inv-new-material = New Material
menu-inv-shop = Shop...
menu-inv-attach-to = Attach To
menu-inv-chest-1 = Chest (1)
menu-inv-skull-2 = Skull (2)
menu-inv-left-shoulder-3 = Left Shoulder (3)
menu-inv-right-shoulder-4 = Right Shoulder (4)
menu-inv-left-hand-5 = Left Hand (5)
menu-inv-right-hand-6 = Right Hand (6)
menu-inv-left-foot-7 = Left Foot (7)
menu-inv-right-foot-8 = Right Foot (8)
menu-inv-spine-9 = Spine (9)
menu-inv-pelvis-10 = Pelvis (10)
menu-inv-mouth-11 = Mouth (11)
menu-inv-chin-12 = Chin (12)
menu-inv-left-ear-13 = Left Ear (13)
menu-inv-right-ear-14 = Right Ear (14)
menu-inv-left-eyeball-15 = Left Eyeball (15)
menu-inv-right-eyeball-16 = Right Eyeball (16)
menu-inv-nose-17 = Nose (17)
menu-inv-r-upper-arm-18 = R Upper Arm (18)
menu-inv-r-forearm-19 = R Forearm (19)
menu-inv-l-upper-arm-20 = L Upper Arm (20)
menu-inv-l-forearm-21 = L Forearm (21)
menu-inv-right-hip-22 = Right Hip (22)
menu-inv-r-upper-leg-23 = R Upper Leg (23)
menu-inv-r-lower-leg-24 = R Lower Leg (24)
menu-inv-left-hip-25 = Left Hip (25)
menu-inv-l-upper-leg-26 = L Upper Leg (26)
menu-inv-l-lower-leg-27 = L Lower Leg (27)
menu-inv-stomach-28 = Stomach (28)
menu-inv-left-pec-29 = Left Pec (29)
menu-inv-right-pec-30 = Right Pec (30)
menu-inv-neck-39 = Neck (39)
menu-inv-avatar-center-40 = Avatar Center (40)
menu-inv-left-ring-finger-41 = Left Ring Finger (41)
menu-inv-right-ring-finger-42 = Right Ring Finger (42)
menu-inv-tail-base-43 = Tail Base (43)
menu-inv-tail-tip-44 = Tail Tip (44)
menu-inv-left-wing-45 = Left Wing (45)
menu-inv-right-wing-46 = Right Wing (46)
menu-inv-jaw-47 = Jaw (47)
menu-inv-alt-left-ear-48 = Alt Left Ear (48)
menu-inv-alt-right-ear-49 = Alt Right Ear (49)
menu-inv-alt-left-eye-50 = Alt Left Eye (50)
menu-inv-alt-right-eye-51 = Alt Right Eye (51)
menu-inv-tongue-52 = Tongue (52)
menu-inv-groin-53 = Groin (53)
menu-inv-left-hind-foot-54 = Left Hind Foot (54)
menu-inv-right-hind-foot-55 = Right Hind Foot (55)
menu-inv-attach-to-hud = Attach To HUD
menu-inv-center-2 = Center 2
menu-inv-top-right = Top Right
menu-inv-top = Top
menu-inv-top-left = Top Left
menu-inv-center = Center
menu-inv-bottom-left = Bottom Left
menu-inv-bottom = Bottom
menu-inv-bottom-right = Bottom Right
menu-inv-folder = Folder
menu-inv-share = Share
menu-inv-empty-trash = Empty Trash
menu-inv-empty-lost-and-found = Empty Lost And Found
menu-inv-cleanup-broken-links = Cleanup broken Links
menu-inv-replace-current-outfit = Replace Current Outfit
menu-inv-add-to-current-outfit = Add To Current Outfit
menu-inv-remove-from-current-outfit = Remove From Current Outfit
menu-inv-start-conference-chat = Start Conference Chat
menu-inv-rename = Rename
menu-inv-cut = Cut
menu-inv-copy = Copy
menu-inv-paste = Paste
menu-inv-paste-as-link = Paste As Link
menu-inv-delete = Delete
menu-inv-purge-item = Purge Item
menu-inv-restore-item = Restore Item
menu-inv-item = Item
menu-inv-open = Open
menu-inv-properties = Properties
menu-inv-show-in-main-view = Show in Main view
menu-inv-copy-asset-uuid = Copy Asset UUID
menu-inv-send-with-autoresponses = Send with Autoresponses
menu-inv-teleport = Teleport
menu-inv-about-landmark = About Landmark
menu-inv-show-on-map = Show on Map
menu-inv-play = Play
menu-inv-play-inworld = Play Inworld
menu-inv-play-locally = Play Locally
menu-inv-send-instant-message = Send Instant Message
menu-inv-offer-teleport = Offer Teleport...
menu-inv-activate = Activate
menu-inv-deactivate = Deactivate
menu-inv-save-as = Save As
menu-inv-wear = Wear
menu-inv-add = Add
menu-inv-take-off = Take Off
menu-inv-edit = Edit
menu-inv-touch = Touch
menu-inv-restore-to-last-position = Restore to Last Position
menu-inv-detach-from-yourself = Detach From Yourself
menu-inv-add-favorite = Add to Wearable Favorites
menu-inv-apply-only-to-myself = Apply Only To Myself
menu-inv-apply-to-parcel = Apply To Parcel

## The mini-map's context menu (viewer-minimap-menu).
menu-minimap-mark = Mark
menu-minimap-mark-red = Mark Red
menu-minimap-mark-green = Mark Green
menu-minimap-mark-blue = Mark Blue
menu-minimap-mark-purple = Mark Purple
menu-minimap-mark-light-yellow = Mark Light Yellow
menu-minimap-clear-mark = Clear Mark
menu-minimap-clear-all-marks = Clear All Marks
menu-minimap-more-options = More Options
menu-minimap-im = IM
menu-minimap-add-friend = Add Friend
menu-minimap-add-to-set = Add to Set
menu-minimap-offer-teleport = Offer Teleport
menu-minimap-block = Block
menu-minimap-zoom = Zoom
menu-minimap-very-close = Very Close
menu-minimap-close = Close
menu-minimap-medium = Medium
menu-minimap-far = Far
menu-minimap-show = Show
menu-minimap-objects = Objects
menu-minimap-physical-objects = Physical Objects
menu-minimap-scripted-objects = Scripted Objects
menu-minimap-temp-on-rez-objects = Temp-on-rez Objects
menu-minimap-property-lines = Property Lines
menu-minimap-parcels-for-sale = Parcels for Sale
menu-minimap-chat-distance-rings = Chat Distance Rings
menu-minimap-show-rings = Show Rings
menu-minimap-whisper-range = Whisper Range
menu-minimap-chat-range = Chat Range
menu-minimap-shout-range = Shout Range
menu-minimap-minimap = Minimap
menu-minimap-view-profile = View Profile
menu-minimap-view-profiles = View Profiles
menu-minimap-start-tracking = Start Tracking
menu-minimap-stop-tracking = Stop Tracking
menu-minimap-north-at-top = North at Top
menu-minimap-camera-at-top = Camera at Top
menu-minimap-auto-center-map = Auto-center Map
menu-minimap-re-center-map = Re-center Map

## The world map's context menu (viewer-world-map-menu).
menu-world-map-show = Show
menu-world-map-people = People
menu-world-map-telehubs = Telehubs
menu-world-map-land-for-sale = Land for Sale
menu-world-map-events = Events
menu-world-map-moderate-events = Moderate Events
menu-world-map-adult-events = Adult Events
menu-world-map-region-names = Region Names
menu-world-map-zoom = Zoom
menu-world-map-close = Close
menu-world-map-medium = Medium
menu-world-map-far = Far
menu-world-map-whole-grid = Whole Grid
menu-world-map-world-map = World Map
menu-world-map-center-on-me = Center on Me

## The avatar radar's row menu (viewer-radar-menu).
menu-radar-mark = Mark
menu-radar-mark-red = Mark Red
menu-radar-mark-green = Mark Green
menu-radar-mark-blue = Mark Blue
menu-radar-mark-purple = Mark Purple
menu-radar-mark-light-yellow = Mark Light Yellow
menu-radar-clear-mark = Clear Mark
menu-radar-clear-all-marks = Clear All Marks
menu-radar-render-settings = Render Settings
menu-radar-render-normally = Render Normally
menu-radar-do-not-render = Do Not Render
menu-radar-render-fully = Render Fully
menu-radar-radar = Radar
menu-radar-view-profile = View Profile
menu-radar-im = IM
menu-radar-start-tracking = Start Tracking
menu-radar-stop-tracking = Stop Tracking
menu-radar-face-towards = Face towards avatar
menu-radar-teleport-to = Teleport To
menu-radar-offer-teleport = Offer Teleport
menu-radar-add-friend = Add Friend
menu-radar-remove-friend = Remove Friend
menu-radar-add-to-set = Add to Set
menu-radar-block = Block
menu-radar-unblock = Unblock
menu-radar-derender = Derender
menu-radar-derender-blacklist = Derender + Blacklist
menu-radar-view-profiles = View Profiles
menu-radar-add-friends = Add Friends
menu-radar-remove-friends = Remove Friends

## The moderation entries every avatar menu shares, and what "all estates"
## stands for in the estate ban's dialog (viewer-avatar-moderation-actions).
menu-moderate-freeze = Freeze
menu-moderate-parcel-eject = Parcel Eject
menu-moderate-estate-kick = Estate Kick
menu-moderate-estate-teleport-home = Estate Teleport Home
menu-moderate-estate-ban = Estate Ban
moderation-all-estates = all estates
moderation-all-estates-you-own = all estates that you own
moderation-all-estates-owned-by = all estates owned by { $owner }
moderation-all-estates-you-manage = all estates that you manage for { $owner }

## The block list's row menu (viewer-people-blocked).
menu-blocked-blocked = Blocked
menu-blocked-unblock = Unblock
menu-blocked-block-text = Block Text
menu-blocked-block-voice = Block Voice
menu-blocked-block-particles = Block Particles
menu-blocked-block-object-sounds = Block Object Sounds
menu-blocked-profile = Profile...

## My Environments' row menu (viewer-my-environments).
menu-my-env-environment = Environment
menu-my-env-edit = Edit
menu-my-env-apply-only-to-myself = Apply Only To Myself
menu-my-env-copy-uuid = Copy UUID
menu-my-env-delete = Delete

## The avatar pie menus (viewer-avatar-context-menu).
pie-avatar-mute = Mute
pie-avatar-mute-particle-owner = Mute Particle Owner
pie-avatar-add = Add
pie-avatar-add-as-friend = Add as Friend
pie-avatar-add-to-set = Add to Set
pie-avatar-set-alias = Set Alias
pie-avatar-more = More
pie-avatar-textures = Textures
pie-avatar-script-info = Script Info
pie-avatar-call = Call
pie-avatar-zoom-in = Zoom In
pie-avatar-tex-refresh = Tex Refresh
pie-avatar-freeze = Freeze
pie-avatar-give-card = Give Card
pie-avatar-invite-to-group = Invite to Group
pie-avatar-face-towards = Face Towards
pie-avatar-eject = Eject
pie-avatar-render = Render
pie-avatar-fully = Fully
pie-avatar-normally = Normally
pie-avatar-never = Never
pie-avatar-derender = Derender
pie-avatar-blacklist = Blacklist
pie-avatar-temporary = Temporary
pie-avatar-avatar = Avatar
pie-avatar-profile = Profile
pie-avatar-go-to = Go To
pie-avatar-report = Report
pie-avatar-pay = Pay
pie-avatar-im = IM
pie-avatar-clothes = Clothes
pie-avatar-shirt = Shirt
pie-avatar-pants = Pants
pie-avatar-shoes = Shoes
pie-avatar-socks = Socks
pie-avatar-jacket = Jacket
pie-avatar-gloves = Gloves
pie-avatar-skirt = Skirt
pie-avatar-take-off = Take Off
pie-avatar-detach-hud = Detach HUD
pie-avatar-detach = Detach
pie-avatar-detach-all = Detach All
pie-avatar-reset = Reset
pie-avatar-skeleton-and-animations = Skeleton & Animations
pie-avatar-skeleton = Skeleton
pie-avatar-mesh-lod = Mesh LOD
pie-avatar-appearance = Appearance
pie-avatar-edit-shape = Edit Shape
pie-avatar-texture-refresh = Texture Refresh
pie-avatar-edit-outfit = Edit Outfit
pie-avatar-dump-xml = Dump XML
pie-avatar-hover-height = Hover Height
pie-avatar-self = Self
pie-avatar-groups = Groups
pie-avatar-sit-down = Sit Down
pie-avatar-stand-up = Stand Up
pie-avatar-gestures = Gestures

## The attachment pie menus (viewer-attachment-context-menu).
pie-attachment-derender = Derender
pie-attachment-temporary = Temporary
pie-attachment-blacklist = Blacklist
pie-attachment-save-as = Save As
pie-attachment-backup = Backup
pie-attachment-collada = Collada
pie-attachment-more = More
pie-attachment-tex-refresh = Tex Refresh
pie-attachment-script-info = Script Info
pie-attachment-touch = Touch
pie-attachment-show-in-inv = Show in Inv.
pie-attachment-inspect = Inspect
pie-attachment-textures = Textures
pie-attachment-appearance = Appearance
pie-attachment-edit-shape = Edit Shape
pie-attachment-edit-outfit = Edit Outfit
pie-attachment-dump-xml = Dump XML
pie-attachment-hover-height = Hover Height
pie-attachment-attachment = Attachment
pie-attachment-profile = Profile
pie-attachment-drop = Drop
pie-attachment-sit-here = Sit Here
pie-attachment-stand-up = Stand Up
pie-attachment-detach = Detach
pie-attachment-gestures = Gestures
pie-attachment-edit = Edit
pie-attachment-add = Add
pie-attachment-add-as-friend = Add as Friend
pie-attachment-add-to-set = Add to Set
pie-attachment-display = Display
pie-attachment-normally = Normally
pie-attachment-never = Never
pie-attachment-fully = Fully
pie-attachment-call = Call
pie-attachment-zoom-in = Zoom In
pie-attachment-freeze = Freeze
pie-attachment-give-card = Give Card
pie-attachment-invite-to-group = Invite to Group
pie-attachment-face-towards = Face Towards
pie-attachment-eject = Eject
pie-attachment-avatar = Avatar
pie-attachment-go-to = Go To
pie-attachment-report = Report
pie-attachment-pay = Pay
pie-attachment-im = IM

## The object pie menus (viewer-object-context-menu).
pie-object-take = Take
pie-object-copies-separately = Copies: Separately
pie-object-take-copy = Take Copy
pie-object-take-combined = Take: Combined
pie-object-copy-combined = Copy: Combined
pie-object-take-separately = Take: Separately
pie-object-attach-hud = Attach HUD
pie-object-more = More
pie-object-alt-r-ear = Alt R Ear
pie-object-alt-r-eye = Alt R Eye
pie-object-tongue = Tongue
pie-object-alt-l-eye = Alt L Eye
pie-object-alt-l-ear = Alt L Ear
pie-object-l-ring-finger = L Ring Finger
pie-object-jaw = Jaw
pie-object-r-ring-finger = R Ring Finger
pie-object-ext-skeleton = Ext. Skeleton
pie-object-right-wing = Right Wing
pie-object-groin = Groin
pie-object-tail-base = Tail Base
pie-object-tail-tip = Tail Tip
pie-object-left-wing = Left Wing
pie-object-l-hind-foot = L Hind Foot
pie-object-r-hind-foot = R Hind Foot
pie-object-attach = Attach
pie-object-right-arm = Right Arm
pie-object-right-shoulder = Right Shoulder
pie-object-r-upper-arm = R Upper Arm
pie-object-r-forearm = R Forearm
pie-object-right-hand = Right Hand
pie-object-head = Head
pie-object-right-ear = Right Ear
pie-object-right-eyeball = Right Eyeball
pie-object-skull = Skull
pie-object-left-eyeball = Left Eyeball
pie-object-left-ear = Left Ear
pie-object-nose = Nose
pie-object-mouth = Mouth
pie-object-chin = Chin
pie-object-left-arm = Left Arm
pie-object-left-shoulder = Left Shoulder
pie-object-l-upper-arm = L Upper Arm
pie-object-l-forearm = L Forearm
pie-object-left-hand = Left Hand
pie-object-left-leg = Left Leg
pie-object-left-hip = Left Hip
pie-object-l-upper-leg = L Upper Leg
pie-object-l-lower-leg = L Lower Leg
pie-object-left-foot = Left Foot
pie-object-torso = Torso
pie-object-avatar-center = Avatar Center
pie-object-right-pec = Right Pec
pie-object-chest = Chest
pie-object-left-pec = Left Pec
pie-object-neck = Neck
pie-object-stomach = Stomach
pie-object-pelvis = Pelvis
pie-object-spine = Spine
pie-object-right-leg = Right Leg
pie-object-right-hip = Right Hip
pie-object-r-upper-leg = R Upper Leg
pie-object-r-lower-leg = R Lower Leg
pie-object-right-foot = Right Foot
pie-object-center-2 = Center 2
pie-object-top-right = Top Right
pie-object-top = Top
pie-object-top-left = Top Left
pie-object-center = Center
pie-object-bottom-left = Bottom Left
pie-object-bottom = Bottom
pie-object-bottom-right = Bottom Right
pie-object-reset = Reset
pie-object-tex-refresh = Tex Refresh
pie-object-skeleton = Skeleton
pie-object-derender = Derender
pie-object-blacklist = Blacklist
pie-object-temporary = Temporary
pie-object-save-as = Save As
pie-object-backup = Backup
pie-object-collada = Collada
pie-object-dump-xml = Dump XML
pie-object-pathfinding = Pathfinding
pie-object-show-in-linksets = Show in Linksets
pie-object-show-in-characters = Show in Characters
pie-object-mute = Mute
pie-object-part-owner = Part. Owner
pie-object-scripts = Scripts
pie-object-compile-mono = Compile (Mono)
pie-object-compile-lsl = Compile (LSL)
pie-object-reset-scripts = Reset Scripts
pie-object-run-scripts = Run Scripts
pie-object-stop-scripts = Stop Scripts
pie-object-remove-scripts = Remove Scripts
pie-object-script-info = Script Info
pie-object-report = Report
pie-object-inspect = Inspect
pie-object-delete = Delete
pie-object-wear = Wear
pie-object-return = Return
pie-object-buy = Buy
pie-object-object = Object
pie-object-open = Open
pie-object-create = Create
pie-object-touch = Touch
pie-object-sit-here = Sit Here
pie-object-stand-up = Stand Up
pie-object-pay = Pay
pie-object-edit = Edit

## The land pie menu (viewer-land-context-menu).
pie-land-land = Land
pie-land-about-land = About Land...
pie-land-create = Create
pie-land-go-here = Go Here
pie-land-sit-here = Sit Here
pie-land-mute-part-own = Mute Part. Own.
pie-land-buy-pass = Buy Pass
pie-land-edit-terrain = Edit Terrain
pie-land-buy-this-land = Buy This Land

## The line-menu widget's gallery fixture (`menu::FIXTURE_MENU_BAR`).
menu-fixture-environment = Environment
menu-fixture-sunrise = Sunrise
menu-fixture-midday = Midday
menu-fixture-sunset = Sunset
menu-fixture-avatar = Avatar
menu-fixture-inventory = Inventory
menu-fixture-appearance = Appearance
menu-fixture-fly = Fly
menu-fixture-sit-down = Sit Down
menu-fixture-quit = Quit
menu-fixture-world = World
menu-fixture-mini-map = Mini-Map
menu-fixture-teleport-home = Teleport Home
menu-fixture-region-debug-console = Region Debug Console

## The pie widget's gallery fixture (`pie_menu::FIXTURE_PIE`).
pie-fixture-about-land = About Land
pie-fixture-buy-land = Buy Land
pie-fixture-land = Land
pie-fixture-manage = Manage
pie-fixture-take-copy = Take Copy
pie-fixture-object = Object
pie-fixture-touch = Touch
pie-fixture-stand-up = Stand Up
pie-fixture-sit-here = Sit Here
pie-fixture-edit = Edit
pie-fixture-open = Open

# ---------------------------------------------------------------------------
# Settings descriptions. Every `ViewerSettings::register_in` names one of these
# keys instead of an English sentence; `i18n::apply_setting_descriptions`
# resolves it into the settings store, from where the raw settings editor draws
# it and the TOML writer places it above the value in the user's own file. So a
# translated viewer writes a settings file a reader of that language can read.
#
# The key is the setting's own name (`setting-desc-<Name>`) wherever a setting
# has one; a family whose names are built at runtime — one per floater, per
# audio bus, per notification — shares a single key, since one sentence
# describes every member.
# ---------------------------------------------------------------------------

setting-desc-AfkTimeoutSeconds = Seconds of inactivity before going away automatically (0 = never)
setting-desc-AllowSelectAvatar = Let the build tools select avatars and move or turn them, in this viewer only (the grid is not told and keeps the avatar where it is); not saved
setting-desc-AllowTapTapHoldRun = Double-tap and hold a walk key to run
setting-desc-ApplyColorImmediately = Hand a colour to whatever is being tinted while it is being picked
setting-desc-AssetCacheSizeMb = Size ceiling in MB for each asset disk cache (takes effect on restart)
setting-desc-AudioLevelWind = How much of the region's own wind the wind noise carries while flying (the agent's motion is always heard in full)
setting-desc-AudioOutputDevice = The audio output device, by name (empty: the system default)
setting-desc-AvatarAlignMini = Open the compass in its small form instead of the full one
setting-desc-AutoAcceptNewInventory = Silently accept inventory offers into the type-appropriate folder
setting-desc-AutoLeveling = Ease the flycam horizon back to level
setting-desc-AutomaticFly = Take off by holding the jump key (landing by holding crouch stays on)
setting-desc-AutorespondMode = Answer incoming IMs with the autorespond reply
setting-desc-AutorespondNonFriendsMode = Answer incoming IMs from non-friends with the autorespond reply
setting-desc-AutorespondNonFriendsResponse = The automatic reply sent to non-friends' IMs while in autorespond-to-non-friends mode
setting-desc-AutorespondResponse = The automatic reply sent to IMs while in autorespond mode
setting-desc-AutoresponseItemUUID = The inventory item sent with every autoresponse (item id; empty = none)
setting-desc-AvatarFeathering = Avatar-motion feathering (less is softer)
setting-desc-AvatarHoverOffsetZ = How far, in metres, your avatar is raised above the ground, or sunk into it below zero
setting-desc-AvatarSitOnAway = Sit the avatar down while away, standing back up on return
setting-desc-AvatarTurnRate = How fast the left / right keys turn the avatar, radians per second
setting-desc-AwayAvatarResponse = The automatic reply sent to IMs while away
setting-desc-BubbleOpacity = Opacity of the name-tag backdrop bubble
setting-desc-BusyResponse = The automatic reply sent to IMs while in Do Not Disturb mode
setting-desc-CacheLocation = Custom cache directory; empty = the platform default (takes effect on restart)
setting-desc-CameraAngle = World camera vertical field of view in radians
setting-desc-CameraMaxDistance = Farthest the third-person camera zooms from the avatar, in metres
setting-desc-CameraOffsetScale = Multiplier on the third-person camera's distance from the avatar
setting-desc-CameraSmoothingHalfLife = Camera smoothing half-life in seconds; 0 disables the smoothing
setting-desc-ChatColorFriends = Chat colour of friends' lines, in nearby chat, IMs and chat bubbles (skin --chat-friends)
setting-desc-ChatColorLinden = Chat colour of Lindens' lines (skin --chat-linden)
setting-desc-ChatColorMuted = Chat colour of a blocked resident's lines still in a transcript (skin --chat-muted)
setting-desc-ChatColorIm = Colour of instant-message and group-chat lines (skin --chat-im)
setting-desc-ChatColorObjects = Chat colour of object chat (skin --chat-objects)
setting-desc-ChatColorOthers = Chat colour of other avatars' lines (skin --chat-others)
setting-desc-ChatColorSelf = Chat colour of my own lines (RGB override of the skin's --chat-self)
setting-desc-ChatColorSystem = Colour of system and viewer-notice chat lines (skin --chat-system)
setting-desc-ChatColorScriptError = Colour of script errors and warnings in nearby chat (skin --chat-script-error)
setting-desc-ChatFontSize = Chat text size: 0 = small, 1 = medium, 2 = large
setting-desc-ChatLogLocation = Custom chat-log directory; empty = the platform default (takes effect on restart)
setting-desc-ChatOnlineNotification = Show a toast when a friend comes online or goes offline
setting-desc-ChatOverlayMaxLines = The most nearby-chat overlay lines shown at once
setting-desc-ClientTagsVisibility = Client tags on name tags (OpenSim only): 0 none, 1 viewers known by their tag, 2 the downloaded list too (not carried, so as 1), 3 every self-declared viewer name
setting-desc-ColorClientTags = How a client tag colours its name tag: 0 never, 1 per viewer, 2 per tag, 3 the viewer's own colour
setting-desc-CollectProtocolDiagnostics = Collect protocol diagnostics (decode failures, unhandled messages, unknown capability events, missing replies) and report them to the log. Costs a little per inbound message; turn it off to run the session lean
setting-desc-ColorByDistance = Tint whole name tags by chat range (whisper/say/shout)
setting-desc-ContactSetsColorizeChat = Colour what a resident says — in nearby chat, IMs and their chat bubble — with the colour of their contact set
setting-desc-ContactSetsColorizeNameTag = Colour a resident's name tag with the colour of their contact set
setting-desc-ContactSetsNotificationToast = Show that toast for contact sets marked to notify, even when the above is off
setting-desc-ConversationLogRetentionDays = Days an inactive conversation stays in conversation.log
setting-desc-DebugSettingsHideDefault = Show only settings with an override in the debug-settings editor
setting-desc-DemoBindingFlag = Demo bound flag
setting-desc-DemoBindingLevel = Demo bound level
setting-desc-DontIgnoreAdHocFromFriends = Exempt friends from the ad-hoc conference rejection
setting-desc-DontRejectTeleportOffersFromFriends = Exempt friends from the teleport-offer rejection
setting-desc-DoubleClickAction = In-world double-click action: 0 nothing, 1 teleport, 2 walk (autopilot)
setting-desc-EnableCollisionSounds = Play the sound the grid sends when physical objects collide
setting-desc-EnvironmentManualTransitionTime = Seconds to blend between sky/water settings when the environment is changed by hand. 0 is immediate.
setting-desc-EnvironmentPersistAcrossLogin = Restore the personal (local) environment at the next login.
setting-desc-EnvironmentRepeatedTogglesShared = Picking the environment preset that is already pinned reverts to the shared (region) environment.
setting-desc-ExperienceLogDays = How many days of experience events to keep in the per-account log (0 keeps none, 14 is the reference's maximum)
setting-desc-ExperienceSearchMaturity = The highest content rating experience search results may carry (13 General, 21 Moderate, 42 Adult)
setting-desc-FSAllowDoubleClickOnScriptedObjects = Let a double-click teleport land on an object that takes a click itself (a touch script, or a click action other than sit)
setting-desc-FSAnnounceIncomingIM = Open an IM and announce it as soon as the sender starts typing, before the message arrives
setting-desc-FSBlockClickSit = Keep a left click on an object set to sit from seating the avatar; the click touches it instead, where a script listens for touches
setting-desc-FSBrowserHomePage = The page a web browser window opened without an address shows
setting-desc-FSConfirmPayments = Ask for confirmation before a payment above the confirmation threshold goes out
setting-desc-FSPaymentConfirmationThreshold = The amount in L$ above which a payment asks for confirmation first
setting-desc-FSAlwaysTrackPayments = Always track payments, even if the money tracker is closed
setting-desc-FSGesturesEnabled = Fire gestures from their chat triggers and play them; switched off, a trigger is said as typed and nothing plays
setting-desc-UseAO = Replace the own avatar's standard animations with the playing Animation Overrider set
setting-desc-UseAOStands = Let the Animation Overrider play its stands; switching the overrider on turns this on again
setting-desc-PauseAO = Hold the Animation Overrider off while it stays switched on, as a scripted attachment asks through the LSL bridge
setting-desc-UseFullAOInterface = Show the Animation Overrider window with its full editing interface rather than the small one
setting-desc-LockAOFolders = Protect the #AO folder in the inventory from being changed by hand
setting-desc-FSCurrentAOState = The Animation Overrider set last playing and each state's current animation, restored at login
setting-desc-OutfitListFilterFullList = Show an outfit whole in the Appearance window when the filter matches any of it; switched off, only the matching items are shown
setting-desc-FSOutfitListSortOrder = How the Appearance window sorts the outfits, as bits: 1 puts the favorites first (not used yet), 2 sorts newest first instead of by name
setting-desc-FSWearableFavoritesSortOrder = How the Favorite Wearables window sorts: 0 by name, 1 newest first, 2 by type and clothing layer, 3 by type and name
setting-desc-LockWearableFavoritesFolders = Protect the #Wearable Favorites folder in the inventory from being changed by hand
setting-desc-LandmarksSortedByDate = List the landmarks in the Places window newest first; switched off, by name
setting-desc-FSTPHistoryTZ = The time zone of the teleport history: utc, slt for Second Life Time, or local
setting-desc-FSTeleportHistoryShowPosition = Show the position in the region in the teleport history
setting-desc-FSTeleportHistoryShowDate = Show the date and time in the teleport history
setting-desc-FSShowOnlyActiveGestures = List only the active gestures in the Gestures window
setting-desc-EnableGestureSounds = Play the sounds other residents' gestures trigger
setting-desc-MarketplaceListingsLogging = Log the Marketplace listings service and offer Get (Refresh) listing on a listing folder
setting-desc-FSShowInboxFolder = Show the Received Items folder in the inventory tree like any other folder
setting-desc-FSAlwaysShowInboxButton = Show the Received Items button even while the folder is in the tree
setting-desc-LastInventoryInboxActivity = When the Received Items folder was last opened (unix seconds); later arrivals count as new
setting-desc-InventoryInboxToggleState = Whether the Received Items button has the folder open
setting-desc-BuyCurrencyHTML = Buy L$ on Second Life's currency packs page rather than in the legacy window
setting-desc-BuyCurrencyPacksURL = The currency packs page ([LANGUAGE] and [SHORTFALL] are filled in)
setting-desc-BuyCurrencyAddPaymentURL = The page that says whether the packs page takes residents without payment info
setting-desc-PaymentMethodURL = The page that adds a payment method, opened when Buy L$ needs one
setting-desc-FSDisableMouseWheelCameraZoom = Keep the mouse wheel from zooming the camera (drag zoom still works)
setting-desc-FSFlashOnMessage = Ask the desktop for attention when a message arrives while the viewer is not focused
setting-desc-FSFlashOnObjectIM = With FSFlashOnMessage, ask for attention for an object's instant message too
setting-desc-FSCmdLine = Read a local chat line whose first word is a command word (gtp, dd, calc, …) as that command instead of saying it
setting-desc-FSCmdLineAnnounceToChannel = Also whisper each command's result on FSCmdLineAnnounceChannel, for a script to hear
setting-desc-FSCmdLineAnnounceChannel = The channel FSCmdLineAnnounceToChannel whispers command results on
setting-desc-FSCmdLineMapToKeepPos = Keep the current position within the region when mapto teleports to another region, rather than its centre
setting-desc-FSCmdLinePlatformSize = The side, in metres, of the platform the rezplat command rezzes when it is given none
setting-desc-AvatarHoverOffsetStepSize = How far, in metres, /zoffset_up and /zoffset_down move the avatar's hover height
setting-desc-FSCmdLineCalc = The command word that calculates an expression (calc 2*PI)
setting-desc-FSCmdLineDrawDistance = The command word that sets the draw distance (dd 256, dd +64)
setting-desc-FSCmdLineBandWidth = The command word that sets the maximum bandwidth in kbps (bw 1500)
setting-desc-FSCmdLineCopyCam = The command word that copies the camera position to the clipboard
setting-desc-FSCmdLinePasteCam = The command word that moves the camera to a copied position
setting-desc-FSCmdLineAO = The command word that switches the Animation Overrider on or off (and its sit override)
setting-desc-FSCmdLineClearChat = The command word that clears the nearby chat transcript
setting-desc-FSCmdLineMedia = The command word that plays a URL as the parcel media (/media url type)
setting-desc-FSCmdLineMusic = The command word that plays a URL as the parcel music (/music url)
setting-desc-FSCmdLineRezPlatform = The command word that rezzes a platform under the avatar (rezplat 20)
setting-desc-FSCmdLineKeyToName = The command word that names the avatar with a key (key2name uuid)
setting-desc-FSCmdLineRollDice = The command word that rolls dice (rolld 2 6)
setting-desc-FSCmdLineTrackPos = The command word that tracks a position or a nearby avatar on the world map
setting-desc-FSCmdLinePos = The command word that teleports to a position in the region (gtp x y z)
setting-desc-FSCmdLineGround = The command word that teleports down to the ground (flr)
setting-desc-FSCmdLineHeight = The command word that teleports to a height (gth 500, gth +20)
setting-desc-FSCmdTeleportToCam = The command word that teleports to the camera's position
setting-desc-FSCmdLineOfferTp = The command word that offers a teleport to the avatar with a key (offertp uuid)
setting-desc-FSCmdLineTP2 = The command word that teleports to a nearby avatar by part of their name (tp2 name)
setting-desc-FSCmdLineTeleportHome = The command word that teleports home
setting-desc-FSCmdLineMapTo = The command word that teleports to a region by name (mapto region)
setting-desc-FSIMChatFlashOnFriendStatusChange = Light up a friend's IM tab when they come online or go offline
setting-desc-FSLimitFramerate = Cap the frame rate at FramePerSecondLimit (thermals / battery)
setting-desc-FSNotifyIMFlash = Flash the Conversations toolbar button when an IM, group or conference line arrives while the window is closed
setting-desc-FSNotifyNearbyChatFlash = Flash the Conversations toolbar button when nearby chat arrives while the window is closed
setting-desc-FSShowMessageCountInWindowTitle = Start the viewer window's title with the number of unread IM, group and conference lines, as "(3) …"
setting-desc-FadeRange = Metres past the fade start at which name tags are fully hidden
setting-desc-FadeStartDistance = Distance in metres at which name tags start to fade
setting-desc-FirstPersonAvatarVisible = Show my own avatar (and its attachments) while in mouselook
setting-desc-FlycamFeathering = Flycam feathering (less is softer)
setting-desc-FramePerSecondLimit = The frame-rate cap, frames per second, while FSLimitFramerate is on
setting-desc-HideOwnGroupTitle = Hide my group title, on my name tag and from everyone else (Second Life honours it; OpenSim ignores it)
setting-desc-HoverHeightAffectsCamera = Move the third-person camera up and down with your avatar's hover height
setting-desc-HoverTextFadeDistance = Distance in metres at which floating object text starts to fade
setting-desc-HoverTextFadeRange = Metres past the fade start at which floating object text is hidden
setting-desc-HttpProxy = The HTTP proxy as host:port, e.g. 127.0.0.1:8888 (takes effect on restart)
setting-desc-HttpProxyEnabled = Route all HTTP traffic through the HTTP proxy (takes effect on restart)
setting-desc-IgnoreAdHocSessions = Silently decline every ad-hoc conference invitation
setting-desc-ImViaEmail = Server state: email me IMs that arrive while I'm offline (OpenSim)
setting-desc-InvertMouse = Invert the vertical mouse look (mouse up looks down)
setting-desc-JoystickRunThreshold = Forward-push magnitude past which walking becomes running
setting-desc-KeepConversationLog = Keep the conversation.log index of past conversations
setting-desc-KeywordAlertColor = Chat keyword-alert highlight colour (skin --keyword-alert)
setting-desc-LandBrushForce = The terraform bulldozer's strength multiplier
setting-desc-LandBrushSize = The terraform bulldozer's radius, in metres (1..=11)
setting-desc-LogFileNameWithDate = Add a date suffix to transcript filenames
setting-desc-LogInstantMessages = Save IMs, group chat and conference chat to per-conversation transcripts
setting-desc-LogNearbyChat = Save nearby chat to the per-avatar transcript directory
setting-desc-LogTimestamp = Prefix each logged line with a timestamp
setting-desc-LogTimestampDate = Include the date in logged timestamps
setting-desc-LogTimestampSeconds = Include seconds in logged timestamps
setting-desc-LoginStartLocation = The default login start location: last, home, or uri:Region&x&y&z
setting-desc-LoginLastGrid = The login URI of the grid the login screen last logged in to
setting-desc-LoginLastAvatar = The avatar name the login screen last logged in with
setting-desc-LoginRememberPassword = Whether a login from the login screen keeps its password in the OS keychain
setting-desc-MediaAutoPlayEnabled = Start media-on-a-prim faces marked auto-play without a click
setting-desc-ParcelMediaAutoPlayEnable = Start the parcel's media by itself a few seconds after arriving, while its screen is in view
setting-desc-PermAllowScriptedMedia = Let a script start the parcel's media (stopping and pausing it are always allowed)
setting-desc-MediaSoundsEarLocation = Where the ears are: 0 the camera position, 1 the avatar position
setting-desc-MiniMapAutoCenter = Ease a panned minimap back to centre
setting-desc-MiniMapChatRing = Show chat-distance rings on the minimap
setting-desc-MiniMapForSaleParcels = Fill for-sale and auction parcels on the minimap
setting-desc-MiniMapObjects = Show objects on the minimap
setting-desc-MiniMapOpacity = Minimap surface opacity
setting-desc-MiniMapPrimMaxRadius = Largest radius (metres) an object draws with on the minimap
setting-desc-MiniMapPrimMaxVertDistance = Hide minimap objects more than this many metres above/below the agent (0 = no limit)
setting-desc-MiniMapRotate = Rotate the minimap so the camera heading points up (off = north up)
setting-desc-MiniMapSayRing = Show the say-range ring (when chat rings are on)
setting-desc-MiniMapScale = Minimap zoom, in pixels per 256 m region (32-4096)
setting-desc-MiniMapShoutRing = Show the shout-range ring (when chat rings are on)
setting-desc-MiniMapShowPropertyLines = Show parcel property lines on the minimap
setting-desc-MiniMapWhisperRing = Show the whisper-range ring (when chat rings are on)
setting-desc-MinimapColorAvatar = Minimap dot colour of other avatars (skin --minimap-avatar)
setting-desc-MinimapColorAvatarFriend = Minimap dot colour of friends (skin --minimap-avatar-friend)
setting-desc-MinimapColorAvatarLinden = Minimap dot colour of grid staff (skin --minimap-avatar-linden)
setting-desc-MinimapColorAvatarMuted = Minimap dot colour of blocked residents (skin --minimap-avatar-muted)
setting-desc-MinimapColorAvatarSelf = Minimap marker colour of my own avatar (skin --minimap-avatar-self)
setting-desc-MinimapColorTrack = Minimap and world-map tracking-beacon colour (skin --minimap-track)
setting-desc-MinimapPickScale = Minimap hover pick radius, as a multiple of the dot radius
setting-desc-MouseSensitivity = Mouselook mouse sensitivity (the reference viewer's 0-15 scale)
setting-desc-MusicStreamEnabled = Play the parcel's music stream automatically (off by default; the play button on the audio bar starts a stream on demand)
setting-desc-MuteWhenMinimized = Mute audio while the viewer window is minimised / unfocused
setting-desc-MutedAvatarResponse = The automatic reply sent to a blocked resident's IM
setting-desc-NameTagColorDefault = Base name-tag colour (skin --name-tag-default)
setting-desc-NameTagColorFriend = Friends' name-tag colour, the friend highlight (skin --name-tag-friend)
setting-desc-NameTagColorLinden = Grid staff (Linden) name-tag colour (skin --name-tag-linden)
setting-desc-NameTagColorMismatch = Custom-display-name name-tag colour (skin --name-tag-mismatch)
setting-desc-NameTagColorMuted = Muted avatars' name-tag colour (skin --name-tag-muted)
setting-desc-NameTagColorSelf = My own name-tag colour (skin --name-tag-self)
setting-desc-NameTagDebugAVRezState = Add a line naming how far each avatar has loaded (missing parts, gray, downloading baked, loading attachments, full) to its name tag; not saved
setting-desc-NameTagDistanceColorBeyond = Distance-band tag colour beyond shout range (skin --name-tag-distance-beyond)
setting-desc-NameTagDistanceColorChat = Distance-band tag colour inside chat range (skin --name-tag-distance-chat)
setting-desc-NameTagDistanceColorShout = Distance-band tag colour inside shout range (skin --name-tag-distance-shout)
setting-desc-NameTagDistanceColorWhisper = Distance-band tag colour inside whisper range (skin --name-tag-distance-whisper)
setting-desc-NameTagLegacyPosition = Keep name tags over the avatar's standing height; off, a tag follows the avatar's head as it sits or dances
setting-desc-NameTagShowBriefly = Show a name tag only for a while after it appears or changes, then fade it out
setting-desc-NameTagShowTime = Seconds a name tag shows when shown briefly (the last second fades)
setting-desc-NameTagZOffset = Metres to raise (or, negative, lower) every avatar's name tag
setting-desc-NearbyChatToastLifetime = Seconds a nearby-chat overlay line stays on screen (including the fade)
setting-desc-ScriptErrorsShowIn = Where scripts' DEBUG_CHANNEL lines are shown: window (the Script Errors window), chat (nearby chat) or nowhere
setting-desc-ScriptErrorsFromOthers = Show the DEBUG_CHANNEL lines of objects other residents own, not only your own
setting-desc-ScriptErrorsOwnerSay = Show your objects' llOwnerSay messages in the Script Errors window instead of nearby chat
setting-desc-ScriptErrorsClearOnClose = Empty the Script Errors window when it is closed
setting-desc-NetMapDoubleClickAction = Minimap double-click action: 0 nothing, 1 world map, 2 teleport
setting-desc-NetMapPhantomOpacity = Phantom-object opacity on the minimap, in percent
setting-desc-NetMapPhysical = Highlight physical objects on the minimap
setting-desc-NetMapScripted = Highlight scripted objects on the minimap
setting-desc-NetMapTempOnRez = Highlight temp-on-rez objects on the minimap
setting-desc-NotifyAllExperienceEvents = Raise a toast for every experience event, not just record it in the log
setting-desc-OnlineStatusHidden = Server state: hide my online status from the people directory
setting-desc-PreferredMaturity = The maturity rating ceiling to ask the grid for: PG, M or A
setting-desc-PrimTextMaxDrawDistance = Hard maximum distance in metres at which floating object text is drawn
setting-desc-QuitAfterSecondsOfAFK = Seconds of being away before the viewer logs out (0 = never)
setting-desc-RLVaBlockedExperiences = Experiences whose attachments may never give RLV commands (ids separated by ;)
setting-desc-RLVaDebugHideUnsetDuplicate = Hide the console echo of a command that changed nothing
setting-desc-RLVaEnableIMQuery = Answer @list and @except asked over instant message
setting-desc-RLVaEnableLegacyNaming = Use the legacy naming rules when anonymising a resident
setting-desc-RLVaEnableSharedWear = Allow wearing items from the shared #RLV folder by hand
setting-desc-RLVaEnableTemporaryAttachments = Allow scripts to attach temporary attachments
setting-desc-RLVaExperienceMaturityThreshold = The lowest rating an experience needs before its attachments may give RLV commands: 0 none, 1 General, 2 Moderate, 3 Adult
setting-desc-RLVaHideLockedAttachments = Hide a locked attachment instead of greying it out
setting-desc-RLVaHideLockedInventory = Hide a locked item from the inventory listing
setting-desc-RLVaHideLockedLayers = Hide a locked clothing layer instead of greying it out
setting-desc-RLVaLoginLastLocation = Allow logging in to the last location while RLV is on
setting-desc-RLVaSharedInvAutoRename = Rename an item dropped into #RLV to carry its attachment point
setting-desc-RLVaShowAssertionFailures = Surface an internal RLVa assertion failure, not only log it
setting-desc-RLVaShowRedirectChatTyping = Keep sending the typing indicator while chat is redirected
setting-desc-RLVaSplitRedirectChat = Split a long redirected line instead of truncating it
setting-desc-RLVaWearReplaceUnlocked = Wearing over a locked layer replaces the unlocked items on it
setting-desc-RadarAgeAlert = Alert on avatars below the age threshold
setting-desc-RadarAgeAlertDays = The radar age alert's threshold, in days
setting-desc-RadarAlertOutput = Where radar alerts go: 'chat' (Nearby Chat line) or 'toast'
setting-desc-RadarLimitByRange = Limit the radar list to the near-me range
setting-desc-RadarNearMeRange = The radar near-me range limit, in metres
setting-desc-RadarReportChatRangeEnter = Report avatars entering chat range
setting-desc-RadarReportChatRangeLeave = Report avatars leaving chat range
setting-desc-RadarReportDrawRangeEnter = Report avatars entering draw distance
setting-desc-RadarReportDrawRangeLeave = Report avatars leaving draw distance
setting-desc-RadarReportSimRangeEnter = Report avatars entering the region
setting-desc-RadarReportSimRangeLeave = Report avatars leaving the region
setting-desc-RadioLandBrushAction = The land tool's picked action: 0 = select land, 1..=6 = the flatten / raise / lower / smooth / roughen / revert brushes
setting-desc-RegionCheckTextureHeights = Ask before applying terrain elevation ranges where a corner's low value is above its high one
setting-desc-RejectAllGroupInvitesMode = Reject every incoming group invitation
setting-desc-RejectFriendshipRequestsMode = Reject every incoming friendship request
setting-desc-RejectFriendshipRequestsResponse = The automatic reply sent to a rejected friendship request
setting-desc-RejectTeleportOffersMode = Reject every incoming teleport offer and request
setting-desc-RejectTeleportOffersResponse = The automatic reply sent to a rejected teleport offer
setting-desc-RenderAutoMuteSurfaceAreaLimit = Draw an avatar whose attachments cover more than this many square metres as a flat silhouette (0 = no area limit)
setting-desc-RenderAvatarComplexityMode = How the avatar complexity limit treats friends: 0 by complexity alone, 1 always draw friends fully, 2 draw only friends fully
setting-desc-RenderAvatarMaxComplexity = Draw an avatar costing more than this as a flat silhouette (0 = no limit)
setting-desc-RenderDynamicExposureCoefficient = Average luminance at which the dynamic exposure reaches its floor
setting-desc-RenderDynamicExposureEnabled = Drive the tone-map exposure from the scene's average luminance
setting-desc-RenderDynamicExposureSpeedError = Fraction of the exposure error still remaining after the target time
setting-desc-RenderDynamicExposureSpeedTarget = Seconds over which the exposure eases toward a new target
setting-desc-RenderExposure = Linear scene-colour scale before the tone curve
setting-desc-RenderFarClip = Draw distance in metres: how far the simulator streams objects and terrain toward the agent (a larger value opens child circuits to neighbouring regions)
setting-desc-RenderFriendsOnly = Draw only friends' avatars (a crowded-event performance filter)
setting-desc-RenderFriendsOnlyPersistsTP = Keep the friends-only filter on across a teleport
setting-desc-RenderGlow = Render the Second Life glow / bloom pass
setting-desc-RenderGlowIterations = Number of separable-Gaussian blur iterations (each is two passes)
setting-desc-RenderGlowStrength = Additive strength of the glow, applied each blur pass
setting-desc-RenderGlowWidth = Blur width (the per-pass step is this over the glow-buffer resolution)
setting-desc-RenderMaxPartCount = Maximum number of live particles drawn across all sources; emission stops at the cap and resumes as particles age out
setting-desc-RenderQualityPerformance = The last-applied quality tier (0 low - 6 ultra); picking one writes the tier's values into the individual render settings
setting-desc-RenderResolutionDivisor = Divisor for rendering the 3D scene at reduced resolution (1 = full)
setting-desc-RenderShadowCascades = Sun shadow cascade count (1-4): fewer is faster, coarser in the distance
setting-desc-RenderShadowDetail = Shadow detail: 0 no shadows, 1 sun / moon shadows
setting-desc-RenderShadowMapSize = Directional shadow-map resolution (texels per side, a power of two)
setting-desc-RenderSkyAutoAdjustLegacy = Let a legacy sky adapt as if it carried the auto-adjust probe ambiance
setting-desc-RenderTonemapMix = How far the tone curve is blended over the merely-exposed colour (0-1)
setting-desc-RenderTonemapType = Tone curve: 0 Khronos PBR Neutral, 1 ACES (default), 2 none
setting-desc-RenderUseExposureSkySettings = Source the exposure range from the sky's HDR offset/min/max settings
setting-desc-RenderVSyncEnable = Sync presentation to the monitor refresh (vsync)
setting-desc-RenderVolumeLODFactor = Object mesh / prim detail multiplier (RenderVolumeLODFactor): a larger value keeps finer geometry to a greater distance
setting-desc-RestrainedLove = Obey RLV / RLVa commands from worn objects
setting-desc-RestrainedLoveCanOOC = Let ((out of character)) chat through a chat restriction
setting-desc-RestrainedLoveDebug = Echo every processed RLV command into the RLVa console
setting-desc-RestrainedLoveForbidGiveToRLV = Refuse inventory offers into the shared #RLV folder
setting-desc-RestrainedLoveNoSetEnv = Refuse script control of the environment (@setenv)
setting-desc-RestrainedLoveReplaceWhenFolderBeginsWith = Shared-folder name prefix meaning "wear instead of"
setting-desc-RestrainedLoveShowEllipsis = Say a blanked line as "..." rather than saying nothing
setting-desc-RestrainedLoveStackWhenFolderBeginsWith = Shared-folder name prefix meaning "wear in addition to"
setting-desc-SavedPersonalEnvironment = The personal environment saved for this account, as JSON. Written by the viewer.
setting-desc-SearchLandAscending = Sort Land search results ascending
setting-desc-SearchPeopleOnlineOnly = Restrict People search to online avatars
setting-desc-SendAwayAvatarResponse = Answer incoming IMs while away with the away reply
setting-desc-SendMutedAvatarResponse = Tell a blocked resident their IM was not delivered
setting-desc-ShowAutorespondInNameTag = Show an Auto-Response status on your own tag while an autorespond mode is on
setting-desc-ShowComplexity = Show the render-cost (complexity) line on name tags
setting-desc-ShowComplexityWhenLimitedOnly = Show other avatars' render cost only while the complexity limit is limiting them
setting-desc-ShowDisplayNames = Show display names on name tags (off: legacy names only)
setting-desc-ShowDistance = Show the camera distance line on name tags
setting-desc-ShowFriendColor = Colour friends' name tags
setting-desc-ShowGroupNoticeToasts = Show a toast when a group notice arrives
setting-desc-ShowGroupTitles = Show the active group title line on name tags
setting-desc-ShowHoverText = Show floating text (llSetText) over in-world objects
setting-desc-ShowHoverTips = Show hover tooltips over objects and avatars
setting-desc-ShowJoinedGroupInvitations = Show invitations to groups I am already a member of
setting-desc-ShowLandTips = Show a hover tooltip over land when nothing else is under the cursor
setting-desc-ShowNameTags = Show floating name tags over avatars
setting-desc-FSUndeformUUID = The animation Undeform Avatar plays after resetting the own skeleton
setting-desc-RevokePermsOnStopAnimation = Whether Stop Avatar Animations & Revoke Permissions also revokes the animation permissions scripts in the region hold
setting-desc-ShowOwnComplexity = Show the render-cost line on your own name tag (your only read-out of it)
setting-desc-ShowOwnNameTag = Show the name tag over your own avatar too
setting-desc-ShowParcelOwners = Tint the ground itself by parcel-ownership class (green = yours, aqua = your group's, red = someone else's, orange = for sale, violet = auction, grey = public)
setting-desc-ShowPropertyLines = Show the in-world parcel property lines (colour-coded by ownership)
setting-desc-ShowTyping = Show a Typing status line while an avatar is typing
setting-desc-ShowUsernames = Show the username line under a custom display name
setting-desc-TempDerenderUntilTeleport = Temporary derenders last until the next teleport (otherwise: the whole session)
setting-desc-TextureCacheSizeMb = Texture disk cache size ceiling in MB (takes effect on restart)
setting-desc-ThrottleBandwidthKbps = Maximum UDP bandwidth requested from the simulator, kilobits per second
setting-desc-UiLanguage = The interface language (en, ja, ar, pl, pseudo); empty = system/default
setting-desc-UiScale = The UI scale factor (1.0 = native size)
setting-desc-DoubleClickInterval = How far apart, in seconds, two clicks may be and still count as one double click
setting-desc-UiSkin = The UI skin (a directory under assets/skins)
setting-desc-UiSkinTheme = The skin's theme overlay; empty for the skin's own base
setting-desc-UseChatBubbles = Show what nearby residents say in bubbles in their name tags
setting-desc-UseTypingBubbles = Show animated typing dots in the name tag of a resident who is typing
setting-desc-UseLegacyIMLogNames = Name transcript files with the legacy resident-name scheme
setting-desc-WebAutoLoginEnabled = Sign the grid account in to the Second Life websites at login, so the built-in browser, the profile Web tab and the Search Web tab open signed in; turning it off signs them out until the next login
setting-desc-WebContentWindowLimit = Most web browser windows open at once; opening another closes the oldest (0 = no limit)
setting-desc-WorldMapScale = World-map zoom, in pixels per 256 m region (1-256)
setting-desc-WorldMapShowAdultEvents = Show Adult event markers on the world map
setting-desc-WorldMapShowEvents = Show event markers on the world map
setting-desc-WorldMapShowInfohubs = Show telehub / infohub markers on the world map
setting-desc-WorldMapShowLandForSale = Show land-for-sale markers on the world map
setting-desc-WorldMapShowMatureEvents = Show Moderate event markers on the world map
setting-desc-WorldMapShowPeople = Show avatar markers on the world map
setting-desc-WorldMapShowRegionNames = Show region names on the world map (region-detail zoom)
setting-desc-FSDoNotHideMapOnTeleport = Keep the world map open when teleporting
setting-desc-ScriptsCanShowUI = Let scripts track a place and open the world map there (llMapDestination)
setting-desc-audio-bus-mute = Whether this audio bus is muted (mute retains the volume level)
setting-desc-audio-bus-volume = Linear volume (0-1) for this audio bus
setting-desc-blocked_recvim = Shown in place of the original message when an incoming IM is blocked
setting-desc-blocked_recvim_remote = Sent to the remote party when their IM was blocked
setting-desc-blocked_sendim = Shown (and sent to the remote party) when an outgoing IM is blocked
setting-desc-blocked_tplurerequest_remote = Sent to the remote party when their teleport offer or request was blocked
setting-desc-color-picker-palette-swatch = A saved colour-picker palette swatch
setting-desc-floater-docked = Whether the window is docked into its host
setting-desc-floater-minimized = Whether the window is collapsed to its title bar
setting-desc-floater-rect = Window rectangle (logical px [left, top, right, bottom]); a zero-width rect is a content-sized window
setting-desc-floater-tab-split = Tab widget's strip / content split width (logical px)
setting-desc-floater-visible = Whether the window is open
setting-desc-friends_sort = Friends-list sort order, most-significant column first (col:dir, …).
setting-desc-imquery_list_deny = Sent to the remote party when you deny their request to list your active RLV restrictions
setting-desc-imquery_list_suffix = Sent to the remote party as a suffix to @list to inform them how to request your exceptions
setting-desc-notification-last-response = The button name replayed when this suppressed notification is raised (empty = the form's default)
setting-desc-notification-show = Show this notification (untick to suppress it)
setting-desc-notification-show-session = Show this notification (untick to suppress it for this session)
setting-desc-panorama_face_size = The last-used 360 capture cube-face size (an index into the window's list)
setting-desc-panorama_format = The last-used 360 panorama output format (an index into the window's list)
setting-desc-panorama_output_width = The last-used 360 panorama output width (an index into the window's list)
setting-desc-render_hero_probe_resolution = Per-face resolution of a mirror's hero-probe cubemap, in texels (RenderHeroProbeResolution). Sharper and costlier when higher; rounded to a power of two in [128, 2048]. Sizes GPU targets, so a change takes effect on restart.
setting-desc-render_hero_probe_update_rate = How often a mirror re-renders, in frames (RenderHeroProbeUpdateRate): 1 = every frame (most live), N = every Nth frame (cheaper, laggier). The main performance lever for mirrors.
setting-desc-render_mirrors = Enable realtime mirrors (hero probes): a mirror-flagged reflection-probe prim reflects the scene — and you — sharp and live, re-rendered every frame. Costlier than the P33 reflection probes, but only a mirror prim actually in view pays for it.
setting-desc-render_reflection_probe_dynamic_content = Capture dynamic content (avatars) in local reflection probes. Costlier, and it defeats probe change-detection (an animating avatar dirties its probe every frame); the environment-only default probe is unaffected either way.
setting-desc-search-include-adult = Include Adult results in this search category
setting-desc-search-include-general = Include General (PG) results in this search category
setting-desc-search-include-moderate = Include Moderate (Mature) results in this search category
setting-desc-snapshot_format = last-used snapshot output format (index into the floater's list)
setting-desc-snapshot_hide_balance = blank the status-bar L$ balance in snapshots that include the UI
setting-desc-snapshot_include_hud = keep worn HUD attachments in saved snapshots
setting-desc-snapshot_include_ui = keep the viewer UI in saved snapshots
setting-desc-spacenav-avatar-axis-dead-zone = Avatar-motion axis dead zone
setting-desc-spacenav-avatar-axis-scale = Avatar-motion axis scaler
setting-desc-spacenav-flycam-axis-dead-zone = Flycam axis dead zone
setting-desc-spacenav-flycam-axis-scale = Flycam axis scaler
setting-desc-statusbar_show_coordinates = Show the agent's region-local coordinates in the status area's location read-out
setting-desc-stopim_endsession_remote = Sent to the remote party when they attempt to forcefully close the IM conversation (and it exists)
setting-desc-stopim_nosession = Sent to the remote party when they attempt to forcefully close your IM conversation with them (and no such session exists)
setting-desc-table-column-widths = Table column widths (token:px, …).
setting-desc-table-sort-order = Table sort order, most-significant column first (token:dir, …).
setting-desc-ui-sound-asset = Override the sound asset UUID for this UI feedback sound (blank = default)
setting-desc-ui-sound-enabled = Whether this UI feedback sound plays

## Accessible names: what a control is called when it draws no words of its
## own (an icon button, a field with no caption beside it) — read by a screen
## reader and by the automation model's locators.

# What the text-field gallery specimens are called, for a screen reader and a
# test locator.
text-input-line-name = Text
text-input-multiline-name = Multi-line text
text-input-float-name = Decimal number
text-input-integer-name = Whole number
text-input-unsigned-name = Non-negative number
text-input-read-only-name = Read-only text
text-input-password-name = Password
spinner-specimen-name = Stepped number
# What the gallery's multi-line text editor specimen is called.
text-editor-name = Text editor
# What the colour picker's hex-code field is called.
color-picker-hex-name = Hex code
# What a chat line (nearby chat bar, conversation input) is called.
chat-input-name = Message
# What a notification toast's text field is called.
toast-input-name = Response
# What a scripted llTextBox dialog's reply field is called.
script-dialog-textbox-name = Reply
# What the notecard and script editors' body fields are called.
notecard-body-name = Notecard text
script-body-name = Script text
code-editor-specimen-name = Source code
# What the colour picker's channel sliders are called: the words their
# one-letter captions abbreviate.
color-picker-red-name = Red
color-picker-green-name = Green
color-picker-blue-name = Blue
color-picker-hue-name = Hue
color-picker-saturation-name = Saturation
color-picker-luminance-name = Luminance

# What the pickers' uncaptioned search fields are called, for a screen reader
# and a test locator.
avatar-picker-search-name = Resident name
group-picker-search-name = Group name

# What a contact set's three reply fields are called (the toggle above each says
# when it is used).
contact-set-config-reply-busy-name = Unavailable reply
contact-set-config-reply-autorespond-name = Autoresponse reply
contact-set-config-reply-non-friends-name = Non-friends reply

# What the inventory gallery's glyph-only navigation buttons are called, for a
# screen reader and a test locator.
inventory-gallery-back-name = Back
inventory-gallery-forward-name = Forward
inventory-gallery-up-name = Up one folder

# What the RLVa console's command line and the RLVa strings editor's text field
# are called.
rlv-console-input-name = Command
rlv-strings-value-name = String text

# What the debug-settings editor's captionless value control is called (the
# setting's name sits above it).
debug-settings-value-name = Value

# What the build window's linked-part arrow buttons are called, for a screen
# reader and a test locator.
build-link-part-prev-name = Previous linked part
build-link-part-next-name = Next linked part

# What the media settings' two size fields are called (one "Size:" caption
# covers both).
media-settings-width-name = Width
media-settings-height-name = Height

# What the preset step buttons beside the sky / water / day-cycle combos are
# called.
quick-prefs-preset-sky-previous-name = Previous sky preset
quick-prefs-preset-sky-next-name = Next sky preset
quick-prefs-preset-water-previous-name = Previous water preset
quick-prefs-preset-water-next-name = Next water preset
quick-prefs-preset-day-cycle-previous-name = Previous day cycle
quick-prefs-preset-day-cycle-next-name = Next day cycle

# What the Nearby Media window's glyph buttons, volume slider and row ticks are
# called.
nearby-media-preferences-name = Media preferences
nearby-media-stop-name = Stop
nearby-media-play-name = Play
nearby-media-pause-name = Pause
nearby-media-mute-name = Mute
nearby-media-zoom-name = Zoom to media
nearby-media-volume-name = Volume
nearby-media-tick-name = Playing

# What the parcel audio bar's glyph buttons and volume slider are called.
parcel-audio-play-stop-name = Play or stop parcel audio
parcel-audio-mute-toggle-name = Mute parcel audio
parcel-audio-nearby-media-name = Nearby media
parcel-audio-volume-name = Parcel audio volume

# What the web browser's address field and toolbar buttons are called.
web-browser-address-name = Address
browser-view-name = Web page
web-browser-back-name = Back
web-browser-forward-name = Forward
web-browser-reload-or-stop-name = Reload or stop
web-browser-open-external-name = Open in external browser
# The web browser's status row while a page loads.
web-browser-loading = Loading… { $percent }%

# The region restart countdown (the reference's `region_restarting` floater).
region-restart-heading = Region restarting
region-restart-body = The region you are in now ({ $name }) is about to restart. If you stay in this region you will be logged out.
region-restart-countdown = Time until restart: { $seconds } s
region-restart-unknown-region = unknown

## The Script Errors window (viewer-script-warning-window)
# The window that gathers what scripts say on DEBUG_CHANNEL.
script-errors-title = Script Errors
# The tab that shows every object's lines together.
script-errors-all = All
script-errors-clear = Clear

## The login screen (viewer-login-screen)
# The pre-login menu bar's Viewer menu, its Close Window entry (which
# closes the front window) and its Exit entry.
login-menu-viewer = Viewer
login-menu-close-window = Close Window
login-menu-exit = Exit
# The captions beside the panel's fields.
login-grid-label = Grid:
login-add-grid-label = Add a grid:
login-avatar-label = Username:
login-password-label = Password:
login-start-label = Start at:
login-token-label = Authenticator code:
# What the region field beside the start combo is called.
login-start-region-name = Start region
# The start combo's choices.
login-start-last = My last location
login-start-home = My home
login-start-region = A region
# The panel's buttons.
login-remove-grid = Remove
login-add-grid = Add
login-connect = Log In
login-submit-token = Continue
# Remember password, under the password field, and the line beside it when
# no keychain can keep one. $message is the keychain's own words.
login-remember-password = Remember password
login-remember-unavailable = Cannot remember it here: { $message }
# The line under the panel: progress, and what went wrong. A $message is the
# grid's own words, or the system's.
login-notice-logging-in = Logging in…
login-notice-connecting = Connecting to the region…
login-notice-no-grid = Choose a grid to log in to.
login-notice-no-avatar = Enter your username, as "First Last" or a single name.
login-notice-no-password = Enter your password.
login-notice-no-region = Enter the region to start in.
login-notice-bad-region = That start region cannot be used: { $message }
# The start region is a link that names another grid than the chosen one
# ($message).
login-notice-region-grid = That region is on { $message }. Choose that grid to start there.
# A link the desktop handed over names the region $message, filled in as the
# start; or a place on the grid $message, which is not in the list.
login-notice-slurl = Log in to go to { $message }.
login-notice-slurl-grid = The link leads to { $message }, a grid that is not in the list. Add it, then open the link again.
login-notice-no-token = Enter the code from your authenticator.
login-notice-token = { $message }
login-notice-refused = The grid refused the login: { $message }
login-notice-timeout = The region stopped answering before you arrived.
login-notice-handshake = The region never let you in. Try again in a moment.
login-notice-unreachable = The grid could not be reached.
login-notice-kicked = The region sent you away: { $message }
login-notice-ended = The login ended: { $message }

## The disconnect screen (viewer-disconnect-screen): why a session the grid
## ended after arrival ended, said in the logged-out notice's [MESSAGE]. A kick
## is said in the grid's own words.

# The reference's AgentLostConnection.
disconnect-lost-connection = This region may be experiencing trouble.  Please check your connection to the Internet.
# The reference's YouHaveBeenDisconnected.
disconnect-dropped = You have been disconnected from the region you were in.
# A reason this viewer has no words for yet.
disconnect-ended = The session ended: { $message }
# Said on arrival by a viewer that logged in again after its region went
# down, when the login put it somewhere else.
disconnect-landed-elsewhere = { $left } was not taking logins yet, so you are in { $arrived }.
login-notice-fetching-grid = Asking the grid for its name…
login-notice-bad-grid-uri = That is not a login URI: { $message }
login-notice-grid-failed = The grid could not be added: { $message }
login-notice-grid-added = Added { $message }.
login-notice-grid-unsaved = The grid is listed, but could not be kept for next time: { $message }
login-notice-grid-removed = Removed { $message }.
login-notice-grid-not-removed = { $message }
# The grid holds the login for its terms of service or a critical message,
# shown in their own window; and the terms were declined there ($message is
# the grid's name: the reference's MustAgreeToLogIn).
login-notice-held = The grid holds the login until you have read what it says.
login-notice-must-agree = You must agree to the Terms and Conditions, Privacy Policy, and Terms of Service to continue logging into { $message }.
## The windows a grid can hold a login for (viewer-login-tos): its terms of
## service (floater_tos.xml) and a critical message (floater_critical.xml).
login-terms-title = Terms of Service
login-terms-heading = Please read the following Terms and Conditions, Privacy Policy, and Terms of Service, including the requirements for the use of arbitration and the waiver of any class or group claim to resolve disputes. To continue logging in, you must accept these agreements.
login-terms-agree = I have read and consent to the Terms and Conditions, Privacy Policy, Terms of Service, and acknowledge receipt of the Privacy Policy.
login-terms-open = Open in browser
login-terms-cancel = Cancel
login-terms-continue = Continue
login-critical-title = Message
login-critical-heading = Please read the following message carefully.
login-critical-continue = Continue
# What the text field holding the terms or the message is called.
login-held-text-name = What the grid says
# The row under the notice holding a refusal's incident id, which the grid's
# support asks for, and the button copying it.
login-incident-label = Incident id:
login-incident-copy = Copy
# A login refusal, by the localization key (message_id) Second Life sends it
# with: the reference's LoginFailed* and LogoutFailed* strings (strings.xml).
# The grid's own words are shown for a key not listed here. $time is when a
# suspension or maintenance ends, $version the viewer version required, $start
# and $end the hours an account may log in.
login-refusal-failed =
    Login process did not complete due to system issues. Try again in a few minutes.
    If you feel this is an error, please contact the grid support.
login-refusal-viewer-not-permitted =
    The viewer you are using can no longer access Second Life. Please visit the following page to download a new viewer:
    http://secondlife.com/download

    For more information, see our FAQ below:
    http://secondlife.com/viewer-access-faq
login-refusal-required-update = Required viewer update: { $version }
login-refusal-already-logged-in = This agent is already logged in.
login-refusal-authentication-failed =
    Sorry! We couldn't log you in.
    Please check to make sure you entered the right
    { "    *" } Username (like bobsmith12 or steller.sunshine)
    { "    *" } Password
    { "    *" } Second Factor Token (if enabled)
    Also, please make sure your Caps Lock key is off.
login-refusal-password-changed =
    As a security precaution your password has been changed.
    Please go to your account page at http://secondlife.com/password
    and answer the security question to reset your password.
    We are very sorry for the inconvenience.
login-refusal-password-reset =
    We made some changes to our system and you will need to reset your password.
    Please go to your account page at http://secondlife.com/password
    and answer the security question to reset your password.
    We are very sorry for the inconvenience.
login-refusal-employees-only =
    Second Life is temporarily closed for maintenance.
    Logins are currently restricted to employees only.
    Check www.secondlife.com/status for updates.
login-refusal-premium-only =
    Second Life logins are temporarily restricted in order to make sure that those in-world have the best possible experience.

    People with free accounts will not be able to access Second Life during this time, to make room for those who have paid for Second Life.
login-refusal-computer-prohibited =
    Second Life cannot be accessed from this computer.
    If you feel this is an error, please contact
    support@secondlife.com.
login-refusal-account-suspended =
    Your account is not accessible until
    { $time }.
    If you feel this is an error, please contact support@secondlife.com.
login-refusal-account-disabled =
    We are unable to complete your request at this time.
    Please contact Second Life support for assistance at http://support.secondlife.com.
login-refusal-transform-error =
    Data inconsistency found during login.
    Please contact support@secondlife.com.
login-refusal-account-maintenance =
    Your account is undergoing minor maintenance.
    Your account is not accessible until
    { $time }.
    If you feel this is an error, please contact support@secondlife.com.
login-refusal-pending-logout-fault = Request for logout responded with a fault from simulator.
login-refusal-pending-logout =
    The system is logging you out right now.
    Please wait a minute before you try logging in again.
login-refusal-unable-to-create-session = Unable to create valid session.
login-refusal-unable-to-connect-to-simulator = Unable to connect to a simulator.
login-refusal-restricted-hours =
    Your account can only access Second Life
    between { $start } and { $end } Pacific Time.
    Please come back during those hours.
    If you feel this is an error, please contact support@secondlife.com.
login-refusal-incorrect-parameters =
    Incorrect parameters.
    If you feel this is an error, please contact support@secondlife.com.
login-refusal-first-name-not-alphanumeric =
    First name parameter must be alphanumeric.
    If you feel this is an error, please contact support@secondlife.com.
login-refusal-last-name-not-alphanumeric =
    Last name parameter must be alphanumeric.
    If you feel this is an error, please contact support@secondlife.com.
login-refusal-logging-out-session =
    The system has begun logging out your last session.
    Please try logging in again in a minute.
login-refusal-mfa-required =
    To continue logging in, enter a new token from your multifactor authentication app.
    If you feel this is an error, please contact support@secondlife.com
login-refusal-region-going-offline =
    Region is going offline.
    Please try logging in again in a minute.
login-refusal-agent-not-in-region =
    Agent not in region.
    Please try logging in again in a minute.
login-refusal-pending-login =
    The region was logging in another session.
    Please try logging in again in a minute.
login-refusal-logging-out =
    The region was logging out the previous session.
    Please try logging in again in a minute.
login-refusal-still-logging-out =
    The region is still logging out the previous session.
    Please try logging in again in a minute.
login-refusal-logout-succeeded =
    Region has logged out last session.
    Please try logging in again in a minute.
login-refusal-logout-begun =
    Region has begun the logout process.
    Please try logging in again in a minute.
# A suspension's end the grid sent as text rather than as an instant, which
# the reference marks as Pacific Time. $time is the grid's text.
login-refusal-pacific-time = { $time } Pacific Time

## The chat bar's command results (sl-viewer-chat-commands), said in nearby
## chat; the reference's FSCmdLine* strings and cmd_line_chat's own lines.

# $distance is the draw distance, whole metres.
cmd-line-draw-distance-set = Draw Distance set to { $distance }m.
cmd-line-draw-distance-gesture-obsolete = Due to the changes in code, it is no longer necessary to use this gesture. Progressive Draw Distance stepping has been enabled.
cmd-line-bandwidth-set = Maximum bandwidth set to { $value } KBPS.
cmd-line-object-not-found = Object with key { $key } not found!
cmd-line-touched = Touched object with key { $key }
cmd-line-sat-on = Sat on object with key { $key }
cmd-line-standing-up = Standing up
cmd-line-zoffset-usage = Set avatar hover height (usage: /zoffset value or +delta).
# $name is the avatar's SLURL, shown as their name.
cmd-line-teleport-offered = Offered teleport to { $name }.
cmd-line-key-to-name = { $key }: ({ $name })
cmd-line-calc-result = { $expression } = { $result }
cmd-line-calc-failed = Calculation Failed
cmd-line-calc-rand-error = '{ $rand }' is not a valid expression for RAND(min,max). MAX must be higher than MIN, both in range from -10000 to 10000.
cmd-line-no-valid-region = Could not get a valid region pointer.
cmd-line-track-usage = Track a position or avatar on the world map (usage: cmd <x, y, z> or cmd name).
cmd-line-track-parse-error = Invalid position. Use cpcampos format: <x, y, z> or <x, y, z>|<fx, fy, fz>|roll.
cmd-line-track-location = Tracking { $region } ({ $position }).
cmd-line-track-avatar = Tracking { $name }.
cmd-line-track-not-found = Could not find avatar matching '{ $name }' on radar.
cmd-line-camera-copied = Camera position { $position } copied to clipboard.
cmd-line-camera-pasted = Camera restored to { $position }.
cmd-line-camera-parse-error = Invalid camera position. Expected: <x, y, z> or <x, y, z>|<fx, fy, fz>|roll (agent-local).
cmd-line-camera-outside-draw-distance = Can't restore camera view because the camera position is beyond draw distance.
# The reference's FSAOEnabled / FSAODisabled name the viewer via [APP_NAME].
cmd-line-ao-enabled = Animation Overrider enabled.
cmd-line-ao-disabled = Animation Overrider disabled.
cmd-line-dice-die = #{ $index } 1d{ $faces }: { $value }.
cmd-line-dice-die-penetrated = #{ $index } 1d{ $faces }-1: { $value }.
cmd-line-dice-success = Success
cmd-line-dice-exploded = Exploded
cmd-line-dice-penetrated = Penetrated
cmd-line-dice-reroll = Reroll
cmd-line-dice-successes = Success: { $count }
# $modifier is the modifier as typed after the faces (`+5`, `>15`), or empty.
cmd-line-dice-total = Total result for { $dice }d{ $faces }{ $modifier }: { $result }.
cmd-line-dice-limits = You must provide positive values for dice (max 100) and faces (max 1000).
# $command is the dice command's configured word.
cmd-line-dice-modifier-invalid = If you want to use a modifier, then you must provide valid modifier number and the type of modifier. Modifier must be in range from -1000 to 1000. Valid modifier types are "+" (bonuses), "-" (penalties), ">", "<" (successes), "r>", "r<", "r" (rerolls), "!p>", "!p<", "!p" (penetrations), "!>", "!<" and "!" (explosions). You can use only one modifier type per roll. Examples: "{ $command } 1 20 + 5", "{ $command } 5 40 > 15", "{ $command } 10 25 ! 25", "{ $command } 15 25 !< 10".
cmd-line-dice-freeze-guard = This operation cannot be completed because the viewer would freeze in an infinite rolling loop. Please change the criteria.
