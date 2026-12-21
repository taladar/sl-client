//! **Media-on-a-prim** (`viewer-media-prim-browser`, in-world half): drive
//! offscreen web-media surfaces ([`sl_viewer_media::media_engine`]) onto prim faces
//! whose `TextureEntry` media flag and `ObjectMedia` capability data say they
//! carry media, and route world input (hover, clicks, wheel, keyboard) into
//! the page under the pick — the reference viewer's `LLViewerMedia` /
//! `LLViewerMediaFocus` pair.
//!
//! Life cycle: an object update whose `MediaURL` version string is new
//! triggers a `RequestObjectMedia` fetch; the resulting per-face
//! [`MediaEntry`] set is held in [`MediaData`]. A periodic driver ranks the
//! media faces by camera distance (the focused face always first), keeps at
//! most `MAX_MEDIA_SURFACES` engine surfaces alive for the auto-play (or
//! user-started) entries, tiers their paint rates by rank, and swaps each
//! face's material for an unlit one sampling the surface's image (the
//! original material handle is restored when the surface goes away —
//! deliberately the *handle*, so the PBR / legacy-material / texture-anim
//! pipelines that keep mutating the old material by handle stay coherent).
//!
//! Input follows the reference's focus model: the first click on a media face
//! **focuses** it (interacting immediately only with `first_click_interact`),
//! further clicks interact; keyboard goes to the focused face
//! ([`crate::input_context`]'s `Media` context suppresses world movement);
//! `Escape` releases. Navigation is bounced back when it violates the
//! entry's white-list (`MediaEntry::check_candidate_url`), and interaction is
//! gated on `perms_interact` ([`media_permission_allows`]).

use std::collections::HashMap;

use bevy::input::keyboard::KeyboardInput;
use bevy::picking::hover::HoverMap;
use bevy::prelude::*;
use sl_client_bevy::{
    Command, MEDIA_PERM_ANYONE, MEDIA_PERM_OWNER, MediaEntry, ObjectKey, PrimFaceId, SlCommand,
    SlEvent, SlSessionEvent, texture_face_uv_transform,
};

use crate::gpu_pick::{GpuPickResolved, GpuPicker, PICK_HZ, PickPurpose, PickResolution};
use bevy::window::{CursorIcon, PrimaryWindow, SystemCursorIcon};
use sl_cef::{
    CursorKind, KeyInput, MediaKind, SurfaceConfig, SurfaceTrust, ValidatedMediaUrl, classify_url,
};
use sl_viewer_kit::face_material::{FaceMaterial, SlFaceExt};
use sl_viewer_media::browser_widget::BrowserView;
use sl_viewer_media::media_engine::{
    MediaEngine, MediaEngineKind, MediaEngineSystems, MediaSurfaceId, MediaSurfaces,
};
use sl_viewer_media::media_ime::{MediaIme, MediaImePlugin, MediaImeSystems};
use sl_viewer_media::media_keys::{current_modifiers, is_printable_text, vk_for_key_code};
use sl_viewer_world_api::InputContext;
use sl_viewer_world_api::ObjectState;
use sl_viewer_world_api::pointer_over_blocking_ui;
use sl_viewer_world_api::surface_info_from_hit;
use sl_viewer_world_api::world_scoped::{WorldPurge, WorldScoped, WorldScopedAppExt as _};
use sl_viewer_world_api::{
    FLAGS_OBJECT_YOU_OWNER, MediaFocus, MediaTarget, MediaWorldClick, ViewerCamera,
};
use sl_viewer_world_objects::objects::{
    FaceTextureDebug, ForcedFaceTexture, PrimFaceEntity, SceneObject,
};

/// The hard cap on simultaneously live in-world media surfaces (the
/// reference's `PluginInstancesTotal`).
pub(crate) const MAX_MEDIA_SURFACES: usize = 8;

/// Paint-rate tiers by interest rank (the reference's 100/50/25/1 Hz idea,
/// scaled to CEF's 60 fps ceiling): the focused / nearest surfaces paint
/// fast, far ones idle.
const FPS_TIERS: [u8; 3] = [30, 15, 5];

/// Per-object media data from the `ObjectMedia` capability.
#[derive(Debug, Clone)]
pub(crate) struct ObjectMediaData {
    /// The media version string the data corresponds to.
    pub(crate) version: String,
    /// Per-face media entries (one slot per face; `None` = no media).
    pub(crate) faces: Vec<Option<MediaEntry>>,
}

/// All known per-object media data, plus fetch bookkeeping.
#[derive(Resource, Debug, Default)]
pub struct MediaData {
    /// Media data by object key.
    pub(crate) objects: HashMap<ObjectKey, ObjectMediaData>,
    /// The media version string last *requested* per object, so one version
    /// is fetched once.
    requested: HashMap<ObjectKey, String>,
    /// Which faces of an object carried the media flag in its texture entry
    /// as last streamed, so a face that regains it is noticed (see
    /// [`regained_media_flag`]).
    flagged: HashMap<ObjectKey, Vec<bool>>,
}

impl WorldScoped for MediaData {
    /// Forget every object's media data and the versions asked for.
    ///
    /// Both maps are keyed by objects the departed region streamed and neither
    /// had a removal, so `drive_media_surfaces` re-scanned every media face of
    /// every object seen all session, twice a second, forever. Dropping them
    /// also retires the live surfaces: with no candidates left, the very next
    /// drive finds every entry of [`MediaPrimState`] stale and closes it
    /// (the face entities it was painting are gone with the object purge).
    fn purge_world(&mut self, _purge: WorldPurge, _commands: &mut Commands) {
        self.objects.clear();
        self.requested.clear();
        self.flagged.clear();
    }
}

impl MediaData {
    /// The media entry for `target`, if any.
    #[must_use]
    pub fn entry(&self, target: MediaTarget) -> Option<&MediaEntry> {
        self.objects
            .get(&target.object)?
            .faces
            .get(target.face.as_usize())?
            .as_ref()
    }

    /// Every face's media entry for `object`, one slot per face in order
    /// (`None` = no media), as the `ObjectMedia` capability last reported them —
    /// what an edit of some faces re-sends the rest of the object from, since
    /// the capability's update names every face.
    #[must_use]
    pub fn faces(&self, object: ObjectKey) -> Option<&[Option<MediaEntry>]> {
        self.objects
            .get(&object)
            .map(|media| media.faces.as_slice())
    }
}

/// The runtime state of one face whose surface is live.
#[derive(Debug)]
pub struct ActiveMedia {
    /// Which engine the surface runs on (browser page vs video playback) —
    /// decides the input routing here and the control set the floating bar
    /// shows.
    pub(crate) kind: MediaEngineKind,
    /// The engine surface.
    pub surface: MediaSurfaceId,
    /// The face entity currently wearing the media material.
    pub face_entity: Entity,
    /// The material handle the face wore before (restored on close).
    restore: Handle<FaceMaterial>,
    /// The media material (samples the surface image).
    pub(crate) material: Handle<FaceMaterial>,
    /// The surface image size the media material was last built against. A
    /// size change re-creates the material and re-inserts the component: a
    /// changed `MeshMaterial3d` is the one path guaranteed to rebind the new
    /// GPU texture (touching the material asset alone proved unreliable).
    applied_size: UVec2,
    /// The texture placement (repeats / offset / rotation) the media material
    /// was last built with. A texture-entry edit of the face changes it on the
    /// same face entity, so the material is rebuilt to follow.
    applied_uv: bevy::math::Affine2,
    /// Whether the user interacted (a user-started surface survives the
    /// auto-play gate).
    user_started: bool,
    /// Consecutive white-list bounce-backs (a loop closes the surface).
    bounces: u8,
    /// The last URL a white-list check accepted (bounce-back destination).
    last_good_url: Option<ValidatedMediaUrl>,
}

/// What the user asked of faces' media from outside the face itself: which to
/// start and which to keep stopped.
///
/// **Start** — the build tools' Media Settings OK / Apply (the reference's
/// `navigateHomeSelectedFace`) and the Nearby Media window's play / Start All.
/// The surface driver treats each as started by the user (so the world
/// auto-play switch does not hold it back) once the grid's media for it has
/// arrived, and forgets it when the surface is up. A click on the face could
/// not do this: while the build tools are open a click selects.
///
/// **Stop** — the Nearby Media window's stop / Stop All / unticked row, the
/// reference's `LLViewerMediaImpl::setDisabled(true)`. A stopped face holds no
/// surface whatever auto-play says, until the user starts it again: from the
/// window, or with a click on the face (the reference's click-to-play).
#[derive(Resource, Debug, Default)]
pub struct MediaStartRequests {
    /// The faces waiting to start.
    pending: std::collections::HashSet<MediaTarget>,
    /// The faces the user stopped.
    stopped: std::collections::HashSet<MediaTarget>,
    /// Set by a request, so the driver acts on it this frame rather than at
    /// its next half-second tick — a pressed button that answers half a second
    /// later reads as one that did not work.
    urgent: bool,
}

