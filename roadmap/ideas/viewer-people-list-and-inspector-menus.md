---
id: viewer-people-list-and-inspector-menus
title: The avatar menus of the Friends and contact-set lists and the inspector
topic: viewer
status: ideas
origin: found while building viewer-avatar-moderation-actions (2026-12-29)
refs:
  [
    viewer-avatar-moderation-actions,
    viewer-minimap-menu-avatar-actions,
    viewer-inspector-popups,
    viewer-recent-people,
  ]
---

Context: [context/viewer.md](../context/viewer.md).

Two of the reference's avatar menus have no counterpart here, so their
entries, Freeze and Eject among them, cannot be offered:

- the Friends list and the contact-set list open the People context menu
  (`menu_people_nearby.xml`) on a right-click. Ours have an action column
  only; the Recent list already has that menu (`RECENT_MENU` in
  `recent.rs`), which both could share;
- the avatar inspector has a gear menu
  (`menu_inspect_avatar_gear.xml`), with Freeze, Eject and Kick among the
  rest. Ours has buttons for Profile, IM, Add Friend and Offer Teleport.

The moderation entries come ready made: `sl_viewer_map::moderation` has the
menu lines and their conditions, and `RequestModeration` carries the pick.

Reference (Firestorm, read-only): `llpanelpeoplemenus.cpp`,
`llpanelpeople.cpp`, `fspanelcontactsets.cpp`, `llinspectavatar.cpp`.
