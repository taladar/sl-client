---
id: viewer-hidden-window-freezes-the-viewer
title: A viewer whose window is out of sight stands still
topic: viewer
status: done
origin: the live check of viewer-os-slurl-handler-linux (2027-01-01)
refs: [viewer-os-slurl-handler-linux, viewer-announce-incoming-im]
---

Context: [context/viewer.md](../context/viewer.md).

## Observation

Measured on niri with Mesa, a release build on its login screen. While its
window is on a workspace that is not shown, or scrolled out of view, the viewer
runs no frames at all. Its automation socket left a `hello` unanswered for 30 s
four times in a row, and a `SIGTERM` was acted on only when the workspace was
shown again.

Everything the frame loop does therefore waits for the window to be seen:

- a Second Life link handed over from a browser
  ([[viewer-os-slurl-handler-linux]]) is taken at once by the bus connection,
  but followed only then;
- the desktop is not asked for attention, neither for such a link nor for an
  incoming message ([[viewer-announce-incoming-im]]), though a window out of
  sight is when that is wanted.

Not measured: what a logged-in viewer does. Its session may run dry as well,
and the region then drop the circuit.

## Cause

The window keeps Bevy's default present mode, `Fifo`. On Wayland the swapchain
then waits for the compositor's frame callback, which never comes for a hidden
surface. With `MESA_VK_WSI_PRESENT_MODE=mailbox` in the environment the same
hidden viewer answered at once and ran normally.

## Done (2027-01-01)

- **Presenting** (`sl-viewer-preferences/src/preferences_graphics.rs`): on
  Wayland, vertical sync is the `Mailbox` mode, which neither blocks nor tears,
  and the viewer paces itself by the monitor's refresh rate. Elsewhere nothing
  changes.
- **Out of sight** the viewer runs at 10 frames a second. Wayland says so by
  the `suspended` state of the toplevel, which winit reads and drops, in its
  current code too; a fork of winit 0.30.13 reports it as `Occluded`.
- **Attention** (`sl-client-bevy-viewer/src/window_attention.rs`): Bevy takes a
  new window for focused until an event says otherwise. None comes for one the
  desktop opened in the background, so the viewer asked for no attention until
  the user's first visit. The focus is now read once from the platform window.
- **The world map** (`sl-viewer-map/src/world_map.rs`): found on the way. A
  link, or a Show on Map, was dropped as long as the map had not been opened
  once by hand.

Measured on niri with a viewer logged in to the local OpenSim: 10 frames a
second out of sight and 60 in view. Out of sight it logged in, stayed logged
in, and took a message and a link, both of which marked the window urgent. A
`SIGTERM` logged it out in about a second. Those runs were under two minutes
long, and no other compositor or driver was tried.