impl MediaStartRequests {
    /// Ask for `target`'s media to start as soon as it is there, lifting any
    /// earlier stop of it.
    pub fn request(&mut self, target: MediaTarget) {
        self.stopped.remove(&target);
        self.pending.insert(target);
        self.urgent = true;
    }

    /// Stop `target`'s media and keep it stopped until the user starts it
    /// again.
    pub fn stop(&mut self, target: MediaTarget) {
        self.pending.remove(&target);
        self.stopped.insert(target);
        self.urgent = true;
    }

    /// Whether the user stopped `target`'s media.
    #[must_use]
    pub fn is_stopped(&self, target: MediaTarget) -> bool {
        self.stopped.contains(&target)
    }
}

impl WorldScoped for MediaStartRequests {
    /// The faces belonged to the departed region's objects.
    fn purge_world(&mut self, _purge: WorldPurge, _commands: &mut Commands) {
        self.pending.clear();
        self.stopped.clear();
    }
}

/// One media face the surface driver last ranked — what the Nearby Media
/// window lists, in the driver's own order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NearbyMediaFace {
    /// The face.
    pub target: MediaTarget,
    /// The squared distance from the camera (the interest metric), `f32::MAX`
    /// while the object has no transform.
    pub distance_squared: f32,
}

/// All live in-world media surfaces by target.
#[derive(Debug, Resource, Default)]
pub struct MediaPrimState {
    /// The live surfaces.
    pub active: HashMap<MediaTarget, ActiveMedia>,
    /// Every media face the driver last ranked, live or not — focused first,
    /// then nearest first (the reference's priority list). Refreshed with the
    /// surfaces, twice a second or on a request.
    pub nearby: Vec<NearbyMediaFace>,
}

/// System set for the media-on-a-prim frame work, for consumers (the
/// controls bar) to order after.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaPrimSystems {
    /// Ingest, surface driving and input routing.
    Drive,
}

/// The media-on-a-prim plugin.
#[derive(Debug)]
pub struct MediaPrimPlugin;

/// The settings section the media-on-a-prim settings register under.
const MEDIA_SECTION: &[&str] = &["media"];

/// Whether an `auto_play` media face may start unprompted (off by default —
/// world media makes noise; a user click on the face still starts it).
/// Public so the preferences audio tab can bind its streaming row to the
/// same setting.
pub const MEDIA_AUTO_PLAY_SETTING: &str = "MediaAutoPlayEnabled";

/// Startup: declare the persisted media settings.
fn register_media_settings(settings: Option<ResMut<sl_viewer_settings::ViewerSettings>>) {
    let Some(mut settings) = settings else {
        return;
    };
    settings.register_in(
        MEDIA_SECTION,
        MEDIA_AUTO_PLAY_SETTING,
        sl_settings::SettingValue::Bool(false),
        "setting-desc-MediaAutoPlayEnabled",
    );
}

impl Plugin for MediaPrimPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<MediaImePlugin>() {
            app.add_plugins(MediaImePlugin);
        }
        app.add_systems(Startup, register_media_settings)
            .init_world_scoped::<MediaData>()
            .init_world_scoped::<MediaStartRequests>()
            .init_resource::<MediaFocus>()
            .init_resource::<MediaPrimState>()
            .init_resource::<MediaHoverCursor>()
            .add_message::<MediaWorldClick>()
            .add_systems(
                Update,
                (
                    ingest_media_events,
                    drive_media_surfaces,
                    place_media_audio,
                    hover_media_faces,
                    handle_media_clicks,
                    forward_media_release,
                    route_media_ime,
                    route_media_keyboard,
                    release_media_focus_on_escape,
                    enforce_media_whitelists,
                )
                    .chain()
                    .in_set(MediaPrimSystems::Drive)
                    .after(MediaEngineSystems::Pump)
                    .before(MediaImeSystems),
            )
            // The wheel claim must run before the camera consumes the same
            // scroll accumulator for its orbit zoom, and after the hover pass in
            // the set above — it decides whether to claim the wheel from
            // `MediaFocus::hover` / `hover_pixel`, which `hover_media_faces`
            // writes. Without that second edge the two are unordered, so which
            // frame's hovered pixel a scroll lands on is scheduler-order-dependent
            // (and a scroll on the frame the cursor moves onto a media face can go
            // to the camera zoom instead).
            // After the camera's own cursor pass, which writes only on its
            // transitions, so a page's cursor is not overwritten by the arrow
            // the camera last chose.
            .add_systems(
                Update,
                adopt_media_cursor
                    .after(MediaPrimSystems::Drive)
                    .after(crate::camera::update_camera_cursor),
            )
            .add_systems(
                Update,
                claim_media_wheel
                    .after(MediaPrimSystems::Drive)
                    .before(sl_viewer_world_api::WorldPhase::CameraOrbited),
            );
    }
}

/// The window cursor a page's requested cursor maps to.
const fn system_cursor_for(kind: CursorKind) -> SystemCursorIcon {
    match kind {
        CursorKind::Pointer | CursorKind::Other => SystemCursorIcon::Default,
        CursorKind::Hand => SystemCursorIcon::Pointer,
        CursorKind::IBeam => SystemCursorIcon::Text,
    }
}

/// Show the cursor the page under the pointer asks for — a hand over a link,
/// an I-beam over a text field — on a hovered UI browser view that takes the
/// pointer, else on the in-world media face the hover forwards motion to
/// ([`MediaHoverCursor`]); the reference's `LLMediaCtrl::handleHover` and
/// `LLToolPie::handleMediaHover`.
///
/// Writes only on a transition, like the camera's and the Create tool's cursor
/// passes, and hands the cursor back to the arrow when the pointer leaves the
/// media — the camera's pass takes it from there. Holding **Alt** yields to the
/// camera's zoom / orbit cursors, whose gesture then owns the click.
#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system's parameters are its data access"
)]
fn adopt_media_cursor(
    hover: Res<MediaHoverCursor>,
    hover_map: Res<HoverMap>,
    views: Query<(Entity, &BrowserView), Without<bevy::ui::InteractionDisabled>>,
    surfaces: NonSend<MediaSurfaces>,
    keyboard: Res<ButtonInput<KeyCode>>,
    windows: Query<Entity, With<PrimaryWindow>>,
    mut owned: Local<Option<SystemCursorIcon>>,
    mut commands: Commands,
) {
    let alt = keyboard.pressed(KeyCode::AltLeft) || keyboard.pressed(KeyCode::AltRight);
    let ui = hover_map
        .get(&bevy::picking::pointer::PointerId::Mouse)
        .and_then(|hits| {
            views
                .iter()
                .find(|(entity, _view)| hits.contains_key(entity))
        })
        .and_then(|(_entity, view)| view.surface)
        .and_then(|id| surfaces.get(id))
        .map(|slot| slot.status.cursor);
    let desired = if alt {
        None
    } else {
        ui.or(hover.0).map(system_cursor_for)
    };
    if *owned == desired {
        return;
    }
    let released = owned.is_some() && desired.is_none();
    *owned = desired;
    let Ok(window) = windows.single() else {
        return;
    };
    if let Some(icon) = desired {
        commands.entity(window).insert(CursorIcon::System(icon));
    } else if released {
        commands
            .entity(window)
            .insert(CursorIcon::System(SystemCursorIcon::Default));
    }
}

/// Forward the scroll wheel to the **focused** media face while the cursor
/// hovers it, claiming the accumulated scroll so the camera's orbit zoom does
/// not also fire — the reference forwards wheel events only to the focused
/// media (`LLViewerMediaFocus::handleScrollWheel`).
fn claim_media_wheel(
    mut wheel: ResMut<bevy::input::mouse::AccumulatedMouseScroll>,
    focus: Res<MediaFocus>,
    state: Res<MediaPrimState>,
    surfaces: NonSend<MediaSurfaces>,
) {
    if wheel.delta == Vec2::ZERO {
        return;
    }
    let Some(target) = focus.focused else {
        return;
    };
    if focus.hover != Some(target) {
        return;
    }
    let Some(active) = state.active.get(&target) else {
        return;
    };
    if active.kind != MediaEngineKind::Web {
        // A video surface has nothing to scroll; leave the wheel to the
        // camera zoom.
        return;
    }
    let Some(slot) = surfaces.get(active.surface) else {
        return;
    };
    let (x, y) = focus.hover_pixel.unwrap_or((0, 0));
    let scale = match wheel.unit {
        bevy::input::mouse::MouseScrollUnit::Line => 40.0,
        bevy::input::mouse::MouseScrollUnit::Pixel => 1.0,
    };
    slot.surface.mouse_wheel(
        x,
        y,
        sl_viewer_media::browser_widget::float_to_pixel(wheel.delta.x * scale),
        sl_viewer_media::browser_widget::float_to_pixel(wheel.delta.y * scale),
    );
    wheel.delta = Vec2::ZERO;
}

