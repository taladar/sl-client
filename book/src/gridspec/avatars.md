# Avatars

A region tells a viewer about the other residents in it through two
channels that know nothing of each other. The **object stream** carries each
avatar as an object like any other — a full `ObjectUpdate` when it is new,
terse updates as it moves, a `KillObject` when it goes — with an
`AvatarAppearance` and an `AvatarAnimation` beside it. The **coarse feed**
(`CoarseLocationUpdate`) lists everybody in the region every second or so,
one byte to an axis. A viewer draws bodies from the first and its minimap and
radar from the second, and has to cope with a resident who is in one and not
the other.

Measured on 2026-10-08 by two conformance cases:

- `avatar-presence`, two residents standing together, one acting and the
  other only listening: three runs on aditi (in Ahern, a mainland region with
  three neighbours) and five on the local OpenSim (the north-eastern region
  of its 2×2 block; the first from the middle of the south-western one,
  which is roofed with test objects and let nobody climb);
- `parcel-privacy`, on OpenSim only: on aditi our avatars own no land
  (`gridspec-aditi-test-land`).

The fake grid shows its residents to each other as well as the scene's NPCs
(`server-fake-grid-agent-avatars-shared`, since 2026-11-06); its column says
what it sends, and the timings it does not imitate.

## The coarse feed

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| how often it is sent (**held**) | every 1.333 s, the same in all three runs | every 4.54 s | every 1.333 s on `FakeSl`, every 4.545 s on `FakeOpensim` |
| whether somebody moving changes that | no: 1.333 s while the other paced | no: 4.54 s | no |
| whom it lists | everybody in the region, the agent it is sent to included | the same; at most sixty (its source) | the scene's NPCs, the other residents and the agent, with no limit |
| where the agent's own entry stands | second of two in all three runs: the one who logged in first was first | first in one run and second in two: the order of its presence list | last |
| `You` (**held**) | the index of the agent's own entry | the same | the same |
| `Prey` before anything is tracked | absent (−1) | absent | absent |
| `Prey` after a `TrackAgent` for the other resident | still absent in every update of the next twelve seconds. The two are not friends, and no map rights were granted: with them it points at the resident ([Friends and presence](friends.md)) | absent: its encoder never sets it (the code that would is commented out) | absent |
| how a position becomes `X` and `Y` | **rounded** to the nearest metre: 7.64 is 8, 6.85 is 7, 8.35 is 8 | **cut off**: 127.82 is 127, 69.82 is 69 | each flavour's (`CoarseRounding`) |
| how a height becomes `Z` | a quarter of it, rounded: 235.74 m is 59 (236 m), 40.54 m is 10 | a quarter of it, cut off: 226.56 m is 56 (224 m), 29.19 m is 7 | each flavour's |
| a height above what a byte holds | 1,163 m is sent as 255 (1,020 m) | 1,177 m is sent as **0**: anything above 1,024 m is | each flavour's |
| a neighbouring region's feed | each of the three neighbours sends its own, down its child circuit, in its own region's coordinates | the same, from all three | the same, `You` absent |

OpenSim's zero for a height it cannot state is the "height unknown" a viewer
already has to read in a neighbour's entry, so it costs nothing new. Our
viewer skips its own entry by `You` and by the agent's id, so the order of
the list does not matter to it.

## What announces an avatar, and what takes it away

The watcher stood still and the mover left and came back twice: by a
teleport to a neighbouring region and back, and by logging out and in again
at `last`. Times are from the moment the teleport was asked for, and for the
login from its XML-RPC answer.

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| an avatar that does nothing | no object update in thirty seconds. Its `AvatarAnimation` is sent again five to seven times in that time, unasked | nothing at all | nothing at all, on both flavours |
| an avatar pacing back and forth | six to eleven updates a second, as many as the mover is sent of itself | 1.3 to 1.9 a second, the same as its own. Seven a second when it paced into the test objects around the region's centre | the same updates as the mover is sent of itself |
| leaving by teleport: the `KillObject` | 0.27 to 0.40 s after the request — before the mover's own arrival at 0.42 to 0.55 s | 0.19 to 0.24 s, with the mover's arrival | `FakeSl`: as the finish goes out, before the arrival. `FakeOpensim`: none, as the `attachments` census held OpenSim (`appearance.md`), which disagrees with this case |
| leaving by teleport: gone from the coarse feed | in its next update, 0.4 to 0.65 s | in its next, 0.4 to 2.6 s | in its next update |
| a neighbour's avatar | sent down the neighbour's child circuit as a full object 0.44 to 0.57 s after the request, and listed in that region's coarse feed from 1.0 to 1.7 s | the same: the object at 0.2 s, the coarse entry with that region's next update | the same: the object on its arrival there, the coarse entry with that region's next update |
| coming back by teleport: the order | `AvatarAnimation` (0.17 to 0.19 s, while the mover is still on its way), the object (0.45 to 0.56 s), `AvatarAppearance` (0.49 to 0.62 s), the coarse entry (1.2 to 1.5 s) | the object, `AvatarAppearance` in the same instant (0.14 to 0.26 s), `AvatarAnimation` 30 ms later, the coarse entry with the feed's next update | OpenSim's order, in one breath, on both flavours |
| how often each is sent in the fifteen seconds after | the appearance twice, the animations five to seven times | once each (the animations four times in one run of five) | once each |
| the neighbour's copy on return | killed at 0.26 to 0.39 s, before the object arrives in the watcher's own region | killed in the same instant the object arrives | killed in the same instant, on both flavours |
| logging out: the `KillObject` | 0.57 to 0.64 s after the `LogoutRequest` (which is answered at 0.17 to 0.20 s) | 5 to 15 ms | at once: the circuit closes on the `LogoutRequest` |
| logging out: gone from the coarse feed | 0.7 to 1.6 s | in its next update | in its next update |
| logging in: the order | the object 0.86 to 0.97 s after the login's answer, the appearance and the animations 45 to 65 ms later; the coarse entry within 50 ms either side of the object in two runs, 0.3 s after it in the third | the object and the appearance at 0.10 to 0.12 s, the animations 30 ms later, the coarse entry with the feed's next update | the object, the appearance and the animations in one breath, the coarse entry with the feed's next update |

