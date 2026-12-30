# Appearance

Appearance is how an avatar looks: the **wearables** and **attachments** it has
on, and the **baked textures** that combine them into the final rendered skin.
This is one of the more involved subsystems because the heavy lifting (baking)
moved from the client to the server over the years.

## Wearables and attachments

- A **wearable** is an inventory item worn in a slot. Slots come in two kinds:
  *body parts* (shape, skin, hair, eyes — exactly one each) and *clothing/extra*
  layers (shirt, pants, shoes, jacket, gloves, skirt, alpha, tattoo, physics,
  universal, …, which can stack). Each wearable references the inventory item
  that defines it.
- An **attachment** is an object rezzed onto an attachment point on the avatar's
  body (or HUD). Attaching, detaching, dropping and wearing-from-inventory have
  their own [attachments](attachments.md) chapter.

The client tells the region what it is wearing (`Command::SetWearing`) and can
fetch the current set (`Command::RequestWearables`, → `Event::AgentWearables`).

That legacy pair is OpenSim's record of the outfit. Second Life keeps the
outfit in the **Current Outfit Folder** alone — links to the worn items, a
clothing link's description its layer's order token — and answers
`AgentWearablesRequest` with four fixed placeholder items whatever is worn
(`Wearable::is_placeholder_outfit` recognises them). A viewer there reads the
folder; the viewer here does. On OpenSim it takes the outfit from the answer,
and from the folder only the order of the layers within a slot, so the bake it
composites there stacks them as Second Life's would; where no link carries a
token, the answer's own order stands. Moving a layer is nothing but rewriting
its slot's tokens (`Command::UpdateInventoryItem` on the links): Second Life's
reply steps the folder's version, which asks for a new bake, while OpenSim
answers nothing, so a viewer that composites there has to follow its own
change. Where each grid keeps the outfit, and
what each answers every way of changing it, is measured in the *Grid behaviour*
part's [appearance chapter](../gridspec/appearance.md#outfits).

## Baking: client-side vs server-side

To render an avatar, the layered wearables must be composited into a small set
of **baked textures** (head, upper body, lower body, …). Historically the
*client* did this and uploaded the results; modern Second Life does it
*server-side*:

- **Legacy** — the client composites and uploads via the `UploadBakedTexture`
  capability, then tells the region the resulting texture ids.
- **Server-side ("Sunshine")** — the client sends its wearables/visual params
  and the region bakes, via the `UpdateAvatarAppearance` capability. The client
  requests this with `Command::RequestServerAppearanceUpdate`.

The request names a Current Outfit Folder version, and the grid bakes that
version. If the outfit changes while a request is in flight, the bake answering
it may show the old outfit. The viewer (`sl-viewer-world-avatar`'s
`appearance.rs`) therefore notes a change that arrives mid-handshake, whether a
new `AgentWearables` or a newer copy of the outfit folder. Once the grid answers
the request in flight, it reads the outfit folder version again and requests
one more bake, however many changes were noted.

Other avatars' finished appearance arrives as `Event::AvatarAppearance` (the
baked texture set and visual parameters); the client can also answer
cached-texture queries (`Command::RequestCachedTextures` →
`Event::CachedTextureResponse`) so unchanged bakes are not recomputed.

Whoever composites, a worn layer the wearable names **no texture** for is still
drawn, with the slot's default (`avatar_texture::default_layer_texture`, the
reference's `getDefaultTextureImageID`): plain white (`IMG_WHITE`) for every
clothing and alpha layer, the stock iris and hair grain for the eyes and hair.
So a pair of pants with no texture is plain fabric in its colour, not bare
legs. The skin's body paint and the tattoo layers have no default and are left
off. `sl-bake` draws the white default without fetching it; the viewer's own
bake and the fake grid's central one both go through it.

How each grid answers both roads — the cache, the publish, the COF-version
handshake and the appearance service — is measured in the *Grid behaviour*
part's [appearance chapter](../gridspec/appearance.md#baking).

If the simulator cannot find one of the agent's temporary baked textures, it
pushes `Event::RebakeAvatarTextures { texture_id }` asking the viewer to
regenerate that baked texture and upload it again. A baking client should
re-bake the named texture; a headless bot with no appearance pipeline can
ignore it.

An `AvatarAppearance` with **at most one visual parameter** describes nothing,
and the reference viewer discards it whole, baked textures included — a
viewer that applied it would replace a good appearance with none. Second Life
does send one for the agent's own avatar now and then, which says the grid has
lost that appearance. Firestorm then **refreshes** it
(`LLAppearanceMgr::syncCofVersionAndRefresh`): it bumps the Current Outfit
Folder version over the `IncrementCOFVersion` capability
(`Command::IncrementCofVersion` → `Event::CofVersionIncremented`), retrying a
failure after 1, 3, 7, 15 and 31 seconds, and then requests a server-side bake
at the version the grid answered, even if every increment failed. The viewer
here does the same.