/// Whether the agent may act on a media-permission bitfield: the *anyone*
/// bit, or the *owner* bit when the agent owns the object. The *group* bit is
/// not resolvable client-side yet (the viewer does not track the agent's
/// membership of the object's group here) and counts as denied — the
/// conservative reading.
#[must_use]
pub const fn media_permission_allows(perms: u8, is_owner: bool) -> bool {
    if perms & MEDIA_PERM_ANYONE != 0 {
        return true;
    }
    (perms & MEDIA_PERM_OWNER != 0) && is_owner
}

/// The surface pixel for a sampled texture coordinate `uv` (placement
/// applied, Second Life bottom-up `v`), wrapping repeats — the reference's
/// `scaleTextureCoords`, without its power-of-two padding correction (our
/// surface image is exactly the media size).
pub(crate) fn media_pixel_from_uv(uv: Vec2, size: UVec2) -> (i32, i32) {
    let wrap = |value: f32| {
        let fractional = value.fract();
        if fractional < 0.0 {
            fractional + 1.0
        } else {
            fractional
        }
    };
    let width = u16::try_from(size.x.clamp(1, 8192)).unwrap_or(u16::MAX);
    let height = u16::try_from(size.y.clamp(1, 8192)).unwrap_or(u16::MAX);
    let x = (wrap(uv.x) * f32::from(width)).round();
    // Second Life's `v` runs bottom-up, a page's `y` top-down.
    let y = ((1.0 - wrap(uv.y)) * f32::from(height)).round();
    (
        sl_viewer_media::browser_widget::float_to_pixel(x),
        sl_viewer_media::browser_widget::float_to_pixel(y),
    )
}

/// Ingest protocol events: `ObjectMedia` capability data into [`MediaData`],
/// and object adds / updates whose `MediaURL` version is new into a
/// `RequestObjectMedia` fetch (a login sees every scene object as an add).
fn ingest_media_events(
    mut events: MessageReader<SlEvent>,
    mut data: ResMut<MediaData>,
    mut state: ResMut<MediaPrimState>,
    mut surfaces: NonSendMut<MediaSurfaces>,
    mut commands: MessageWriter<SlCommand>,
    mut entity_commands: Commands,
) {
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::ObjectAdded(object) | SlSessionEvent::ObjectUpdated(object) => {
                let Some(version) = object.media_url.as_ref().map(url::Url::as_str) else {
                    continue;
                };
                if version.is_empty() {
                    continue;
                }
                let key = object.full_id;
                let regained = regained_media_flag(&mut data, object);
                let known = data.objects.get(&key).map(|media| media.version.as_str());
                let requested = data.requested.get(&key).map(String::as_str);
                if !regained && (known == Some(version) || requested == Some(version)) {
                    continue;
                }
                debug!(
                    "media version {version} on object {key:?} (media flag regained: {regained}): \
                     fetching ObjectMedia"
                );
                data.requested.insert(key, version.to_owned());
                commands.write(SlCommand(Command::RequestObjectMedia { object_id: key }));
            }
            SlSessionEvent::ObjectMedia {
                object_id,
                version,
                faces,
            } => {
                // A server-side navigation shows up as a changed current_url:
                // follow it on the live surface — unless the new URL belongs
                // to the *other* engine (a page navigated to a direct video
                // URL, or back), in which case the surface is closed and the
                // driver restarts it on the right engine.
                for (index, entry) in faces.iter().enumerate() {
                    let Some(entry) = entry else { continue };
                    let Ok(face) = u16::try_from(index) else {
                        continue;
                    };
                    let target = MediaTarget {
                        object: *object_id,
                        face: PrimFaceId::new(face),
                    };
                    let old = data.entry(target);
                    let previous = old.and_then(|old| old.current_url.clone());
                    // With no current page the face shows its home page, so a
                    // new home page is a navigation too (the reference's
                    // post-Apply `navigateHomeSelectedFace`).
                    let shown = entry.current_url.as_ref().or(entry.home_url.as_ref());
                    let previously_shown = previous
                        .as_ref()
                        .or_else(|| old.and_then(|old| old.home_url.as_ref()));
                    if shown != previously_shown
                        && let Some(active) = state.active.get(&target)
                        && let Some(url) = shown
                        && let Some(url) = validated_media_url(url)
                    {
                        let wanted = match classify_url(&url) {
                            MediaKind::Web => MediaEngineKind::Web,
                            MediaKind::Video | MediaKind::Audio => MediaEngineKind::Video,
                        };
                        if wanted == active.kind {
                            if let Some(slot) = surfaces.get(active.surface) {
                                slot.surface.navigate(&url);
                            }
                        } else {
                            close_media_surface(
                                target,
                                &mut state,
                                &mut surfaces,
                                &mut entity_commands,
                            );
                        }
                    }
                }
                debug!(
                    "ObjectMedia for {object_id:?}: version {version}, {} media face(s)",
                    faces.iter().filter(|face| face.is_some()).count()
                );
                data.objects.insert(
                    *object_id,
                    ObjectMediaData {
                        version: version.clone(),
                        faces: faces.clone(),
                    },
                );
            }
            _ => {}
        }
    }
}

/// Notes which faces of `object` carry the media flag, and says whether one
/// that had lost it has it again.
///
/// A grid versions what the `ObjectMedia` capability is told and nothing
/// else: an `ObjectImage` that clears a face's media flag takes the face's
/// media away, and one that sets it again brings back an empty record on
/// Second Life and the old one or none on OpenSim — all at the version the
/// object already stated (`book/src/gridspec/media.md`). So the version alone
/// would leave the record held from before the flag went showing on the face;
/// the reference asks again whenever a face has the flag and no media of its
/// own, on any change of a media flag (`MEDIA_FLAGS_CHANGED` in
/// `LLVOVolume::processUpdateMessage`).
///
/// Only an object whose media is held is tracked: the count of faces the
/// texture entry is unpacked to is the capability's.
fn regained_media_flag(data: &mut MediaData, object: &sl_client_bevy::Object) -> bool {
    let Some(face_count) = data
        .objects
        .get(&object.full_id)
        .map(|media| media.faces.len())
    else {
        return false;
    };
    let flagged: Vec<bool> =
        sl_client_bevy::decode_texture_entry(&object.texture_entry, face_count)
            .faces
            .iter()
            .map(|face| face.media_enabled())
            .collect();
    let regained = data.flagged.get(&object.full_id).is_some_and(|before| {
        flagged
            .iter()
            .zip(before)
            .any(|(now, before)| *now && !*before)
    });
    data.flagged.insert(object.full_id, flagged);
    regained
}

/// Keep each live prim surface's mixer input on its prim face, so its audio is
/// spatialised at the right world position (the mixer recomputes the
/// listener-relative offset each frame; this feeds it the source position). Runs
/// every frame — the surface driver's coarse half-second cadence would lag a
/// moving prim's audio.
fn place_media_audio(
    state: Res<MediaPrimState>,
    mut surfaces: NonSendMut<MediaSurfaces>,
    transforms: Query<&GlobalTransform>,
) {
    for active in state.active.values() {
        let Ok(transform) = transforms.get(active.face_entity) else {
            continue;
        };
        let position = transform.translation();
        if let Some(slot) = surfaces.get_mut(active.surface)
            && let Some(audio) = slot.audio.as_mut()
        {
            audio.set_position(position);
        }
    }
}

/// The face entity of `target`, resolved through [`ObjectState`].
pub(crate) fn resolve_face_entity(
    objects: &ObjectState,
    target: MediaTarget,
    faces: &Query<(&PrimFaceEntity, &FaceTextureDebug)>,
) -> Option<Entity> {
    objects
        .face_entities_by_key(target.object)?
        .iter()
        .copied()
        .find(|&entity| {
            faces
                .get(entity)
                .is_ok_and(|(face, _tf)| face.face_id == target.face)
        })
}

/// One ranked media face the surface driver considers.
struct Candidate {
    /// The face.
    target: MediaTarget,
    /// Squared camera distance (the interest metric).
    distance: f32,
    /// Whether a surface may exist for it (auto-play, or user-started).
    startable: bool,
}

