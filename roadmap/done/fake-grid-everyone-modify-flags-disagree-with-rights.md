---
id: fake-grid-everyone-modify-flags-disagree-with-rights
title: The fake grid shows a stranger an everyone-modify prim as modifiable, then refuses its material edits
topic: test
status: done
origin: test-e2e-live-pbr-material (2026-12-17)
refs: [test-e2e-live-pbr-material]
---

The fake grid disagrees with itself about a prim whose everyone mask holds
modify:

- `world::as_seen_by` passes modify through to a stranger's update flags.
- `object_rights::effective` never grants everyone modify, as OpenSim's
  `AggregatePerms` (`everyone &= ~Modify`) and its client flags do.
- So the viewer lets a stranger make a PBR edit, and `ModifyMaterialParams`
  refuses every one with 403.

`test-e2e-live-pbr-material` ran into this on its saved-material box. The box
had an everyone mask of all rights, and every PBR edit on it was refused
unseen until the viewer learnt to report the refusal. The stage now makes
Alpha the box's owner.

Making `as_seen_by` drop modify for everyone fixed the disagreement. It
also failed `the_viewer_drives_every_prim_of_the_scripts_scene`: the scripts
scene's broken-script prim (`fixtures/scripts_scene.rs`, `BROKEN`) grants
everyone modify on purpose, so any viewer's script editor can save the script
and show the compile error. That fixture says OpenSim honours such a mask for
a script save.

To settle:

- Check what OpenSim actually does with an everyone-modify prim: its client
  flags, `CanEditScript` and `CanEditObject`.
- Make the flags and every rights check agree.
- Give the broken-script fixture what it needs another way if the answer is
  "no modify for everyone", for example an owner that a stage logs in as.

## Resolution (2026-12-17)

OpenSim grants a stranger no modify from the everyone mask anywhere:
`AggregatePerms` takes it out of everyone's share, which both
`GenerateClientFlags` and `GetObjectPermissions` read. A script save asks
more still: `UpdateScriptTaskInventory` refuses at its first step an agent
that may not modify the prim (`CanEditObjectInventory`, "No permissions to
edit objec") and one that may not both modify and copy the script
(`CanEditScript`, "No permissions to edit script"), and
`GetObjectItemPermissions` gives anybody but the item's owner, its group's
members and a friend with edit rights nothing. So the fixture's note that
OpenSim honours such a mask for a script save was wrong, and it worked only
because the fake grid never checked a save at all.

- `as_seen_by` reads the owner's and everyone's shares from
  `object_rights::Shares`, so the flags and the checks agree by
  construction; a unit test walks every owner and everyone mask for the
  owner and a stranger.
- A save into a prim's contents is asked about before it is handed an
  uploader: `sl-proto` hands step 1 of `UpdateScriptTask` and the
  `Update…TaskInventory` family to the driver
  (`CapsDispatch::TaskItemUpload`, `SimCaps::task_item_upload_response`),
  and the fake grid refuses it in OpenSim's words
  (`task_contents::upload_refusal`). Second Life's words are unmeasured.
- The broken-script prim no longer grants everyone modify. The scripts-scene
  stage and the client test of task script compiles give their agent the
  prim first (`SceneFixtures::give_object`, which the PBR material stage now
  uses too); the client test also checks the stranger's save is refused.

`book/src/gridspec/building.md` § The fake grid's rights records both.
