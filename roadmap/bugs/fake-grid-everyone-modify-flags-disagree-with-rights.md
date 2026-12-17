---
id: fake-grid-everyone-modify-flags-disagree-with-rights
title: The fake grid shows a stranger an everyone-modify prim as modifiable, then refuses its material edits
topic: test
status: bugs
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
