---
id: viewer-window-title-unread-count
title: Unread IM/chat count in the window title
topic: viewer
status: done
origin: debug-settings/chat-lines survey (2026-07-23)
refs: [chat-b4, viewer-window-attention-flash]
---

Context: [context/viewer.md](../context/viewer.md).

Surface pending messages on a minimised/backgrounded viewer: put the
unread IM count into the OS window title (and thereby the taskbar /
window list), updating live as counts change.

## Done (2026-12-23)

- `FSShowMessageCountInWindowTitle` (default off, as the reference), a row in
  the chat tab's "Incoming messages" section. With it on, the primary window's
  title is `(<n>) <title>`, `(99+) <title>` past 99 (the IM well's
  `max_displayed_count`), the plain title at none, cut to 255 characters
  (`LLIMWellChiclet::updateApplicationWindowTitle`,
  `LLSysWellChiclet::setCounter`). `sl_viewer_people::incoming_im`'s
  `show_count_in_window_title` writes `Window::title` only when it changes; the
  plain title is whatever the window had when it first ran.
- The count is `ConversationModel::unread_im_count`, the sum of a new
  per-conversation `unseen` count: the reference's `participant_unread`, which
  `LLChicletPanel::onMessageCountChanged` zeroes only while the session's
  floater is shown and focused. A resident's IM, group or conference line
  counts unless its conversation is the active tab of a shown window; showing
  the window on it, or selecting it in a shown window, clears its share, and
  closing it drops it. The tab badge's `unread` is unchanged.
- Unit tests: the model's count (what counts, the active tab while the window
  is closed, clearing, closing), the title composer and the system against a
  primary window.

## Differences from the planned scope

- **Nearby chat is never counted.** The plan said to aggregate "IM/chat"
  counts with separate toggles for nearby chat and IMs
  (`FSNotifyUnreadChatMessages`, `FSNotifyUnreadIMMessages`). In the reference
  those two switches are something else: the "N unread messages" banner a
  nearby-chat or IM floater shows while it is scrolled up
  (`FSFloaterNearbyChat::updateUnreadMessageNotification`,
  `FSFloaterIM::updateUnreadMessageNotification`). That banner is already in
  [[viewer-window-attention-flash]] ("scrollback unread notices"). The title's
  count is the IM well's, which holds IM, group and conference sessions only.
- **The base title stays ours.** The reference's base is the channel and
  version, followed by a dash and the avatar's name after login. Here it is
  the window's own title (`sl-client-bevy-viewer`).
- **"Seen" means the shown window's active tab**, without the reference's
  check for keyboard focus inside the viewer.

Not checked live: the count only sets Bevy's `Window::title`, which
`bevy_winit` carries to the platform window.