/// Everything a media surface is started, painted and closed through, bundled as
/// one [`SystemParam`](bevy::ecs::system::SystemParam): the per-face runtime
/// state, the engine and its surface table, the image and material stores a face
/// material is composed from, the face lookups it is keyed by, and the commands
/// that swap it onto the entity.
#[derive(bevy::ecs::system::SystemParam)]
struct MediaStores<'w, 's> {
    /// The per-face runtime state (which faces hold a surface).
    state: ResMut<'w, MediaPrimState>,
    /// The media engine the surfaces are created on.
    engine: NonSendMut<'w, MediaEngine>,
    /// The live surfaces and their images.
    surfaces: NonSendMut<'w, MediaSurfaces>,
    /// The image store a surface's texture is allocated in.
    images: ResMut<'w, Assets<Image>>,
    /// The material store the media material is added to.
    materials: ResMut<'w, Assets<FaceMaterial>>,
    /// The prim faces, for the face index and its texture placement.
    faces: Query<'w, 's, (&'static PrimFaceEntity, &'static FaceTextureDebug)>,
    /// The face's current material, recorded as the restore point.
    mesh_materials: Query<'w, 's, &'static MeshMaterial3d<FaceMaterial>>,
    /// The faces `@setcam_textures` draws with its texture, which keep it
    /// over their media.
    forced: Query<'w, 's, (), With<ForcedFaceTexture>>,
    /// What swaps the material onto the face entity.
    commands: Commands<'w, 's>,
}

/// The pieces that paint one media surface onto a face, borrowed **disjointly**
/// from the per-face state so a caller can hold that face's [`ActiveMedia`]
/// while it paints — see [`MediaStores::split`].
struct MediaPaint<'a, 'w, 's> {
    /// The live surfaces and their images.
    surfaces: &'a mut MediaSurfaces,
    /// The material store the media material is added to.
    materials: &'a mut Assets<FaceMaterial>,
    /// The prim faces, for the face's texture placement.
    faces: &'a Query<'w, 's, (&'static PrimFaceEntity, &'static FaceTextureDebug)>,
    /// The face's current material, recorded as the restore point.
    mesh_materials: &'a Query<'w, 's, &'static MeshMaterial3d<FaceMaterial>>,
    /// The faces `@setcam_textures` draws with its texture.
    forced: &'a Query<'w, 's, (), With<ForcedFaceTexture>>,
    /// What swaps the material onto the face entity.
    commands: &'a mut Commands<'w, 's>,
}

impl<'w, 's> MediaStores<'w, 's> {
    /// The per-face state and the paint pieces as **disjoint** borrows, so one
    /// face's [`ActiveMedia`] can be held while that face is repainted.
    fn split(&mut self) -> (&mut MediaPrimState, MediaPaint<'_, 'w, 's>) {
        (
            &mut self.state,
            MediaPaint {
                surfaces: &mut self.surfaces,
                materials: &mut self.materials,
                faces: &self.faces,
                mesh_materials: &self.mesh_materials,
                forced: &self.forced,
                commands: &mut self.commands,
            },
        )
    }
}

/// The world lookups the surface driver ranks media faces by, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the object model, the world
/// transforms the distance is measured between, and the viewer camera it is
/// measured from.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct MediaWorld<'w, 's> {
    /// The object model, for a media object's entity.
    objects: Res<'w, ObjectState>,
    /// World transforms, for the interest distance.
    transforms: Query<'w, 's, &'static GlobalTransform>,
    /// The viewer camera the distance is measured from.
    cameras: Query<'w, 's, &'static GlobalTransform, With<ViewerCamera>>,
}

/// The pointer state a media surface is fed, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam) — the modifier keys and
/// buttons a forwarded move / click carries.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct MediaInput<'w> {
    /// The modifier keys.
    keyboard: Res<'w, ButtonInput<KeyCode>>,
    /// The mouse buttons.
    mouse: Res<'w, ButtonInput<MouseButton>>,
}

impl MediaInput<'_> {
    /// The modifier mask a forwarded pointer event carries.
    fn modifiers(&self) -> sl_cef::Modifiers {
        current_modifiers(&self.keyboard, &self.mouse)
    }
}

/// The periodic surface driver: rank media faces by interest, keep surfaces
/// for the top auto-play / user-started entries within the cap, tier their
/// paint rates, apply / restore face materials, and reap dead faces.
fn drive_media_surfaces(
    (time, mut timer): (Res<Time>, Local<f32>),
    data: Res<MediaData>,
    mut focus: ResMut<MediaFocus>,
    mut stores: MediaStores,
    world: MediaWorld,
    settings: Option<Res<sl_viewer_settings::ViewerSettings>>,
    mut requests: ResMut<MediaStartRequests>,
) {
    *timer += time.delta_secs();
    if *timer < 0.5 && !requests.urgent {
        return;
    }
    *timer = 0.0;
    requests.urgent = false;

    // The auto-play master switch: with it off (the default) only faces the
    // user explicitly started may hold a surface.
    let auto_play_enabled = settings
        .as_ref()
        .and_then(|settings| settings.store().get_bool(MEDIA_AUTO_PLAY_SETTING).ok())
        .unwrap_or(false);

    let camera_position = world
        .cameras
        .single()
        .map(|transform| transform.translation())
        .unwrap_or_default();

    let mut candidates: Vec<Candidate> = Vec::new();
    for (key, media) in &data.objects {
        for (index, entry) in media.faces.iter().enumerate() {
            let Some(entry) = entry else { continue };
            if entry.current_url.is_none() && entry.home_url.is_none() {
                continue;
            }
            let Ok(face) = u16::try_from(index) else {
                continue;
            };
            let target = MediaTarget {
                object: *key,
                face: PrimFaceId::new(face),
            };
            // The face's texture entry is what says it carries media (the
            // reference's `hasMedia()`); the capability's entry outlives a
            // removal, which clears only that flag. Without this check a face
            // whose media was just removed kept its surface — and its bar.
            let unflagged = resolve_face_entity(&world.objects, target, &stores.faces)
                .and_then(|entity| stores.faces.get(entity).ok())
                .is_some_and(|(_face, FaceTextureDebug(tf))| !tf.media_enabled());
            if unflagged {
                continue;
            }
            let user_started = stores
                .state
                .active
                .get(&target)
                .is_some_and(|active| active.user_started)
                || requests.pending.contains(&target);
            let startable = !requests.stopped.contains(&target)
                && ((entry.auto_play && auto_play_enabled) || user_started);
            let distance = world
                .objects
                .entity_of(*key)
                .and_then(|entity| world.transforms.get(entity).ok())
                .map_or(f32::MAX, |transform| {
                    let d = transform.translation();
                    let dx = d.x - camera_position.x;
                    let dy = d.y - camera_position.y;
                    let dz = d.z - camera_position.z;
                    dx.mul_add(dx, dy.mul_add(dy, dz * dz))
                });
            candidates.push(Candidate {
                target,
                distance,
                startable,
            });
        }
    }
    candidates.sort_by(|a, b| {
        let a_focused = focus.focused == Some(a.target);
        let b_focused = focus.focused == Some(b.target);
        b_focused
            .cmp(&a_focused)
            .then(a.distance.total_cmp(&b.distance))
    });

    stores.state.nearby = candidates
        .iter()
        .map(|candidate| NearbyMediaFace {
            target: candidate.target,
            distance_squared: candidate.distance,
        })
        .collect();

    // The wanted set: startable candidates within the cap.
    let wanted: Vec<MediaTarget> = candidates
        .iter()
        .filter(|candidate| candidate.startable)
        .take(MAX_MEDIA_SURFACES)
        .map(|candidate| candidate.target)
        .collect();

    // Close surfaces that fell out of the wanted set or whose data vanished.
    let stale: Vec<MediaTarget> = stores
        .state
        .active
        .keys()
        .copied()
        .filter(|target| !wanted.contains(target))
        .collect();
    for target in stale {
        let (state, paint) = stores.split();
        close_media_surface(target, state, paint.surfaces, paint.commands);
        if focus.focused == Some(target) {
            focus.focused = None;
            focus.focused_takes_keyboard = false;
        }
    }

    // Create / repair surfaces for the wanted set and tier their rates.
    for (rank, target) in wanted.iter().enumerate() {
        let Some(entry) = data.entry(*target).cloned() else {
            continue;
        };
        let face_entity = resolve_face_entity(&world.objects, *target, &stores.faces);
        {
            let (state, mut paint) = stores.split();
            if let Some(active) = state.active.get_mut(target) {
                if requests.pending.remove(target) {
                    active.user_started = true;
                }
                let fps = if focus.focused == Some(*target) {
                    FPS_TIERS[0]
                } else {
                    *FPS_TIERS.get(rank / 2).unwrap_or(&1)
                };
                let mut surface_size = active.applied_size;
                if let Some(slot) = paint.surfaces.get(active.surface) {
                    slot.surface.set_max_fps(fps);
                    surface_size = slot.size;
                }
                // Re-apply the media material when the face entity was rebuilt (a
                // shape change), the surface image was re-allocated at a new
                // size (its first real paint, or a resize): a fresh material on a
                // changed component is what rebinds the new GPU texture. Also
                // when a texture-entry edit reached the *same* entity: the
                // texture pipeline then puts the face's own (re-built) material
                // back on it, and the edited repeats / offset / rotation are a
                // placement the media material has to follow. Without this a
                // face whose texture was edited while it played lost its media
                // for good — the surface stayed "live", so nothing restarted it.
                // A face `@setcam_textures` draws with its texture wears no
                // media material; it is settled once that was let go.
                let wearing_media = match face_entity {
                    Some(entity) if paint.forced.contains(entity) => {
                        active.material == Handle::default()
                    }
                    Some(entity) => paint
                        .mesh_materials
                        .get(entity)
                        .is_ok_and(|worn| worn.0 == active.material),
                    None => false,
                };
                let placement_unchanged = face_entity
                    .and_then(|entity| paint.faces.get(entity).ok())
                    .is_none_or(|(_face, FaceTextureDebug(tf))| {
                        texture_face_uv_transform(tf) == active.applied_uv
                    });
                let unchanged = face_entity == Some(active.face_entity)
                    && surface_size == active.applied_size
                    && wearing_media
                    && placement_unchanged;
                match face_entity {
                    Some(_entity) if unchanged => {}
                    Some(entity) => apply_media_material(entity, target, active, &mut paint),
                    None => {
                        close_media_surface(*target, state, paint.surfaces, paint.commands);
                    }
                }
                continue;
            }
        }
        let Some(entity) = face_entity else { continue };
        let requested = requests.pending.remove(target);
        start_media_surface(*target, &entry, entity, requested, &mut stores);
    }
}