A coarse entry may arrive before the object it belongs to (Second Life, at
a login) and outlive it by a second and a half (Second Life, at a logout),
so a viewer sees a resident it has no body for at both ends of a visit.

## How far an avatar is sent

The watcher dropped its draw distance to 64 m and the mover flew straight up
from beside it for seventy seconds, to about 1,150 m, and hovered there.

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| a draw distance of 64 m and an avatar climbing away | **never taken out of the stream**: no `KillObject` on the way to 1,123 m, nor in the seventy-five seconds after | the same, to 1,150 m | the same: nothing is culled |
| updates of it meanwhile | about thirty in two and a half minutes: a steady climb is not reported, as the mover's own stream showed (`movement.md`) | 200 over the same time | the mover's own, at its flavour's cadence |
| an agent that **arrives** with a draw distance of 64 m while the avatar hovers 1,123 m above | sent the avatar's object 1.2 s after its arrival (the watcher went to a neighbouring region and came back) | sent it too, 1,150 m above, in the scene its arrival brings | sent it in the scene its arrival brings |
| the coarse feed meanwhile | lists it throughout, at `Z` 255 | lists it throughout, at `Z` 0 | lists it throughout, each flavour's way |

So within one region neither grid withholds an avatar for being far away,
whatever the draw distance: the draw distance decides which *neighbouring
regions* an agent holds ([Teleport](teleport.md), *Neighbours and
crossings*), and an avatar in a region the agent holds no child circuit to
is not sent at all. Because nothing was ever taken away, the legs that
would have followed — what a larger draw distance or a camera beside the
avatar brings back, and at what distance it returns — did not run on either
grid.

This is not what `viewer-near-avatar-stuck-coarse-sphere` assumed. That
report, of a resident 622 m up who stayed a coarse dot, was put down to the
draw distance; a same-region avatar almost twice as far off was sent to an
agent with an eighth of that draw distance. What kept that resident out of
the object stream is open again.

## Parcel privacy

A parcel's owner can turn off *avatars on other parcels can see and chat
with avatars on this parcel* (`SeeAVs`, settable over the
`ParcelPropertiesUpdate` capability only). `parcel-privacy` chops a 64 m
corner off the region's parcel, turns it off there, and moves two residents
in and out of it one at a time.

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| the edit | not measured: no land | taken over the capability; the parcel reads back `SeeAVs` false | stored and read back |
| one resident inside, the other outside (**held**) | not measured | the one outside is sent a `KillObject` for the one inside 60 ms after it steps in | `FakeOpensim`: the same, on the step that takes it in. `FakeSl`: nothing is hidden |
| the same, seen from inside | not measured | the one inside **keeps** the one outside in its stream: hiding is one-way | `FakeOpensim`: the same |
| both inside (**held**) | not measured | sent each other again, as full objects, 70 ms after the second steps in | `FakeOpensim`: the same, on the step |
| stepping out | not measured | sent again 60 ms after | `FakeOpensim`: the same, on the step |
| the coarse feed | not measured | lists both to both at every step: the hidden avatar stays on the map | the same |
| the owner | not measured | hidden like anybody else: the owner standing outside its own parcel lost the resident inside it | `FakeOpensim`: the same |

OpenSim's source exempts a viewer in god mode and nobody else.

## Effects and sounds

Two things a viewer sends are meant for the *other viewers* and not for the
simulator: a `ViewerEffect` (a gaze, a pointing, the editing beam, the
spheres and spirals) and a `SoundTrigger` (the sound of a gesture). A region
answers neither. Its whole part is to decide who is sent which, and that is
where the two grids differ in nearly everything. A script's sounds reach a
viewer in four more messages and in the prim's own update.

