---
id: viewer-my-environments-status-overwritten
title: My Environments' status messages can be replaced by the item count
topic: viewer
status: done
origin: full nextest runs on 2026-11-30 (nextest fork with rationd)
refs: [viewer-environment-my-environments]
---

Context: [context/viewer.md](../context/viewer.md) and, for the test,
[context/testing.md](../context/testing.md).

## Observation

`environment::test::my_environments_filters_renames_applies_and_deletes` (in
the `e2e` binary) failed in two full nextest runs on 2026-11-30, both at
9314cf95, after passing in the full run of that commit's hook. Both failed in
the same way: after **Apply Only To Myself**, the status line did not show
"Applied to you." within the default 10 s. It showed the item count instead,
"2 of 2 environments".

| Run | Failed backend | Test time | Frames drawn in the 10 s |
| --- | --- | --- | --- |
| 1 | in-process | 19.3 s | 423 |
| 2 | process, after in-process had passed | 44.5 s | 310 |

So it is intermittent and not tied to one backend. Run alone, the test passed
6 times out of 6 in 12 to 13 s: 3 times with stock nextest and 3 times with
the new order.

The viewer kept drawing at 30 to 40 frames per second, so it was not starved.
A longer timeout would not help if the message has been replaced.

Both runs used a new test order: the end-to-end tier runs from the start,
beside the GPU tier and eight long conformance tests. Before, it ran mostly
at the end. The order can change how often the test fails, but a test must not
depend on what runs beside it.

## Suspected cause (as first written, see "Done")

The status line has two writers
(`sl-viewer-environment/src/my_environments.rs`):

- The actions write their result into it (`set_message`).
- `rebuild_my_environments_view` writes the count (`set_status` at its end)
  whenever the list is rebuilt, and it rebuilds on **any** change of
  `InventoryModel` (`model.is_changed()`), whether or not the rows changed.

The test renames an item just before it applies the sky. If an inventory
update from the rename or anything else arrives after the message is written,
the count replaces it. For a user, this means that a message can disappear
almost at once.

The other explanation is that the action never ran, for example because the
menu pick was lost or found no row. The failure can't tell these apart: the
test only checks `/local_sky` **after** the status text.

## To do

- Find out which explanation is right. Run the test with
  `RUST_LOG=info,sl_viewer_environment=debug`: each action logs
  `my-environments: 'apply-local' on …`, and a missing row is a warning. The
  value of `/local_sky` when the test fails also tells them apart.
- If the message is replaced, keep the count from replacing it, e.g. write
  the count only when the shown or total number changed, or give it a text
  of its own. Check the other users of `set_message` in this window, and
  whether the settings picker has the same problem.
- Add a test that does not depend on timing: write a message, touch
  `InventoryModel` without changing any row, and check that the message is
  still there.

## Done (2026-11-30)

**The count did replace the messages.** A unit test shows a message and marks
`InventoryModel` as changed without changing a row
(`an_inventory_change_without_new_rows_keeps_the_message`). Before the fix, the
count was back one frame later.

**Fix:** `rebuild_my_environments_view` still rebuilds the list on every change
of the model, but writes the count only the first time, when the shown or total
number changed, or when the user changed the filters. A second test
(`a_new_count_or_filter_replaces_the_message`) covers the last two. This
applies to every message in the line. The settings picker rebuilds the same
way, but its line only ever shows the count.

**Not proven:** that this caused the two failures. Their reports do not go
back far enough to show the action. Eight more runs with debug logging, beside
four related viewer tests and ten conformance tests, all passed. In the first
one, the rename and the action were only 0.27 s apart, so a slightly later
reply to the folder refresh is enough to trigger the bug. If the test fails
like this again, first check whether `'apply-local' on` is in the debug log.