/// Create the engine surface for `target` and put its image on the face.
fn start_media_surface(
    target: MediaTarget,
    entry: &MediaEntry,
    face_entity: Entity,
    user_started: bool,
    stores: &mut MediaStores,
) -> bool {
    let url = entry.current_url.as_ref().or(entry.home_url.as_ref());
    let Some(url) = url else {
        return false;
    };
    // Whoever owns the object wrote this URL. Anything the scheme allowlist
    // refuses never reaches an engine, so no surface starts for it.
    let Some(url) = validated_media_url(url) else {
        return false;
    };
    // The mime_types.xml dispatch: direct video / audio URLs go to the
    // GStreamer engine, everything else to the browser.
    let kind = match classify_url(&url) {
        MediaKind::Web => MediaEngineKind::Web,
        MediaKind::Video | MediaKind::Audio => MediaEngineKind::Video,
    };
    let width = u32::try_from(entry.width_pixels.clamp(0, 4096)).unwrap_or(0);
    let height = u32::try_from(entry.height_pixels.clamp(0, 4096)).unwrap_or(0);
    let config = SurfaceConfig {
        width: if width == 0 { 1024 } else { width },
        height: if height == 0 { 768 } else { height },
        initial_url: url.clone(),
        trust: SurfaceTrust::InWorld,
        max_fps: 15,
        muted: false,
        loop_media: entry.auto_loop,
    };
    // Prim media is spatialised at the prim — the positional media-on-a-prim
    // audio no reference viewer manages.
    let Some(id) =
        stores
            .surfaces
            .create_kind(&mut stores.engine, &mut stores.images, &config, kind, true)
    else {
        return false;
    };
    debug!("media surface started for {target:?} at {url} ({kind:?})");
    let mut active = ActiveMedia {
        kind,
        surface: id,
        face_entity,
        restore: Handle::default(),
        material: Handle::default(),
        applied_size: UVec2::ONE,
        applied_uv: bevy::math::Affine2::IDENTITY,
        user_started,
        bounces: 0,
        last_good_url: Some(url),
    };
    apply_media_material(face_entity, &target, &mut active, &mut stores.split().1);
    stores.state.active.insert(target, active);
    true
}

/// Swap `entity`'s material for the media material sampling the surface's
/// image (recording the original for restore). Also used to re-apply after a
/// face rebuild.
///
/// A face `@setcam_textures` draws with its texture keeps it: the reference
/// swaps the media texture out with every other diffuse
/// (`LLFace::setDefaultTexture`). The media goes on playing and the face stays
/// a media face for the pointer, and the material it would show is let go,
/// along with any restore point, so closing it leaves the forced texture where
/// it is; the face's rebuild when the restriction lifts puts the media back.
fn apply_media_material(
    entity: Entity,
    target: &MediaTarget,
    active: &mut ActiveMedia,
    paint: &mut MediaPaint<'_, '_, '_>,
) {
    let Some(slot) = paint.surfaces.get_mut(active.surface) else {
        return;
    };
    active.applied_size = slot.size;
    let uv_transform = paint
        .faces
        .get(entity)
        .map(|(_face, FaceTextureDebug(tf))| texture_face_uv_transform(tf))
        .unwrap_or_default();
    active.applied_uv = uv_transform;
    if paint.forced.contains(entity) {
        if let Ok(mut entity_commands) = paint.commands.get_entity(entity) {
            entity_commands.insert(MediaFace { target: *target });
        }
        active.face_entity = entity;
        active.restore = Handle::default();
        active.material = Handle::default();
        return;
    }
    let material = media_material(paint.materials, slot, uv_transform);
    let Ok(mut entity_commands) = paint.commands.get_entity(entity) else {
        return;
    };
    entity_commands.insert(MediaFace { target: *target });
    // Record the face's current (non-media) material as the restore point: on
    // first application that is the object's own material, and on a re-apply
    // after a face rebuild the rebuilt entity carries a fresh original too.
    if let Ok(current) = paint.mesh_materials.get(entity)
        && current.0 != active.material
    {
        active.restore = current.0.clone();
    }
    active.face_entity = entity;
    active.material = material.clone();
    entity_commands.insert(MeshMaterial3d(material));
}

/// The unlit material that shows `slot`'s image on a face placed by
/// `uv_transform`, registered with the slot so each new frame touches it — the
/// one way a media surface is put on a face, for prim media and parcel media
/// alike.
pub(crate) fn media_material(
    materials: &mut Assets<FaceMaterial>,
    slot: &mut sl_viewer_media::media_engine::MediaSlot,
    uv_transform: bevy::math::Affine2,
) -> Handle<FaceMaterial> {
    let material = materials.add(FaceMaterial {
        base: StandardMaterial {
            base_color: Color::WHITE,
            base_color_texture: Some(slot.image.clone()),
            // Media renders fullbright in the reference viewer.
            unlit: true,
            uv_transform,
            ..default()
        },
        // The surface's image is an sRGB-format one (the UI's browser view shows the
        // same image), so its sampler decodes it and the face shader must not.
        extension: SlFaceExt::sampler_decoded_base(),
    });
    // Drop the ids of materials no face wears any more (the engine's own prune
    // only runs on a surface resize, which need never happen), then record the
    // new one. `get`, not `get_mut`: a prune must not mark a live material
    // changed and re-prepare it for nothing.
    slot.touch_materials
        .retain(|worn| materials.get(*worn).is_some());
    slot.touch_materials.push(material.id());
    material
}

/// Marks a face entity currently showing a live media surface, carrying its
/// target for the pick paths.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct MediaFace {
    /// The media face this entity renders.
    pub(crate) target: MediaTarget,
}

/// Close `target`'s surface and restore the face's original material.
fn close_media_surface(
    target: MediaTarget,
    state: &mut MediaPrimState,
    surfaces: &mut MediaSurfaces,
    commands: &mut Commands,
) {
    let Some(active) = state.active.remove(&target) else {
        return;
    };
    surfaces.close(active.surface);
    if let Ok(mut entity_commands) = commands.get_entity(active.face_entity) {
        entity_commands.remove::<MediaFace>();
        if active.restore != Handle::default() {
            entity_commands.insert(MeshMaterial3d(active.restore.clone()));
        }
    }
}

/// The pick inputs of the hover ray, bundled to stay within Bevy's
/// system-parameter arity.
#[derive(bevy::ecs::system::SystemParam)]
struct HoverPick<'w, 's> {
    /// The primary window (for the cursor position).
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    /// The world camera the ray is cast from.
    cameras: Query<'w, 's, (&'static Camera, &'static GlobalTransform), With<ViewerCamera>>,
    /// The UI hover map (occlusion).
    hover_map: Res<'w, HoverMap>,
    /// UI pickables (occlusion).
    pickables: Query<'w, 's, &'static Pickable>,
    /// UI node sizes (occlusion).
    node_sizes: Query<'w, 's, &'static ComputedNode>,
    /// World transforms, for the object-local surface info.
    globals: Query<'w, 's, &'static GlobalTransform>,
    /// The parent chain up to the object root.
    parents: Query<'w, 's, &'static ChildOf>,
    /// The object roots.
    scene: Query<'w, 's, &'static SceneObject>,
}