Measured on 2026-10-13 by the conformance case `effects-sounds`: one avatar
sends, a second one beside it listens, then climbs away in three steps (16,
40 and 125 m). Six runs on aditi (Mauve; the first two wholly on the
sandbox parcel, which bars avatar sounds, the rest on a parcel that lets
everybody's play and at the end on the sandbox's) and seven on the local
OpenSim, one of them as the land's owner. No answer changed between two
runs at the same spot, and each run is now held to 157 of them. A
probe script in a cube makes the script's sounds: it does what its owner
says on a channel.

### Viewer effects

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| who is sent an effect (**held**) | everybody, **the sender too** | everybody but the sender | as the flavour's grid |
| which types (**held**, all twenty and two that are none) | every type but floating text (type 0), the unknown ones included | every type | as the flavour's grid |
| how far (**held**) | at 122 m as at 3 m: no range | no range — but a message of **nothing but gazes and beams** only to a viewer whose **camera** is within 10 m of the sender's avatar: lost at 16 m, and back at once with the camera put beside the sender and the avatar left where it hovers | the same rule, by where the session's camera last was |
| the agent an effect names (**held**) | made the sender, whoever the viewer named: the other avatar, a stranger, nobody | passed on as the viewer wrote it | as the flavour's grid |
| the payload (**held**) | a gaze, a pointing and a beam have to **begin with the sender's id**: one of the other avatar's, one of three bytes, of none, and a beam of 255 bytes are dropped (a gaze with a byte too many is passed on); a sphere is passed on with no payload and with 255 bytes | passed on, whatever it is | as the flavour's grid |
| duration and colour (**held**) | as sent: no time, minus five seconds, a billion | as sent | as sent |
| three effects in one message (**held**) | one message of three | one message of three | one message of three |
| the same effect twice, twenty in a second (**held**) | each passed on | each passed on | each passed on |

OpenSim's source names its two exceptions *discardable*
(`Scene.ProcessViewerEffect`): a message is held back only when every effect
in it is a `LookAt` or a `Beam`. That is why a pointing and a sphere still
arrive from 125 m. Both grids send effects down a child circuit as well
([Teleports](teleport.md)).

### A viewer's sound

