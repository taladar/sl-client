# Sound, Music & Media

Audio and media come in several distinct channels, and it helps to keep them
apart: short **sound effects** attached to objects, a parcel's **streaming
music**, **media** surfaces (web/video on a prim or parcel), and real-time
**voice** between avatars. They use different transports and different formats.

## Sound effects

Sound effects are short audio assets triggered in-world — a door clicking, a
gesture, a scripted noise. The region tells the client about them over
[UDP](../comms/lludp-transport.md):

- **Triggered sound** — a one-shot played at a location (`Event::SoundTrigger`).
- **Attached sound** — a sound bound to an object, which can loop and be stopped
  (`Event::AttachedSound`, with `Event::AttachedSoundGainChange` for volume
  changes). A set of **sound flags** controls looping, master/slave
  synchronization, queueing, and stopping.
- **Preload** — a hint to fetch a sound asset before it is needed, so playback
  is not delayed (`Event::PreloadSound`). This is `llPreloadSound` and nothing
  else: no region sends one on arrival for the sounds its content carries.

The sound *asset* itself is fetched like any other asset (by UUID, over the
asset [capabilities](../comms/caps.md)); these messages only say *what* to play,
*where*, and *how loud*.

A **looping** sound does not arrive as a message at all. `llLoopSound` writes
the sound onto the prim — the `sound` / `gain` / `sound_flags` / `sound_radius`
fields of an [object update](world.md#objects) — and the region sends a full
update, precisely so an avatar arriving after the loop started hears it too; an
`AttachedSound` reaches only whoever was already there. Stopping one goes the
same way: a nil `sound` with the `STOP` flag. So a viewer must read those
fields, or it is silent in every region whose sounds started before it logged
in. Both paths mean the same thing and are applied identically — restating the
same looping sound (which a moving prim does on every update) must *not*
restart it.

The client can also **trigger** a one-shot sound itself:
`Command::TriggerSound { sound, gain, region_handle, position }` plays a sound
asset at a region-local position and linear `gain` (`0.0`..=`1.0`) — the
viewer→sim counterpart of the inbound `Event::SoundTrigger`. The
owner/object/parent ids are left for the simulator to fill, and (like the
reference viewer) it is sent unreliably as best-effort.

Who a grid passes such a sound on to, how far, and what each of a script's
sound calls has a viewer sent are measured in
[Grid Behaviour: Avatars](../gridspec/avatars.md#effects-and-sounds).

## Streaming music

Each [parcel](world.md#parcels) can advertise a **streaming audio URL** — an
ordinary internet radio / Shoutcast-style stream. It is delivered as part of the
parcel's properties, and the client simply hands the URL to an external audio
player. The protocol's only role is carrying the URL; it does not proxy the
audio.

## Media (web & video surfaces)

"Media" is richer than music: a web page, video, or image surface shown on a
parcel or on individual faces of an object. This is **media-on-a-prim (MOAP)**,
handled over [CAPS](../comms/caps.md):

- a **media entry** describes a surface's current URL, MIME type, size,
  auto-scale and looping, and per-role interaction permissions,
- the `ObjectMedia` capability gets and sets an object's per-face media
  (`Command::RequestObjectMedia` / `SetObjectMedia`), and the
  `ObjectMediaNavigate` capability points a surface at a new URL
  (`Command::NavigateObjectMedia`); results arrive as `Event::ObjectMedia`.

What each grid keeps of a face's media, how it versions it, whom it lets
change it and whom it tells is measured in
[Grid Behaviour: Media](../gridspec/media.md). An address a grid states that is
no URL — both keep whatever text a navigation hands them — reads as a face with
media and no address, so it costs that face and not the object.

Older **parcel media** (a single video/image for a whole parcel) is separate:
its settings arrive as `Event::ParcelMediaUpdate`, and scripts can drive
playback — play, stop, pause, unload, seek — surfaced as
`Event::ParcelMediaCommand`. A viewer plays it by replacing the parcel's media
texture (`media_id`) wherever a face wears it; the declared MIME type
(`ParcelMediaData::media_type`, the legacy QuickTime type when a grid sends no
media block) chooses the engine, and `none/none` means the media is off. The
bundled viewer's player is `sl_viewer_world_view::parcel_media`.

## Voice

Voice is real-time spatial or group audio. The actual media path is **not** part
of LLUDP — it is handled by a separate voice subsystem, and the protocol's job
is only to *provision* the client into it:

- **Vivox** (the long-standing system) — the client requests an account and a
  parcel's channel credentials, then connects a Vivox/SIP client out-of-band.
- **WebRTC** (the newer Second Life path) — provisioning exchanges a JSEP
  offer for an answer over a capability and trickles the client's ICE
  candidates through another; the server's candidates ride inside the
  answer, so the trickle is one-way (client → server).

The relevant capabilities are `ProvisionVoiceAccountRequest`,
`ParcelVoiceInfoRequest`, and (WebRTC) `VoiceSignalingRequest`. The client
drives them with `Command::RequestVoiceAccount`, `RequestParcelVoiceInfo`, and
`SendVoiceSignaling`, and receives `Event::VoiceAccountProvisioned` and
`Event::ParcelVoiceInfo`. Actually carrying the audio is left to a voice client
the application supplies. A parcel's or session's `channel_uri` is a
`VoiceChannelUri`: a `sip:` URI on Vivox/FreeSWITCH grids, a bare channel
UUID (the region id for the estate-wide channel) on Second Life's WebRTC
backend.

The server side of the same signalling — the three caps served from a
`SimVoice` stub that answers offers, records the trickle, and advertises
its backend (`SimulatorFeatures.VoiceServerType`, `RequiredVoiceVersion`;
not the login `voice-config`, which Second Life does not send) — is described in
[Capabilities → The voice handlers](../comms/caps.md#the-voice-handlers).

---

> **In this codebase**
>
> - Sound types/flags: `SoundFlags`, `SoundPreload` in
>   `sl-proto/src/types/appearance.rs`; events `SoundTrigger`, `AttachedSound`,
>   `AttachedSoundGainChange`, `PreloadSound` in `sl-proto/src/types/event.rs`.
>   The outbound `Command::TriggerSound` (helper `Session::trigger_sound`,
>   reusing typed `AssetKey` / `RegionHandle` / `RegionCoordinates`) decodes on
>   the simulator side as `ServerEvent::TriggerSound`
>   (`sl-proto/src/sim_session.rs`); REPL token `trigger_sound`.
> - The simulator side of the same four: `SimSession::send_sound_trigger`,
>   `send_attached_sound`, `send_attached_sound_gain_change` and
>   `send_preload_sound`; the looping half is the `sound` / `gain` /
>   `sound_flags` / `sound_radius` fields of `Object`, which the fake grid's
>   `PrimFixture::looping_sound` sets and its catalogue's `sound-box` carries.
> - Playback: `sl-viewer-audio/src/world_sounds.rs`, where both the message and
>   the object-update paths funnel into one `apply_attached_sound` (the
>   reference viewer's `LLViewerObject::setAttachedSound`).
> - Media: `ParcelMediaUpdateInfo`, `ParcelMediaCommand` in
>   `sl-proto/src/types/parcel.rs`; `MediaEntry` / `ObjectMediaResponse` (and
>   the navigation white-list check `MediaEntry::check_candidate_url`) in
>   `sl-wire/src/llsd.rs`; CAPS driver `sl-client-tokio/src/media.rs`; example
>   `sl-client-tokio/examples/object_media.rs`. Caps `CAP_OBJECT_MEDIA`,
>   `CAP_OBJECT_MEDIA_NAVIGATE`.
> - Rendering media: the engine-agnostic `MediaBackend` / `MediaSurface`
>   boundary lives in the `sl-media` crate (CPU BGRA frames, portable
>   VK-code + text input, navigation *and* playback status), with **two**
>   engines behind it: `sl-cef` embeds offscreen Chromium for web pages
>   (isolated per-surface request contexts, `sl-cef-helper` subprocess
>   binary) and `sl-gst` plays direct video / audio URLs through GStreamer
>   (`playbin3` + BGRA `appsink`, system decoders only, loud
>   `missing-plugin` errors). `sl_media::classify_url` dispatches a media
>   URL to its engine by scheme / extension (the reference's
>   `mime_types.xml` role). The Bevy viewer drives both in
>   `sl-client-bevy-viewer/src/media_engine.rs` (pump + frame mirror),
>   `browser_widget.rs` / `web_floater.rs` (embedded browser UI),
>   `media_prim.rs` (media-on-a-prim surfaces, focus and input routing) and
>   `media_controls.rs` (the floating per-face controls bar — browser
>   chrome for pages, transport + seek scrubber for video).
> - Website sign-in: on Second Life the login's one-time `openid_token` is
>   POSTed to `openid_url` and the reply's session cookie goes into the shared
>   (trusted-UI) browser context only, so the browser, profile Web tab and
>   Search Web tab open signed in (`sl-viewer-media/src/web_auth.rs`, the
>   reference's `LLViewerMedia::openIDSetup`). Whether it happens is the
>   `WebAutoLoginEnabled` preference (Network & Cache ▸ Web, default on).
>   Turning it off clears the shared cookies at once. The token is then spent,
>   so turning it back on signs in again only at the next login.
> - Parcel streaming audio: `sl_gst::AudioStreamPlayer` (audio-only
>   `playbin3`, ICY "now playing" tags) driven by
>   `sl-client-bevy-viewer/src/parcel_audio.rs` — per-parcel switching off
>   `music_url`, an autoplay policy behind the persisted
>   `MusicStreamEnabled` / `MusicStreamVolume` settings, and the bottom-bar
>   play / mute / volume cluster.
> - Nearby Media window (`sl-viewer-world-view/src/nearby_media.rs`, the
>   reference's `LLPanelNearByMedia`, opened from the bottom-bar cluster's
>   ▲): the parcel stream and every media-on-a-prim face in one list. Each
>   row has a play tick, and the list has a Show filter (in / outside this
>   parcel, on other avatars), Stop All / Start All, and the selected row's
>   transport (stop / play / pause, per-item volume, mute, zoom). The
>   parcel stream is reached through `sl_viewer_media::parcel_stream`. A
>   user stop keeps a face surfaceless until they start it again.
> - Voice: caps `CAP_PROVISION_VOICE_ACCOUNT`, `CAP_PARCEL_VOICE_INFO`,
>   `CAP_VOICE_SIGNALING`; LLSD helpers in `sl-wire/src/voice.rs`; driver
>   `sl-client-tokio/src/voice.rs`; example `sl-client-tokio/examples/voice.rs`.
>   Events `VoiceAccountProvisioned`, `ParcelVoiceInfo`.