/// The GPU-pick plumbing of the hover, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the picker a Media pick is
/// requested on, this frame's resolved picks, the clock the ~[`PICK_HZ`] throttle
/// counts on, and the two `Local`s that carry the throttle and the media face the
/// last pick landed on between frames.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct MediaPickIo<'w, 's> {
    /// The picker the Media pick is requested on.
    picker: ResMut<'w, GpuPicker>,
    /// This frame's resolved picks.
    picks: MessageReader<'w, 's, GpuPickResolved>,
    /// The clock the throttle counts on.
    time: Res<'w, Time>,
    /// The media face the last Media pick landed on (occlusion-correct), held
    /// between picks; the per-frame ray refines the surface UV against just this.
    hovered: Local<'s, Option<Entity>>,
    /// Seconds since the last Media pick request, for the ~[`PICK_HZ`] throttle.
    since_pick: Local<'s, f32>,
    /// The page cursor of the face motion is forwarded to, for
    /// [`adopt_media_cursor`].
    cursor: ResMut<'w, MediaHoverCursor>,
}

/// The cursor the page under the pointer asks for, while the hover forwards it
/// motion — the reference's `handleMediaHover`, which shows the page's cursor
/// (`getLastSetCursor`) on the focused or first-click-interact face and the
/// plain arrow on any other media face. `None` while no motion is forwarded.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MediaHoverCursor(pub Option<CursorKind>);

/// The media state the hover reads, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): which faces are live, their
/// surfaces, the per-object media data the interact permission comes from, the
/// object model that owner checks go through, and the two face lookups.
#[derive(bevy::ecs::system::SystemParam)]
struct MediaHoverState<'w, 's> {
    /// The per-face runtime state.
    state: Res<'w, MediaPrimState>,
    /// The live surfaces, for the hovered face's pixel size.
    surfaces: NonSend<'w, MediaSurfaces>,
    /// The per-object media data (permissions, first-click-interact).
    data: Res<'w, MediaData>,
    /// The object model, for the owner check.
    objects: Res<'w, ObjectState>,
    /// The faces currently showing a live surface.
    media_faces: Query<'w, 's, &'static MediaFace>,
    /// The prim faces, for the struck face's texture placement.
    faces: Query<'w, 's, (&'static PrimFaceEntity, &'static FaceTextureDebug)>,
}

/// Hover: find the media face under the cursor via the GPU pick (occlusion-
/// correct, so an avatar / wall in front of a media screen suppresses it),
/// refine the surface UV with a single-mesh ray against just that face, update
/// [`MediaFocus`]'s hover state, and forward pointer motion to its page when
/// interaction is allowed.
fn hover_media_faces(
    pick: HoverPick,
    mut ray_cast: MeshRayCast,
    mut focus: ResMut<MediaFocus>,
    input: MediaInput,
    mut pick_io: MediaPickIo,
    media: MediaHoverState,
) {
    // Occlusion + selection come from the Phase 3 GPU pick: it renders the real
    // scene under the cursor, so an avatar / wall in front of a media face
    // correctly suppresses it (posed avatars included) — no whole-scene
    // MeshRayCast (which at crowd scale cost ~54 ms/frame,
    // [[viewer-perf-media-hover-gpu-pick]]). Consume this frame's Media picks and
    // remember the media face the pick landed on, or clear it (a miss, or the
    // nearest hit is not a media face — occluded / non-media).
    for resolved in pick_io.picks.read() {
        if resolved.purpose != PickPurpose::Media {
            continue;
        }
        *pick_io.hovered = resolved.hit.as_ref().and_then(|hit| match &hit.resolution {
            PickResolution::ObjectFace { entity, .. } if media.media_faces.contains(*entity) => {
                Some(*entity)
            }
            _ => None,
        });
    }

    let cursor = pick.windows.single().ok().and_then(Window::cursor_position);
    let over_ui = pointer_over_blocking_ui(&pick.hover_map, &pick.pickables, &pick.node_sizes);

    // Keep a ~PICK_HZ Media pick refreshed while the cursor is over world content
    // (the 1–2 frame readback latency is invisible for hover).
    *pick_io.since_pick += pick_io.time.delta_secs();
    if let Some(cursor) = cursor
        && !over_ui
        && *pick_io.since_pick >= 1.0 / PICK_HZ
    {
        pick_io.picker.request(cursor, PickPurpose::Media);
        *pick_io.since_pick = 0.0;
    }

    let previous = focus.hover;
    focus.hover = None;
    focus.hover_pixel = None;
    let mut forwarded_cursor = None;
    // hover_normal is deliberately kept: the controls bar's zoom wants the
    // last face normal even while the cursor is over the bar itself.

    'pick: {
        // The GPU pick already chose the occlusion-correct media face; the
        // per-frame ray only refines the current surface UV against that one
        // entity (the pick's `ObjectFace` "surface-refinement ray test"), so it
        // is a single-mesh cast, not a whole-scene one.
        let Some(hovered_entity) = *pick_io.hovered else {
            break 'pick;
        };
        if over_ui {
            break 'pick;
        }
        let Some(cursor) = cursor else {
            break 'pick;
        };
        let Ok((camera, camera_transform)) = pick.cameras.single() else {
            break 'pick;
        };
        let Ok(ray) = camera.viewport_to_world(camera_transform, cursor) else {
            break 'pick;
        };
        let filter = |entity: Entity| entity == hovered_entity;
        let settings = MeshRayCastSettings::default().with_filter(&filter);
        let Some((entity, hit)) = ray_cast.cast_ray(ray, &settings).first().cloned() else {
            break 'pick;
        };
        let Ok(media_face) = media.media_faces.get(entity) else {
            break 'pick;
        };
        let target = media_face.target;
        // Object-local surface info for the sampled UV (wraps the repeats).
        let mut object_entity = entity;
        while pick.scene.get(object_entity).is_err() {
            let Ok(child_of) = pick.parents.get(object_entity) else {
                break;
            };
            object_entity = child_of.parent();
        }
        let Ok(object_global) = pick.globals.get(object_entity) else {
            break 'pick;
        };
        let face = media.faces.get(entity).ok();
        let info = surface_info_from_hit(
            &hit,
            face.map(|(marker, _tf)| marker.face_id),
            face.map(|(_marker, FaceTextureDebug(tf))| tf),
            sl_viewer_world_api::SurfaceFrame::Object(object_global),
        );
        focus.hover = Some(target);
        focus.hover_normal = Some(hit.normal);
        let Some(active) = media.state.active.get(&target) else {
            break 'pick;
        };
        let Some(slot) = media.surfaces.get(active.surface) else {
            break 'pick;
        };
        let pixel = media_pixel_from_uv(Vec2::new(info.uv[0], info.uv[1]), slot.size);
        focus.hover_pixel = Some(pixel);
        // Forward motion when the face is focused, or first-click-interact
        // (with permission) would let a click through anyway.
        let is_owner = media
            .objects
            .update_flags_by_key(target.object)
            .is_some_and(|flags| flags & FLAGS_OBJECT_YOU_OWNER != 0);
        let may_interact = media
            .data
            .entry(target)
            .is_some_and(|entry| media_permission_allows(entry.perms_interact, is_owner));
        if may_interact
            && (focus.focused == Some(target)
                || media
                    .data
                    .entry(target)
                    .is_some_and(|entry| entry.first_click_interact))
        {
            slot.surface.mouse_move(pixel.0, pixel.1, input.modifiers());
            forwarded_cursor = Some(slot.status.cursor);
        } else {
            // A media face that takes no motion shows the plain arrow.
            forwarded_cursor = Some(CursorKind::Pointer);
        }
    }
    pick_io
        .cursor
        .set_if_neq(MediaHoverCursor(forwarded_cursor));

    if previous.is_some()
        && focus.hover != previous
        && let Some(target) = previous
        && let Some(active) = media.state.active.get(&target)
        && let Some(slot) = media.surfaces.get(active.surface)
    {
        slot.surface.mouse_leave();
    }
}

