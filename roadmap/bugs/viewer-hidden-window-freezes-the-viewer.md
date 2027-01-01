---
id: viewer-hidden-window-freezes-the-viewer
title: A viewer whose window is out of sight stands still
topic: viewer
status: bugs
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

## Fix

Not to present by a mode that blocks: `Mailbox` where the surface offers it.
That takes the frame rate's cap away, so it needs one of its own at the
display's refresh rate, and a low one while the window is out of sight. Check
with a hidden, logged-in viewer that the session lives on, and that a link and
an incoming message ask for attention.