A baked slot the new appearance leaves **undefined** — the null id, the
`IMG_DEFAULT_AVATAR` "not baked yet" placeholder, or the plywood — keeps the
last defined bake for that region, except for the skirt and the universal
(mesh-body) slots (`LLVOAvatar::applyParsedAppearanceMessage`).

## Animations

Animations are assets the avatar plays. The client starts/stops them
(`Command::PlayAnimation` / `StopAnimation`, or `SetAnimations` for a batch),
and sees what others are playing through `Event::AvatarAnimation` (see also the
[avatars](world.md#avatars-in-the-region) section of the world chapter).
What each grid states back, and when, is measured in
[Grid Behaviour: Avatars](../gridspec/avatars.md#animations).

## Gestures

A gesture is an inventory asset that chains animations, sounds, chat and waits,
fired by a trigger word or keybinding. Uploading the gesture asset (over the
inventory/asset path) only stores it; the simulator also needs to know which
gestures are *active* for the session so it can preload them and watch for their
triggers. The client toggles that with `Command::ActivateGestures` (each entry
pairs the gesture's inventory item id with its asset id) and
`Command::DeactivateGestures` (by item id). Both are fire-and-forget — there is
no reply.

The asset itself is text, one value a line, as the reference's
`LLMultiGesture::serialize` writes it: the version (`2`), the key it is bound
to (`255` for none), the modifier mask, the trigger word, the text that
replaces it in chat, the step count, then each step's type and fields
(animation and sound: a name, an asset id and flags, `1` on an animation
meaning stop; chat: the line and flags; wait: seconds with six decimals and
flags saying whether to wait for the time, the animations or the key's
release). The body ends in a NUL. `sl_wire::GestureAsset` reads and writes it;
every Linden library gesture writes back byte for byte. Two quirks of the
reference reader are kept: an animation name loses a trailing carriage return
(Second Life's own default gesture still carries one), and a line longer than
511 bytes cannot be read back, so the writer refuses one.

Neither grid states the active set later in the session; the next login's
`gestures` array is where it comes back (Second Life sends it only when the
login asks for `gestures`, which the client does). The session hands it over
once as `Event::ActiveGestures`
([Grid Behaviour](../gridspec/inventory.md#gestures)).

Playing one is the viewer's business; the grid only sees what its steps send.
The viewer's runtime (`sl-viewer-gestures`, the reference's `LLGestureMgr`)
loads each active gesture's asset (over `ViewerAsset`, or through its item
where a region refuses that), and fires one when a public chat line holds its
trigger: the first word matching a loaded gesture's trigger, ignoring case,
is replaced by the gesture's replacement text (or dropped), and a line left
empty is not said. Inventory's Play activates a gesture and plays it, or
stops it if it is playing. Its steps then run in order: an animation step
starts or stops an animation with `AgentAnimation`, a sound step sends a
`SoundTrigger` at the agent's position with full gain, a chat step says its
line (a leading `/<number>` names the channel), and a wait holds the next
step for its time or until the animations the gesture started have started
and ended (at most a minute). After its last step a gesture counts as playing
until its animations have finished; stopped early, it stops every animation
it started. Viewer setting
`FSGesturesEnabled` switches all of it off.

A gesture bound to a key fires when exactly that key and those modifiers are
pressed. The key is stored as the reference's keyboard layer names it: a
letter as its upper-case character, a digit or punctuation key as its
character, and the function, editing and navigation keys as the `KEY_*` codes
from `0x80` up (`KEY_F1` is `0xA1`); the modifier mask is `1` for Ctrl, `2`
for Alt and `4` for Shift. A key a gesture holds is the gesture's rather than
its usual binding (a gesture on `W` stops `W` walking), but a menu shortcut on
the same chord wins. Fired by its key, a gesture holds at a wait step that
asks for the key's release until the key is let go (at most ten minutes); fired
any other way, that step waits only for its time or animations.

## Agent state and viewport

Beyond appearance, the viewer keeps the simulator informed about the agent's
movement mode and the physical viewport it is rendering into. None of these
have replies:

- **Run vs. walk** — `Command::SetAlwaysRun { mode }` chooses whether ground
  movement runs (`MovementMode::AlwaysRun`) or walks (`MovementMode::Walk`)
  (`SetAlwaysRun`).
- **Pause / resume** — when the viewer stalls (a modal dialog, a long file
  operation) it sends `Command::PauseAgent` so the simulator stops streaming
  updates, then `Command::ResumeAgent` when it is reading the network again.
  Both carry a single monotonic serial number (shared between the two messages);
  the simulator ignores non-increasing values, so the session bumps it on every
  pause *and* resume.
- **Field of view** — `Command::SetAgentFov { vertical_angle }` reports the
  camera's vertical FOV in radians (`AgentFOV`); the simulator uses it for
  interest-list culling.
- **Window size** — `Command::SetAgentSize { height, width }` reports the
  viewport size in pixels (`AgentHeightWidth`), sent when the window is created
  or resized.

The opposite direction carries scripted control of the agent. After the agent
grants a script `PERMISSION_TAKE_CONTROLS` (see
[scripts](world.md) / the permission events), the simulator sends
`ScriptControlChange` — surfaced as `Event::ScriptControlChange` — telling the
client which movement controls the script is taking or releasing and whether
they still drive the avatar. The client can forcibly hand them all back with
`Command::ReleaseScriptControls` (`ForceScriptControlRelease`). Similarly, a
script granted `PERMISSION_CONTROL_CAMERA` drives the follow-camera via
`Event::SetFollowCamProperties` (a list of `llSetCameraParams`
parameter/value pairs) and releases it with `Event::ClearFollowCamProperties`.

---

> **In this codebase**
>
> - Types are in `sl-proto/src/types/appearance.rs`: `WearableType`, `Wearable`,
>   `AvatarAppearance`, `AvatarAttachment`, `PlayingAnimation`. Texture-entry
>   (de)serialization is `decode_texture_entry` / `encode_texture_entry` in
>   `sl-proto/src/appearance.rs`.
> - Caps `CAP_UPDATE_AVATAR_APPEARANCE` (`UpdateAvatarAppearance`),
>   `CAP_INCREMENT_COF_VERSION` (`IncrementCOFVersion`) and
>   `CAP_UPLOAD_BAKED_TEXTURE` (`UploadBakedTexture`); the LLSD request builders
>   are in `sl-wire/src/llsd.rs` (`build_update_avatar_appearance_request`,
>   `build_upload_baked_texture_request`); the driver is
>   `sl-client-tokio/src/appearance.rs`.
> - Commands `SetWearing`, `RequestWearables`, `SetAppearance`,
>   `RequestServerAppearanceUpdate`, `IncrementCofVersion`,
>   `RequestCachedTextures`, `PlayAnimation`, `StopAnimation`, `SetAnimations`;
>   events `AvatarAppearance`, `AgentWearables`, `ServerAppearanceUpdate`,
>   `CofVersionIncremented`, `CachedTextureResponse`,
>   `AvatarAnimation`, `RebakeAvatarTextures` (the missing-bake re-upload
>   request; the sim-side inverse is
>   `SimSession::send_rebake_avatar_textures`).
> - Gestures: `Command::ActivateGestures` (with the `GestureActivation`
>   item-id/asset-id pairs) and `Command::DeactivateGestures`
>   (`Session::activate_gestures` / `deactivate_gestures`). A simulator sees
>   them as `ServerEvent::ActivateGestures` / `DeactivateGestures`.
> - Agent state: commands `SetAlwaysRun`, `PauseAgent`, `ResumeAgent`,
>   `SetAgentFov`, `SetAgentSize` (`Session::set_always_run` / `pause_agent` /
>   `resume_agent` / `set_agent_fov` / `set_agent_size`). The pause/resume
>   serial is the circuit's `pause_serial_num`. A simulator sees these as
>   `ServerEvent::SetAlwaysRun` / `AgentPause` / `AgentResume` / `AgentFov` /
>   `AgentHeightWidth`.
> - Scripted controls and camera: `Command::ReleaseScriptControls`
>   (`ForceScriptControlRelease`); events `Event::ScriptControlChange`
>   (`Vec<ScriptControl>`), `Event::SetFollowCamProperties` /
>   `ClearFollowCamProperties`. Each `ScriptControl` carries a
>   `ScriptControlAction` (`Take` / `Release`) rather than a bare `bool`. The
>   `ScriptControl`, `ScriptControlAction`, `FollowCamProperty` and
>   `FollowCamPropertyValue` types live in `sl-proto/src/types/script.rs`; a
>   simulator emits them with `SimSession::send_script_control_change` /
>   `send_set_follow_cam_properties` / `send_clear_follow_cam_properties` and
>   sees `ServerEvent::ForceScriptControlRelease`.