/// Handle a claimed media click: focus the face, start its surface when
/// needed, and forward the press when interaction is allowed.
fn handle_media_clicks(
    mut clicks: MessageReader<MediaWorldClick>,
    mut data: ResMut<MediaData>,
    mut focus: ResMut<MediaFocus>,
    mut stores: MediaStores,
    objects: Res<ObjectState>,
    input: MediaInput,
    (mut sl_commands, mut requests): (MessageWriter<SlCommand>, ResMut<MediaStartRequests>),
) {
    for click in clicks.read() {
        let Some(object) = objects.full_key(&click.scoped) else {
            continue;
        };
        let target = MediaTarget {
            object,
            face: click.face,
        };
        let Some(entry) = data.entry(target).cloned() else {
            // Media flag set but no data yet: fetch it, ignore the click.
            if let std::collections::hash_map::Entry::Vacant(vacant) = data.requested.entry(object)
            {
                vacant.insert(String::new());
                sl_commands.write(SlCommand(Command::RequestObjectMedia { object_id: object }));
            }
            continue;
        };
        let is_owner = objects
            .update_flags_by_key(object)
            .is_some_and(|flags| flags & FLAGS_OBJECT_YOU_OWNER != 0);
        if !media_permission_allows(entry.perms_interact, is_owner) {
            continue;
        }
        // A click is the user starting the face (click-to-play), which lifts
        // a stop they gave it from the Nearby Media window.
        requests.stopped.remove(&target);
        let was_focused = focus.focused == Some(target);
        focus.focused = Some(target);
        focus.focused_takes_keyboard = false;
        if !stores.state.active.contains_key(&target) {
            // First interaction starts the media (the reference's click-to-play).
            let started = start_media_surface(target, &entry, click.entity, true, &mut stores);
            if !started {
                continue;
            }
        } else if let Some(active) = stores.state.active.get_mut(&target) {
            active.user_started = true;
        }
        focus.focused_takes_keyboard = stores
            .state
            .active
            .get(&target)
            .is_some_and(|active| active.kind == MediaEngineKind::Web);
        // Forward the press when already focused, or on the first click with
        // `first_click_interact`.
        if (was_focused || entry.first_click_interact)
            && let Some(active) = stores.state.active.get(&target)
            && let Some(slot) = stores.surfaces.get(active.surface)
        {
            let pixel = media_pixel_from_uv(click.uv, slot.size);
            slot.surface.set_focus(true);
            slot.surface.mouse_button(
                pixel.0,
                pixel.1,
                sl_cef::MouseButton::Left,
                true,
                1,
                input.modifiers(),
            );
            focus.pressed = Some(target);
        }
    }
}

/// Forward the release of a media press to the surface it went down on (the
/// reference's mouse-capture semantics: the up goes to the pressed media even
/// if the cursor left the face).
fn forward_media_release(
    mouse: Res<ButtonInput<MouseButton>>,
    keyboard: Res<ButtonInput<KeyCode>>,
    mut focus: ResMut<MediaFocus>,
    state: Res<MediaPrimState>,
    surfaces: NonSend<MediaSurfaces>,
) {
    if !mouse.just_released(MouseButton::Left) {
        return;
    }
    let Some(target) = focus.pressed.take() else {
        return;
    };
    let Some(active) = state.active.get(&target) else {
        return;
    };
    let Some(slot) = surfaces.get(active.surface) else {
        return;
    };
    let pixel = focus.hover_pixel.unwrap_or((0, 0));
    slot.surface.mouse_button(
        pixel.0,
        pixel.1,
        sl_cef::MouseButton::Left,
        false,
        1,
        current_modifiers(&keyboard, &mouse),
    );
}

/// Route keyboard input to the focused media face while the media context
/// holds (the world's movement keys are already suppressed by
/// [`crate::input_context`]).
#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system's parameters are its data access"
)]
fn route_media_keyboard(
    context: Res<InputContext>,
    focus: Res<MediaFocus>,
    state: Res<MediaPrimState>,
    surfaces: NonSend<MediaSurfaces>,
    mut keys: MessageReader<KeyboardInput>,
    keyboard: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    ime: Res<MediaIme>,
) {
    // While the IME composes, the keys are the IME's
    // (`sl_viewer_media::media_ime`).
    if *context != InputContext::Media || ime.composing() {
        keys.clear();
        return;
    }
    let Some(target) = focus.focused else {
        return;
    };
    let Some(active) = state.active.get(&target) else {
        return;
    };
    let Some(slot) = surfaces.get(active.surface) else {
        return;
    };
    let modifiers = current_modifiers(&keyboard, &mouse);
    for input in keys.read() {
        if matches!(input.key_code, KeyCode::Escape) {
            continue;
        }
        let down = input.state.is_pressed();
        if let Some(vk) = vk_for_key_code(input.key_code) {
            slot.surface.key(KeyInput {
                down,
                vk,
                modifiers,
            });
        }
        if down
            && let Some(text) = &input.text
            && is_printable_text(text)
        {
            slot.surface.insert_text(text);
        }
    }
}

/// Hand the window's IME messages to the focused web media face, and ask for
/// the window's IME while one holds the keyboard
/// (`sl_viewer_media::media_ime`).
fn route_media_ime(
    context: Res<InputContext>,
    focus: Res<MediaFocus>,
    state: Res<MediaPrimState>,
    surfaces: NonSend<MediaSurfaces>,
    mut events: MessageReader<bevy::window::Ime>,
    mut ime: ResMut<MediaIme>,
) {
    let slot = (*context == InputContext::Media)
        .then_some(focus.focused)
        .flatten()
        .and_then(|target| state.active.get(&target))
        .filter(|active| active.kind == MediaEngineKind::Web)
        .and_then(|active| surfaces.get(active.surface));
    let Some(slot) = slot else {
        events.clear();
        return;
    };
    ime.request();
    for event in events.read() {
        ime.forward(slot.surface.as_ref(), event);
    }
}

/// `Escape` releases media focus (the reference also resets its camera zoom;
/// `sl_client_bevy_viewer::media_controls` owns the zoom state and watches the same edge).
fn release_media_focus_on_escape(
    keyboard: Res<ButtonInput<KeyCode>>,
    context: Res<InputContext>,
    mut focus: ResMut<MediaFocus>,
    state: Res<MediaPrimState>,
    surfaces: NonSend<MediaSurfaces>,
) {
    if !keyboard.just_pressed(KeyCode::Escape) {
        return;
    }
    // Web focus owns the keyboard (Media context); a focused video face
    // leaves the keyboard with the world, so accept its Escape there too.
    let releasable = *context == InputContext::Media
        || (*context == InputContext::World && focus.focused.is_some());
    if !releasable {
        return;
    }
    if let Some(target) = focus.focused.take()
        && let Some(active) = state.active.get(&target)
        && let Some(slot) = surfaces.get(active.surface)
    {
        slot.surface.set_focus(false);
    }
    focus.focused_takes_keyboard = false;
    focus.pressed = None;
}

/// Check a grid-supplied media URL against the scheme allowlist, dropping (and
/// reporting) one it refuses.
///
/// Object and parcel media URLs are written by whoever owns the object or the
/// land, so this is where that data stops being arbitrary: a `file://` URL is
/// one GStreamer's `uridecodebin` would open and CEF would render, on the
/// machine of whoever walks past the prim.
pub(crate) fn validated_media_url(url: &url::Url) -> Option<ValidatedMediaUrl> {
    ValidatedMediaUrl::from_url(url)
        .inspect_err(|error| warn!("media URL not opened: {error}"))
        .ok()
}

