---
id: test-e2e-experience-profile-opens-the-neighbouring-row
title: The experience-profile stage once opened the neighbouring row's profile
topic: test
status: bugs
origin: the commit hook's full suite for viewer-window-title-unread-count (2026-12-24)
refs: []
---

Context: [context/test.md](../context/test.md).

## Observation

The commit hook's full suite (5723 s, a loaded machine) failed
`windows::test::an_experience_profile_shows_its_location_word_and_its_group`
on its `::in_process` backend on the fake grid. The `::process` backend of the
same run passed, and both passed in 4.5 s when the test ran alone.

The stage's `experience_profile` helper finds the Allowed table's row named
"Fake Grid Tour", clicks it, presses Profile and waits for the text
"Fake Grid Tour" in the window `experience-profile#…e40001`. That wait ran out
after 60 s with no matching node. The failure screenshot shows why: the
selected row was the second one, "Fake Grid Weather", and the open profile was
Weather's. The click landed on the neighbouring row, so the Tour profile the
test waited for was never asked for. Nothing in the viewer or grid log stands
out.

## Suspected cause

The row is located by its name and then clicked at the place it had when it
was found. If the table re-sorts or repopulates between the two (a name or
rating resolving late under load, or the Allowed list's reply landing after
the first layout), the click goes to whichever row has moved into that spot.

## To find out

Check whether the Allowed table can reorder after its rows first appear (late
names or a second reply), and whether the e2e `click` resolves its locator
again right before the pointer event or reuses the box it found. If the table
can reorder, the helper should wait until the row it wants is selected before
it presses Profile.