A viewer states the sound, a gain, a region handle and a position, and
leaves the owner, the object and the parent nil.

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| who is sent it (**held**) | everybody, the sender too | everybody **within 100 m of where the sound is said to be**, the sender too | as the flavour's grid, by where each avatar last arrived |
| how far (**held**) | stated 15, 40, 90, 110 and 150 m above the sender, and heard by a listener 121 m off: always passed on | stated 15, 40 and 90 m up: passed on; 110 and 150 m up, and to a listener 126 m off: not | as the flavour's grid |
| a position outside the region (**held**) | passed on | not (it is more than 100 m from anybody) | as the flavour's grid |
| whose it says it is (**held**) | owner and object the sender, **parent nil** | owner, object **and parent** the sender | as the flavour's grid |
| gain 2.5, −1 and 0 (**held**) | passed on as stated | passed on as stated | passed on as stated |
| a nil sound, a sound nobody has (**held**) | passed on | passed on | passed on |
| the handle of another region (**held**) | passed on with that handle | passed on with that handle | passed on with that handle |
| ten in a second (**held**) | all ten | all ten | all ten |
| on a parcel that **bars avatar sounds** | nobody is sent it, not even the sender (the sandbox parcel, `AnyAVSounds` false and our avatars not in its group; **held**) | the same (measured once as the land's owner, who turned both switches off and on again) | nobody is sent it where the sender's parcel says `any_av_sounds` false; group membership is not modelled |

A region does not look at what it passes on. The listener has to: clamp the
gain, skip a nil sound, and place a sound by the handle it states.

### A script's sounds

What the two avatars were sent for each call, the owner and the other alike
unless said otherwise. *update* is a full `ObjectUpdate` of the prim, with
its sound fields.

| call | Second Life | OpenSim |
| --- | --- | --- |
| `llTriggerSound` (**held**) | `SoundTrigger`: owner, object the prim, **parent nil**, at the prim | the same with **parent the prim** (it is its own root) |
| `llPlaySound` (**held**) | `AttachedSound`, flags none — and an update where the prim's flags still said *stop* | `AttachedSound`, flags none |
| `llLoopSound` (**held**) | `AttachedSound` flags *loop* **and** an update: the sound, gain, *loop*, radius 0 | an update alone: the sound, gain, *loop*, **radius 100** |
| `llLoopSoundMaster`, `llLoopSoundSlave` (**held**) | the same with *loop\|master*, *loop\|slave* | the same in its update |
| `llPlaySoundSlave` (**held**) | `AttachedSound` flags *slave\|pending* | flags *slave* |
| `llAdjustSoundVolume` (**held**) | `AttachedSoundGainChange` and an update at the new gain | `AttachedSoundGainChange` |
| `llStopSound` (**held**) | `AttachedSound` with a nil sound, flags *stop*, and an update: no sound, *stop*, no owner | an update: no sound, *stop*, the owner still named |
| `llPreloadSound` (**held**) | `PreloadSound`, owner the owner | `PreloadSound`, **owner the prim** |
| `llSetSoundQueueing(TRUE)` (**held**) | an update, flags *queue\|stop* | nothing; the next `llPlaySound` carries *queue* |
| `llSetSoundRadius(5)` (**held**) | an update, radius 5 | nothing; the next loop's update carries radius 5 |
| `llTriggerSoundLimited`, box around both (**held**) | `SoundTrigger`, gain 0.50 | `SoundTrigger`, gain 0.49 |
| the same, box elsewhere (**held**) | nothing | nothing |

| how far a script's sound is sent (**held**) | Second Life | OpenSim |
| --- | --- | --- |
| `llTriggerSound` | at 15 and 36 m; not at 121 m | at 17 and 40 m; not at 126 m |
| `llPlaySound`, `llPreloadSound` | at every step | at every step |

| an arrival beside a looping prim (**held**) | Second Life | OpenSim |
| --- | --- | --- |
| what says so | the prim's full update: the sound, gain, *loop* | the same |
| a sound message | none | none |

Neither grid sends an arriving viewer a `PreloadSound` or an
`AttachedSound`: a loop that is already running is on the prim.

Collision sounds are the simulator's. A physical prim dropped from three
metres onto a physical 4×4 m slab and bouncing off it onto the ground
(`e2e`'s `two_physical_prims_meeting_sound_as_the_grid_triggers_it`,
2026-12-17):

| a physical prim's collision | Second Life | OpenSim |
| --- | --- | --- |
| on a wooden prim | `SoundTrigger` `063c97d3…` (`SND_WOOD_WOOD`), gain 0.84–1.12 | `SoundTrigger` `be7295c0-…-0803203c9a66` (OpenSim's wood on wood), gain 1.0 |
| on the ground | `SoundTrigger` `cbe75eb2…` (`SND_STONE_DIRT_02`), gain 1.11–2.79 | `SoundTrigger` `be7295c0-…-0807200c9a66`, gain by impact speed (0.03–1.0) |
| how many for one impact | one, from one of the two prims | one, from one of the two prims |

Second Life's gain goes past 1; the reference clamps a source's gain to
1 (`LLAudioSource::setGain`), and so does our mixer. OpenSim plays a sound
only for a contact that starts (`SceneObjectPart.PhysicsCollision`), so a
prim whose physics is switched off and on while it lies on another keeps
that one among what it touches and lands on it again in silence.

The reference makes no collision sound of its own and drops a trigger
naming one of its grid's material-pair sounds while `EnableCollisionSounds`
is off (`LLMaterialTable::isCollisionSound` in `process_sound_trigger`).
Neither ground sound is in those tables, so the setting leaves them be, on
both grids. Our viewer does the same. It used to play a material sound of
its own wherever it found two physical prims touching, on top of the grid's:
four sounds for the one OpenSim triggered on a drop, the rest at the
bounces.

**Not measured:** a sound in a neighbouring region (whether a `SoundTrigger`
goes down a child circuit); what a parcel's *group only* switch lets through
for a member; `llSetSoundRadius` and a listener beyond it; a script's sound
from a child prim of a linkset; an avatar's collision sounds.

### What the fake grid does about them

`sl-fake-grid` passes a viewer's effects and sounds on by its flavour's
rules (`relays.rs`, `ImitatedGrid::relay_policy`), the way it routes local
chat: the session that received them publishes them to the region and every
session's watcher asks the policy whether its own avatar is sent them.
`effects-sounds` runs its viewer legs offline on both flavours and holds
them to 95 of the answers above. Distance is from where the region's avatar
controller has an avatar standing, and the camera rule from the last
`AgentUpdate`; those two are checked by unit tests of the policy. A
timeline can show a session effects and sounds of its own making
(`Action::Effects`, `TriggerSound`, `AttachSound`, `AdjustAttachedSound`,
`PreloadSounds`).

A script's sounds are told as each grid tells them
(`RelayPolicy::script_sounds`): on the Second Life flavour a loop, a stop
and a change of volume each come in a message of their own beside the
prim's full update, which states every change of the prim's sound — the
stop and the queueing switch too, and a played sound ending a stop; on the
OpenSim flavour the prim's update alone states a loop and a stop, a change
of volume comes as `AttachedSoundGainChange` alone, and the queueing switch,
the radius and the volume change on the prim unannounced, as
`SoundModule` changes them. A triggered sound and a preload reach as far,
and name the parent and the owner, as each grid's do. `effects-sounds` runs
every leg offline on both flavours and holds them to all of the above but
the parcel that bars avatar sounds, which the fixtures name on Second Life
alone.

### What our viewer does with them

It turns another avatar's gaze into a head turn and its pointing into a
reach, and ignores an effect whose source is itself — which is what Second
Life's echo of every effect needs. It draws no beam, sphere or edit sparkle
(`viewer-viewer-effect-render`), and of its own it sends a pointing only: no
gaze and no beam (`viewer-lookat-faithful`). A gaze it does send will be
dropped by Second Life unless its payload names the agent itself.

Sounds from both roads go through one place, as in the reference: a
`SoundTrigger` is muted by owner or object, clamped by the mixer and placed
by its region handle, and since this measurement a trigger with a nil sound
asks for nothing. A loop that arrives as an `AttachedSound` *and* in the
prim's update, as Second Life sends it, starts once; `llStopSound` ends it
in either grid's form; and a prim's update that names no sound leaves a
one-shot playing, which Second Life's update after an `llPlaySound` relies
on. All of that is unit-tested in `world_sounds.rs`. A gesture's sound step
(`sl-viewer-gestures`) only sends the `SoundTrigger`, so the viewer hears
its own gesture from the grid's echo, which both grids send, and not at all
on a parcel that bars avatar sounds. Another resident's gesture sound is the
trigger whose object is its owner, and the viewer drops it while
`EnableGestureSounds` is off, as the reference does.

## Animations

A viewer starts and stops its avatar's animations with an `AgentAnimation`,
a list of `(animation, start)` pairs, and the simulator states the avatar's
whole set back to every viewer in view in an `AvatarAnimation`: each
animation with the sequence number it was started under, an
`AnimationSourceList` naming who started it, and a `PhysicalAvatarEventList`.
A stop is an animation dropping out of a later statement.

Measured on 2026-10-19 by the conformance case `animations`: one avatar
starts and stops animations, a second one beside it listens. Five runs on
aditi (Mauve, the build location; the last with every answer held) and
three on the local OpenSim. On Second Life both test avatars wear an
animation overrider, so their sets are never quiet; each leg looks only at
the animations it is about.

### What the extra animations on Second Life are

The assets that are no built-in in a Second Life avatar's set
(`gridspec-agent-movement` and `gridspec-sit-stand` saw two to five of them
beside the locomotion state) are **the avatars' own overrider**:

| entry | what names it as its source |
| --- | --- |
| three to five assets | an object **attached to the avatar** — the overrider's scripts' `llStartAnimation` |
| one asset in place of `stand`, `falldown` or the posture | the **nil id**: the default posture, replaced by an `llSetAnimationOverride` |
| a built-in the agent started | the agent itself |

So a Second Life avatar with an overrider never states `stand`: the posture
slot holds the overrider's own animation. The reference's reset (a stop of
the nil id, sent by *Stop animations*) clears that override, and `stand` is
back at once under a new number (**held** as each leg's change only). OpenSim
stated exactly one built-in for the posture throughout.

### What a request is answered with

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| a start of a built-in (`clap`) (**held**) | stated to both — under a number above every other entry's in two runs of four; the overrider's restarts number past it in between | under a number above every other entry's (**held**) | as the flavour's grid |
| the same start again while it plays | nothing in one run, a restart under a new number in another | a statement of the set unchanged (**held**) | nothing on `FakeSl`; the unchanged set on `FakeOpensim` |
| a stop (**held**) | stated to both: it drops out | the same | the same |
| a stop of what is not playing (**held**) | nothing | the set unchanged | as the flavour's grid |
| two started in one message (**held**) | one statement holding both | the same, in the message's order after the default | the same |
| two stopped and a third started in one message (**held**) | one statement | the same | the same |
| an id no animation has (**held**) | started and stated like any other, and stopped | the same | the same |
| a one-shot left playing for fifteen seconds (**held**) | never dropped by the grid | the same | the same |
| `stand` stopped by hand | nothing changed (the overrider's posture held the slot) | the set unchanged: the default stays (**held**) | the set unchanged on `FakeOpensim`; nothing on `FakeSl` |
| `stand` started by hand | added beside the overrider's posture, as the agent's | nothing changed (**held**) | nothing changed |
| `walk` started and stopped by hand (**held**) | stated, and dropped | the same | the same |
| typing begun and ended (`ChatFromViewer` types 4 and 5) (**held**) | no `type` added by the grid | the same | the same |
| the away control set and cleared (**held**) | no `away` added by the grid | the same | the same |
| the reset, a stop of the nil id | the overrider's posture cleared: `stand` restarted | nothing changed, the set restated (**held**) | nothing changed |

Both grids leave every stop to the viewer: a one-shot the viewer never
reports finished stays in the set. The reference sends that stop itself
(`LLAgent::requestStopMotion`) — and starts `type` and `away` itself too.

### What a statement holds

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| the agent's own set at rest (**held**) | restated every second or two (the overrider's churn: seven to ten statements in twelve seconds) | never restated (**held**: none in twelve seconds) | never restated |
| sources in a statement to the agent itself (**held**) | **one per entry**: nil for the posture, the agent for what it started, the object for a script's | **only the objects'**, and those entries first (`LLClientView.SendAnimations`) | as the flavour's grid |
| sources in a statement to another viewer (**held**) | **only the first entry's**, and that one nil | none | as the flavour's grid |
| the `PhysicalAvatarEventList` (**held** offline) | one empty block in every statement | none | as the flavour's grid |
| the order of the entries | as the overrider left them | the default first, then the rest in the order started | the default first, then the rest in order |
| the sequence numbers the two viewers are sent (**held**) | the same | the same | the same |

Because the source list is positional (the reference reads entry `i`'s source
from block `i`), OpenSim's habit of putting the scripted entries first is
what makes its shorter list line up.

### A script's animation

A probe in a cube of the agent's asks for `PERMISSION_TRIGGER_ANIMATION`
(granted), then starts and stops the built-in `dance2` (live grids only).

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| the permission request (**held**) | `TRIGGER_ANIMATION` (16) | the same |
| `llStartAnimation` (**held**) | stated to both, sourced to the cube | the same |
| `llStopAnimation` (**held**) | dropped for both | the same |
| the agent's own stop of the script's animation (**held**) | dropped | the same |
| the cube deleted while its animation plays (**held**) | **nothing**: the animation stays, still sourced to an object that is gone | the same |

So a viewer's *Stop animations* is the only way out of an animation whose
object is gone, on both grids.

### What the fake grid does about them

`sl-fake-grid` keeps each session's set (`animations.rs`,
`ImitatedGrid::animation_policy`): it starts from `stand`, folds every
`AgentAnimation` in, and states the set back to the agent by its flavour's rules
— after every request on `FakeOpensim`, after a change on `FakeSl`; sources and
the empty physical block on `FakeSl`. Every statement the agent is sent, the
region's other viewers are sent too, under the same numbers, in the shape a
statement to somebody else takes (`animations::Observed`). `animations` runs
every leg offline on both flavours, the script's included, and holds them to
both columns above; `animation-play-stop` joined the offline list. It wears
no overrider, so its idle set is `stand` alone, which cannot tell Second
Life's one source from one per entry: that answer stays held on the live
grids.

### What our viewer does with them

It reads each statement as the whole set: an animation missing from it is
eased out, one under a new sequence number is restarted, and the pose ignores
the sources and the physical block — what both grids' shapes need. Only the
Animation Explorer (World ▸ Animation Explorer, `animation_explorer.rs`)
reads the sources of the own avatar's set: each `(source, animation)` pair a
statement newly lists is recorded with its time, the newest 100 kept, a pair
without a source entry or with the nil source (Second Life's default) is no
pair, and the own agent's pairs are recorded only while the window is open,
as the reference's `RecentAnimationList` does. Its Stop sends the
animation's stop, Stop and Revoke also a `RevokePermissions` naming the
source with every bit, and Blacklist blacklists the asset. `e2e`
(`animation_explorer::an_objects_animation_is_listed_and_stopped_and_revoked`)
sits the avatar on the fake grid's pose ball and checks the row and what the
grid hears.
`e2e_two_avatars`
(`the_own_animations_are_stated_back_as_each_grid_states_them`) types in the
chat bar on each fake flavour and checks that the typing animation it starts
comes back in its own set, in the flavour's shape, and drops out when it
stops. It sends the stop of a one-shot that has run out itself
(`motion_stops.rs`), which both grids rely on.

Its *Stop animations* is the reference's, under Avatar ▸ Avatar Health
(`stop_animations.rs`): *Stop Avatar Animations* (`Alt+Shift+A`) stops the
own avatar's signalled set but `do_not_disturb` and `sit_ground_constrained`,
locally and in one `AgentAnimation`, then sends the reset and starts `stand`
again unless the avatar sits on the ground. *Stop Avatar Animations & Revoke
Permissions* also revokes `TRIGGER_ANIMATION` and `OVERRIDE_ANIMATIONS` from
every script in the region, by naming the region's id, and stands the avatar
up from an object, while `RevokePermsOnStopAnimation` is on (the default).
`e2e`
(`stop_animations::both_stops_reach_the_grid_as_the_reference_sends_them`)
checks what each makes both fake flavours hear.

Its *Resync Animations* is the reference's too, under World
(`resync_animations.rs`, `Ctrl+S`): every animation of the set each avatar and
animesh in view was last stated starts again from its first frame at the same
moment, so looped dances begun at different times line up again in this
viewer. It sends nothing, so neither grid hears of it, and it restarts what
the set still lists though it no longer plays — a motion stopped locally from
the Animation Explorer, a gesture that has played out — as the reference's
does, while an animation the grid dropped keeps easing out. `e2e`
(`resync_animations::a_resync_restarts_the_animation_the_avatar_plays`) sits
the avatar on the fake grid's pose ball and reads, through the automation's
`animations` probe, the pose start again under the number the grid gave it.

## What the fake grid does about it

`sl-fake-grid` keeps each region's residents in its world (`world::Resident`):
what the region's other viewers are shown of each agent — its object, its
appearance and its animations — from its arrival to its departure. An arrival
is introduced to the others in OpenSim's order, object, appearance and
animations in one breath; a newcomer is sent everybody already there in its
arrival burst, however far off; a sit, a stand and a teleport within the
region re-send the object; every terse update the region's avatar controller
sends an agent of itself goes to the others too, at the same cadence; and a
logout, a teleport away or a walk over a border kills it for them. What an
avatar wears follows its body, a HUD never.

The coarse feed goes out on each flavour's timer: the NPCs, the other residents
and the agent, each cut down the way the flavour's grid does it, with `You` on
the agent's own. A child circuit is sent its region's residents as full objects
and the region's own feed, with no entry for the agent and no `You`.
`FakeOpensim` hides a resident on a parcel whose `SeeAVs` is off from every
viewer not on it (`PresencePolicy`), as the table above has it; `FakeSl` hides
nobody, Second Life's answer being unmeasured.

What it does not imitate is the timing: everything goes in the breath that
caused it, and Second Life's repeats of an idle avatar's animations and of an
arrival's appearance are not sent. A teleport away is the `attachments`
census's: Second Life's region kills the avatar — for the agent itself and the
viewers left behind — as the finish goes out, OpenSim's kills nothing, and
neither kills what the avatar wears ([Appearance](appearance.md),
*Attachments*). This case saw OpenSim kill the avatar for the viewer left
behind; the census, which holds its answer, did not.

`avatar-presence` runs whole offline on both flavours and holds them to the
interval, the self-listing, `You` and the far avatar staying in the stream;
`logout-seated` joined the offline list.

## What our viewer does with it

It keeps the two channels apart, which is what both grids need. A resident
in the object stream is a body and an exact radar position; one only in the
coarse feed is a placeholder and an approximate position; and an avatar
whose object is killed while the feed goes on listing it — a resident who
stepped onto a hidden parcel, or left for a neighbouring region the viewer
holds — falls back to the placeholder with the feed's next update and is a
body again when the object returns. `e2e_two_avatars` checks that round
trip on the radar
(`a_resident_out_of_sight_stays_listed_coarsely_and_returns`), beside the
existing checks of an arrival and of a neighbour's coarse-only resident.
Against the live grids, two of our viewers list each other on the radar and
one offers the other a teleport from its row, on OpenSim and on aditi
(`a_live_teleport_offer_is_declined_in_silence_and_then_taken`).

Not checked by a test: the placeholder at a coarse height of zero, which is
what OpenSim sends above 1,024 m.

## Render info

Two capabilities state what an avatar costs. **`AvatarRenderInfo`** is how
the viewers in a region tell each other's complexity: each viewer POSTs
`{agents:{<id>:{weight, tooComplex}}}` for the avatars it draws, every 60 s,
and GETs `{agents:{<id>:{weight}}, reportinglimit, overlimit}` every 15 s
(Firestorm's `llavatarrenderinfoaccountant.cpp`) — the weights it shows for
others, and the "N residents render you as a jellydoll" notice from the two
counts. **`AttachmentResources`** tells an agent what the scripts it wears
use.

Measured on 2026-10-21 by the conformance case `avatar-render-info`, two
residents together: B reports A, A reports itself, B reports A again as too
complex, and both read. Our client has no render-info request yet, so the
case speaks the capability raw. Five runs on aditi — three in the sandbox the
build location is in, where about ten other residents' viewers report on A
and B as well, and two in Ahern, which nobody else was in — and three on the
local OpenSim.

### `AvatarRenderInfo`

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| whether it is granted | only to a seed request that **names** it: aditi left it out of our seed until the client asked for it | never | never (`protocol-avatar-render-info`) |
| the read before anyone reports | `200`, LLSD: `{agents:{}, overlimit:0, reportinglimit:0}` | — | — |
| an entry of `agents` | `{weight}`, an integer; nothing else | — | — |
| whom `agents` lists | every avatar of the region somebody has reported on, the reader included: in the sandbox, A and nine or ten other residents | — | — |
| a report | `200` with an empty map, `{}`, in LLSD | — | — |
| one report alone | stated as sent, 0.2 s later, to the subject and to the reporter alike | — | — |
| a second report, of A by A itself | counted (`reportinglimit` 2), but the weight stated is neither report nor their mean: 174,738 for reports of 123,457 and 345,679, the same in both runs | — | — |
| a third, B's again, `tooComplex` | 26 to 57 s later A's weight is 146,398 and 146,230, below every report of ours, and B is listed at 25,054 although nothing of ours reported B: the region states figures of its own | — | — |
| `reportinglimit` | how many reports there are of the reader: 0, 1, 2, 3 as the three came in — reports, not reporters, since B's two count twice | — | — |
| `overlimit` | stayed 0 after the `tooComplex` report, in both runs in Ahern; in the sandbox it went to 1 in one run of two, where another resident's viewer may have counted | — | — |
| a report of an agent nobody is, an empty map, a body that is no map, an entry that is no map | `200` and `{}`, every one: nothing is refused | — | — |
| `PUT`, `DELETE` | `405`, `text/plain`, "Method Not Allowed" | — | — |

So a lone report is the weight, and anything more is the region's own
reckoning, which the census could not reduce to its reports. In the sandbox
other viewers stated A between 23,466 and 38,486 and B near 25,900, so the
25,054 Ahern gave B is about B's real complexity. A viewer cannot tell a
reported weight from a reckoned one, and does not need to: it shows the
number.

### Attachment resources

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| whether it is granted | yes | yes | yes |
| the label | `application/llsd+xml` | `text/html;charset=UTF-8`: the handler states none, and the HTTP server's default stands over the same LLSD | each flavour's (`ImitatedGrid::attachment_resources_label`) |
| the shape | `{attachments:[{location, objects:[{id, is_group_owned, location, name, owner_id, resources}]}], summary:{available, used}}`, `location` an array of three reals | the same | the same |
| what is listed | the scripted attachments, by attachment point, HUDs included: the test avatar's overrider is three, on `ATTACH_CHIN`, `ATTACH_LWING` and `ATTACH_HUD_TOP_LEFT`; nothing unscripted | the scripted attachments; nothing worn is `attachments: []` | the same |
| how a point is named | the LSL constant's name: `ATTACH_RIGHT_PEC` | the same | the same |
| an object's `resources` | `memory`, 65,536 for one Mono script, and `urls` when it holds one | `urls` when it holds one; never `memory` | as the flavour's grid, `urls` the count its scripts hold (stated as 0 for none, which neither grid was asked) |
| `summary.available` | `memory` -1 (no limit) and `urls` 38 | the same | the same |
| `summary.used` | the sums: 327,680 bytes for the overrider, 393,216 with the cube | `memory` 0 whatever is worn; `urls` the sum | as the flavour's grid |
| a URL asked for by a prim and the prim then attached from the world | granted, and still held worn: `urls` 1 | the same | the same |
| the attachment taken off | gone from the next report | the same | the same |

Our client reads the report on both grids, whatever the label
(`Command::RequestAttachmentResources`).

### What the fake grid does about it

Each flavour answers `AttachmentResources` with what the agent wears that
holds a script (`attachments::resources_report`, kept current with every
flush), labelled as its grid labels it: by point, under its LSL constant,
with a Mono script's memory on Second Life and none on OpenSim, and the URLs
its scripts hold. `tests/scripts.rs` holds the report on both flavours.

The Second Life flavour grants `AvatarRenderInfo`; the OpenSim flavour
refuses it. The region holds every report its viewers send
(`sl-fake-grid` `render_info`) and answers each one `200 {}`, whatever it
holds, and a `PUT` or `DELETE` `405`. Before any report its statement is
`{agents: {}, overlimit: 0, reportinglimit: 0}`. A lone report is stated as
sent, to every reader, and `reportinglimit` counts the reports of the reader.
Two rules are the fake grid's own, because Second Life's could not be worked
out from what was measured: the latest report of an avatar is its stated
weight, and a report is held for five minutes. `overlimit` stays `0`, as it
did on Second Life. The census runs on both flavours, the scripted cube's
legs included. Each holds everything except what Second Life states of its
own reckoning (B in the statement, and the report of B that nobody of ours
sent).

### What our viewer does with it

Our viewer reckons each avatar's complexity itself and jellydolls by it
(`viewer-avatar-complexity-limit`). On a region that grants
`AvatarRenderInfo` it uses the reference viewer's timing: it reads the
statement on arrival and every 15 seconds after. Five seconds after arrival,
and every 60 seconds plus two per avatar after that, it reports each avatar in
its region that it has scored. Each report carries our score and whether that
score or the attachments' area is past our limit (`tooComplex`). The region's
stated weight is shown in the radar's Reported column and on the name tag's
complexity line (`Complexity: N (reported M)`). The counts about our own
avatar raise the reference's notice, "Your avatar complexity is N. You may
not be rendered by …", under its rules: not in the first 70 seconds, not
within five minutes of the last notice unless that one is still showing, and
only for a change of more than a tenth in the share of viewers not rendering
us. Since `overlimit` never moved on Second Life, the notice has only been
seen in unit tests. On OpenSim nothing is ever asked or told. There is no
floater for the attachment report yet (`viewer-script-limits`).