/// Enforce each entry's navigation white-list on the live surfaces: a page
/// that navigated somewhere the white-list rejects is bounced back to the
/// last accepted URL (then the home URL); a bounce loop closes the surface —
/// the reference's `mediaNavigateBounceBack`.
fn enforce_media_whitelists(
    data: Res<MediaData>,
    mut state: ResMut<MediaPrimState>,
    mut surfaces: NonSendMut<MediaSurfaces>,
    mut commands: Commands,
) {
    let mut to_close: Vec<MediaTarget> = Vec::new();
    for (target, active) in &mut state.active {
        let Some(entry) = data.entry(*target) else {
            continue;
        };
        let Some(slot) = surfaces.get(active.surface) else {
            continue;
        };
        let current = &slot.status.url;
        if current.is_empty() || slot.status.loading {
            continue;
        }
        let Ok(parsed) = url::Url::parse(current) else {
            continue;
        };
        // Two checks, both on a URL the *page* chose: the entry's own
        // white-list, and the scheme allowlist — a page that redirects itself
        // to `file://` is bounced exactly like one that leaves its white-list.
        let accepted =
            validated_media_url(&parsed).filter(|_scheme_ok| entry.check_candidate_url(&parsed));
        if let Some(accepted) = accepted {
            active.bounces = 0;
            active.last_good_url = Some(accepted);
            continue;
        }
        active.bounces = active.bounces.saturating_add(1);
        if active.bounces > 2 {
            to_close.push(*target);
            continue;
        }
        let back_to = active
            .last_good_url
            .clone()
            .or_else(|| entry.home_url.as_ref().and_then(validated_media_url));
        if let Some(back_to) = back_to {
            warn!("media white-list bounced {current} back to {back_to}");
            slot.surface.navigate(&back_to);
        } else {
            to_close.push(*target);
        }
    }
    for target in to_close {
        close_media_surface(target, &mut state, &mut surfaces, &mut commands);
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::world::{CommandQueue, World};
    use bevy::math::{UVec2, Vec2};
    use bevy::prelude::Commands;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{ObjectKey, Uuid};

    use bevy::prelude::{App, Messages, Update};
    use sl_client_bevy::{
        Command, MediaEntry, SlCommand, SlEvent, SlSessionEvent, TextureEntry, TextureFace,
        TextureKey, encode_texture_entry,
    };
    use sl_viewer_media::media_engine::MediaSurfaces;

    use super::{
        MediaData, MediaPrimState, ObjectMediaData, WorldPurge, WorldScoped as _,
        ingest_media_events, media_permission_allows, media_pixel_from_uv, validated_media_url,
    };

    /// The object the ingest tests stream.
    const CUBE: u128 = 0x000C_0BE0;

    /// A six-faced prim stating the media version `serial`, with the media
    /// flag on face 0 or on none.
    fn cube(serial: u32, flagged: bool) -> Result<sl_client_bevy::Object, String> {
        let mut object = sl_viewer_world_objects::objects::fixture_object(9);
        object.full_id = ObjectKey::from(Uuid::from_u128(CUBE));
        object.media_url = Some(
            format!("x-mv:{serial:010}/{}", Uuid::nil())
                .parse()
                .map_err(|error| format!("the version is no URL: {error}"))?,
        );
        let mut faces = vec![TextureFace::new(TextureKey::from(Uuid::from_u128(7))); 6];
        if flagged && let Some(face) = faces.first_mut() {
            face.media_flags |= 0x01;
        }
        object.texture_entry = encode_texture_entry(&TextureEntry { faces });
        Ok(object)
    }

    /// An app that runs [`ingest_media_events`] alone.
    fn ingest_app() -> App {
        let mut app = App::new();
        app.add_message::<SlEvent>()
            .add_message::<SlCommand>()
            .init_resource::<MediaData>()
            .init_resource::<MediaPrimState>()
            .init_non_send::<MediaSurfaces>()
            .add_systems(Update, ingest_media_events);
        app
    }

    /// Streams `event` and returns how many `RequestObjectMedia` it brought.
    fn fetches_after(app: &mut App, event: SlSessionEvent) -> usize {
        app.world_mut().write_message(SlEvent(event));
        app.update();
        app.world_mut()
            .resource_mut::<Messages<SlCommand>>()
            .drain()
            .filter(|command| matches!(command.0, Command::RequestObjectMedia { .. }))
            .count()
    }

    /// The `ObjectMedia` answer for [`cube`] at version `serial`: a page on
    /// face 0.
    fn answer(serial: u32) -> Result<SlSessionEvent, String> {
        let page = "https://example.com/"
            .parse()
            .map_err(|error| format!("bad test url: {error}"))?;
        let mut faces = vec![None; 6];
        if let Some(face) = faces.first_mut() {
            *face = Some(MediaEntry {
                home_url: Some(page),
                ..MediaEntry::default()
            });
        }
        Ok(SlSessionEvent::ObjectMedia {
            object_id: ObjectKey::from(Uuid::from_u128(CUBE)),
            version: format!("x-mv:{serial:010}/{}", Uuid::nil()),
            faces,
        })
    }

    /// Both grids tell a viewer of a change to a prim's media by sending the
    /// object again with a new version in its `MediaURL`
    /// (`book/src/gridspec/media.md`): each version is fetched, once.
    #[test]
    fn a_new_media_version_is_fetched_once() -> Result<(), String> {
        let mut app = ingest_app();
        let added = SlSessionEvent::ObjectAdded(Box::new(cube(1, true)?));
        assert_eq!(fetches_after(&mut app, added), 1);
        // The same version again, before and after the answer.
        let again = SlSessionEvent::ObjectUpdated(Box::new(cube(1, true)?));
        assert_eq!(fetches_after(&mut app, again.clone()), 0);
        assert_eq!(fetches_after(&mut app, answer(1)?), 0);
        assert_eq!(fetches_after(&mut app, again), 0);
        // A navigation by anybody is the next version.
        let navigated = SlSessionEvent::ObjectUpdated(Box::new(cube(2, true)?));
        assert_eq!(fetches_after(&mut app, navigated), 1);
        Ok(())
    }

    /// An `ObjectImage` that clears a face's media flag and one that sets it
    /// again both leave the version where it was, and the media the grid then
    /// states is not what it stated before. The face that regains the flag is
    /// fetched again.
    #[test]
    fn a_face_that_regains_its_media_flag_is_fetched_again() -> Result<(), String> {
        let mut app = ingest_app();
        let added = SlSessionEvent::ObjectAdded(Box::new(cube(1, true)?));
        assert_eq!(fetches_after(&mut app, added), 1);
        assert_eq!(fetches_after(&mut app, answer(1)?), 0);
        let flagged = SlSessionEvent::ObjectUpdated(Box::new(cube(1, true)?));
        assert_eq!(fetches_after(&mut app, flagged.clone()), 0);
        let cleared = SlSessionEvent::ObjectUpdated(Box::new(cube(1, false)?));
        assert_eq!(fetches_after(&mut app, cleared), 0);
        assert_eq!(fetches_after(&mut app, flagged.clone()), 1);
        // And once only.
        assert_eq!(fetches_after(&mut app, flagged), 0);
        Ok(())
    }

    /// The URL on a prim face is whatever its owner typed. Only the network
    /// schemes reach an engine: a `file://` one would have GStreamer's
    /// `uridecodebin` open a local file and CEF render it, on the machine of
    /// whoever walks past the prim.
    #[test]
    fn a_media_url_the_allowlist_refuses_opens_nothing() -> Result<(), String> {
        for text in [
            "file:///etc/passwd",
            "data:text/html,<script>fetch('http://evil.example')</script>",
            "javascript:alert(1)",
        ] {
            let url = url::Url::parse(text).map_err(|error| format!("bad test url: {error}"))?;
            if let Some(passed) = validated_media_url(&url) {
                return Err(format!("{text} reached an engine as {passed}"));
            }
        }
        let played = url::Url::parse("https://media.example/live/master.m3u8")
            .map_err(|error| format!("bad test url: {error}"))?;
        if validated_media_url(&played).is_none() {
            return Err(String::from("an ordinary https media URL was refused"));
        }
        Ok(())
    }

    #[test]
    fn permissions_gate_anyone_and_owner() {
        // MEDIA_PERM: none=0, owner=1, group=2, anyone=4.
        assert!(media_permission_allows(4, false));
        assert!(media_permission_allows(7, false));
        assert!(!media_permission_allows(0, true));
        assert!(media_permission_allows(1, true));
        assert!(!media_permission_allows(1, false));
        // Group-only is conservatively denied (membership unknown here).
        assert!(!media_permission_allows(2, false));
    }

    #[test]
    fn pixel_mapping_flips_v_and_wraps_repeats() {
        let size = UVec2::new(1000, 500);
        // Top-left of the media is SL uv (0, 1).
        assert_eq!(media_pixel_from_uv(Vec2::new(0.0, 1.0), size), (0, 500));
        // uv v=1 wraps to 0 → y = (1-0)*500? No: fract(1.0) = 0 → y = 500.
        // Centre.
        assert_eq!(media_pixel_from_uv(Vec2::new(0.5, 0.5), size), (500, 250));
        // A repeat outside [0,1] wraps: uv.x = 1.25 samples x = 0.25.
        assert_eq!(media_pixel_from_uv(Vec2::new(1.25, 0.5), size), (250, 250));
        // Negative wraps upward: uv.x = -0.25 samples x = 0.75.
        assert_eq!(media_pixel_from_uv(Vec2::new(-0.25, 0.5), size), (750, 250));
    }

    /// Both maps were insert-only, so `drive_media_surfaces` kept re-scanning
    /// the media faces of every object seen all session. A distant teleport
    /// drops them: their objects are gone, and the live surfaces they were the
    /// wanted-set input for retire on the next drive.
    #[test]
    fn a_world_reset_forgets_every_object_s_media() {
        let object = ObjectKey::from(Uuid::from_u128(3));
        let mut data = MediaData::default();
        data.objects.insert(
            object,
            ObjectMediaData {
                version: "1".to_owned(),
                faces: Vec::new(),
            },
        );
        data.requested.insert(object, "1".to_owned());

        let mut world = World::new();
        let mut queue = CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, &world);
            data.purge_world(WorldPurge::default(), &mut commands);
        }
        queue.apply(&mut world);

        assert!(data.objects.is_empty());
        assert!(data.requested.is_empty());
    }
}
