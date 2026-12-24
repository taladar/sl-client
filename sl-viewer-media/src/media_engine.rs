//! The viewer's media engine runtime (`viewer-media-prim-browser` /
//! `viewer-video-playback`): the Bevy side of the `sl_media` boundary and
//! its **two** engines — offscreen Chromium ([`sl_cef`]) for web pages, and
//! GStreamer ([`sl_gst`]) for direct video / audio URLs — one offscreen
//! *surface* per page / stream, pumped once per frame on the main thread,
//! each surface's BGRA frames mirrored into a Bevy [`Image`] that UI widgets
//! ([`crate::browser_widget`]) and in-world media faces
//! (`media_prim`) sample. Which engine serves a URL is decided by
//! `sl_media::classify_url` (the `mime_types.xml` dispatch); the mirror
//! path is engine-agnostic.
//!
//! Everything CEF is thread-affine and `!Send`, so the engines and the
//! surface table live in **non-send** resources ([`MediaEngine`],
//! [`MediaSurfaces`]) — Bevy then schedules every system touching them onto
//! the main thread, which is exactly the thread that initialised CEF. The
//! GStreamer backend is pumped on the same thread for uniformity (its
//! pipelines run their own streaming threads regardless).
//!
//! The engines are optional at every level: `--disable-web-media` /
//! `--disable-video-media` skip initialisation, a missing `sl-cef-helper`
//! binary or engine runtime fails soft (a warning, no surfaces), and every
//! consumer treats "no engine" as "surface never appears".

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bevy::asset::{AssetMut, RenderAssetUsages};
use bevy::image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use sl_audio::{Bus, Mixer};
use sl_cef::chromium::CefMediaBackend;
use sl_cef::{BackendConfig, MediaBackend, SurfaceConfig, SurfaceStatus};

use crate::media_audio::MixerStream;
use sl_viewer_kit::face_material::FaceMaterial;

/// System sets ordering the media engine's frame work: consumers that create
/// or drive surfaces run **after** [`MediaEngineSystems::Pump`], which is when
/// paints and status changes land.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaEngineSystems {
    /// Pump CEF's message loop and mirror new frames / status snapshots.
    Pump,
}

/// A handle to one live media surface in [`MediaSurfaces`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MediaSurfaceId(u64);

impl MediaSurfaceId {
    /// The sentinel a consumer holds when the engine refused (or has no)
    /// surface, so creation is not retried every frame. Never present in the
    /// surface table.
    pub const PLACEHOLDER: Self = Self(u64::MAX);
}

/// Which engine a surface runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MediaEngineKind {
    /// The web browser engine (CEF).
    #[default]
    Web,
    /// The video / audio playback engine (GStreamer).
    Video,
}

/// The global engines (non-send resource): each `None` until initialised,
/// and again after shutdown or a failed initialisation.
#[derive(Default)]
pub struct MediaEngine {
    /// The web (CEF) backend, when live.
    backend: Option<Box<dyn MediaBackend>>,
    /// The video / audio playback (GStreamer) backend, when live.
    video_backend: Option<Box<dyn MediaBackend>>,
    /// Whether initialisation already ran (successfully or not), so it is
    /// attempted once.
    initialized: bool,
    /// Whether the web engine is enabled at all (`--disable-web-media`
    /// clears it).
    pub enabled: bool,
    /// Whether the video engine is enabled at all (`--disable-video-media`
    /// clears it).
    pub video_enabled: bool,
    /// Whether the viewer has a display, or the web engine must run on
    /// Chromium's headless platform.
    display: EngineDisplay,
}

/// Whether the viewer the engines serve has a display to reach for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum EngineDisplay {
    /// A real window on a desktop.
    #[default]
    Present,
    /// No display at all (`--headless`).
    Absent,
}

/// Hand-written because the backends are trait objects, which cannot derive
/// [`Debug`]. What is worth reporting is which of them are live — the innards
/// belong to CEF and GStreamer.
impl core::fmt::Debug for MediaEngine {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MediaEngine")
            .field("backend", &self.backend.is_some())
            .field("video_backend", &self.video_backend.is_some())
            .finish_non_exhaustive()
    }
}

impl MediaEngine {
    /// Whether the web engine is live, so a browser view will draw a page: a
    /// panel with a text stand-in for its page shows that instead while this
    /// is `false` (disabled, failed, or not initialised yet).
    #[must_use]
    pub fn has_web(&self) -> bool {
        self.backend.is_some()
    }

    /// Injects a cookie into the web engine's **shared** (trusted-UI) request
    /// context (the one non-isolated browser panels use), so those surfaces
    /// open already authenticated. A no-op (returning `Ok`) when the web
    /// engine is not live. Must run on the pump thread — this is a non-send
    /// resource, so Bevy already schedules its readers there.
    ///
    /// # Errors
    /// Propagates a [`sl_cef::MediaError`] from the engine when the shared
    /// cookie store rejects the cookie.
    pub fn set_shared_cookie(
        &mut self,
        cookie: &sl_cef::SharedCookie,
    ) -> Result<(), sl_cef::MediaError> {
        match self.backend.as_mut() {
            Some(backend) => backend.set_shared_cookie(cookie),
            None => Ok(()),
        }
    }

    /// Clears every cookie in the web engine's shared request context (a
    /// logged-out / switched avatar's web session must not persist). A no-op
    /// when the web engine is not live.
    ///
    /// # Errors
    /// Propagates a [`sl_cef::MediaError`] from the engine.
    pub fn clear_shared_cookies(&mut self) -> Result<(), sl_cef::MediaError> {
        match self.backend.as_mut() {
            Some(backend) => backend.clear_shared_cookies(),
            None => Ok(()),
        }
    }
}

/// One live surface: the engine-side handle plus the Bevy image its frames
/// are mirrored into.
pub struct MediaSlot {
    /// Which engine the surface runs on (decides the control set the UI
    /// offers: navigation for web, transport for video).
    pub kind: MediaEngineKind,
    /// The engine surface.
    pub surface: Box<dyn sl_cef::MediaSurface>,
    /// The Bevy image the newest frame lives in (BGRA, sRGB).
    pub image: Handle<Image>,
    /// The newest status snapshot (refreshed each pump).
    pub status: SurfaceStatus,
    /// The current image size in pixels.
    pub size: UVec2,
    /// Materials sampling [`image`](Self::image) that must be touched when the
    /// frame changes: a `StandardMaterial`'s bind group caches the texture
    /// view and nothing watches `AssetEvent<Image>` for materials (see
    /// `textures::PrimTextures::materials`), so each new frame marks
    /// these changed.
    ///
    /// Held as **ids**, not handles, and that is load-bearing: a face is
    /// re-materialised on every rebuild and resize, so the list only stays
    /// bounded if its pruners can *see* that an entry's material is dead. A
    /// strong `Handle` here would keep it alive and the prune would never drop
    /// anything — every material the surface ever wore would be retained, and
    /// touched, for the rest of the session. Pruned where the entries are added
    /// (`media_prim::apply_media_material`) and again on every resize below.
    pub touch_materials: Vec<AssetId<FaceMaterial>>,
    /// The last frame generation mirrored into [`image`](Self::image).
    seen_frame: u64,
    /// Whether a close was requested; the slot is pruned once the engine
    /// reports the browser closed.
    closing: bool,
    /// The surface's bridge into the shared mixer: the surface pushes its PCM
    /// here (media bus — spatial for a prim, 2-D for a UI panel) instead of
    /// opening its own audio device. `None` only when the mixer never opened.
    pub audio: Option<MixerStream>,
}

/// Hand-written because the surface is a trait object, which cannot derive
/// [`Debug`]. The kind and the image handle are the identifying parts.
impl core::fmt::Debug for MediaSlot {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MediaSlot")
            .field("kind", &self.kind)
            .field("image", &self.image)
            .finish_non_exhaustive()
    }
}

/// The table of live surfaces (non-send resource).
#[derive(Debug, Default)]
pub struct MediaSurfaces {
    /// The live slots by id.
    slots: HashMap<MediaSurfaceId, MediaSlot>,
    /// The next id to hand out.
    next: u64,
}

impl MediaSurfaces {
    /// Creates a surface through `engine`'s web (CEF) backend, allocating its
    /// mirror [`Image`] (a 1×1 placeholder until the first paint arrives).
    /// Returns `None` when the engine is not live or refuses the surface.
    pub fn create(
        &mut self,
        engine: &mut MediaEngine,
        images: &mut Assets<Image>,
        config: &SurfaceConfig,
    ) -> Option<MediaSurfaceId> {
        // UI browser panels (floaters, login, profile web tab) are 2-D on the
        // media bus.
        self.create_kind(engine, images, config, MediaEngineKind::Web, false)
    }

    /// Creates a surface on the backend for `kind` (web pages on CEF, direct
    /// video / audio on GStreamer), allocating its mirror [`Image`] and opening
    /// its shared-mixer audio bridge (`spatial` = positional at a prim, false =
    /// 2-D for a UI panel). Returns `None` when that engine is not live or
    /// refuses the surface.
    pub fn create_kind(
        &mut self,
        engine: &mut MediaEngine,
        images: &mut Assets<Image>,
        config: &SurfaceConfig,
        kind: MediaEngineKind,
        spatial: bool,
    ) -> Option<MediaSurfaceId> {
        let backend = match kind {
            MediaEngineKind::Web => engine.backend.as_mut()?,
            MediaEngineKind::Video => engine.video_backend.as_mut()?,
        };
        match backend.create_surface(config) {
            Ok(surface) => {
                let id = MediaSurfaceId(self.next);
                self.next = self.next.wrapping_add(1);
                let image = images.add(placeholder_image());
                // Route the surface's audio into the shared mixer's media bus.
                let (audio_stream, sink) = MixerStream::new(Bus::Media, spatial);
                surface.set_audio_sink(sink);
                self.slots.insert(
                    id,
                    MediaSlot {
                        kind,
                        surface,
                        image,
                        status: SurfaceStatus::default(),
                        size: UVec2::ONE,
                        touch_materials: Vec::new(),
                        seen_frame: 0,
                        closing: false,
                        audio: Some(audio_stream),
                    },
                );
                Some(id)
            }
            Err(error) => {
                warn!("media surface creation failed: {error}");
                None
            }
        }
    }

    /// The slot for `id`, if live.
    #[must_use]
    pub fn get(&self, id: MediaSurfaceId) -> Option<&MediaSlot> {
        self.slots.get(&id)
    }

    /// The mutable slot for `id`, if live.
    pub fn get_mut(&mut self, id: MediaSurfaceId) -> Option<&mut MediaSlot> {
        self.slots.get_mut(&id)
    }

    /// Requests the surface's close; the slot is pruned once the engine
    /// confirms it.
    pub fn close(&mut self, id: MediaSurfaceId) {
        if let Some(slot) = self.slots.get_mut(&id) {
            slot.closing = true;
            slot.surface.request_close();
        }
    }
}

/// A 1×1 transparent BGRA image, the placeholder every surface starts on.
fn placeholder_image() -> Image {
    Image::new(
        Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        vec![0, 0, 0, 0],
        TextureFormat::Bgra8UnormSrgb,
        RenderAssetUsages::default(),
    )
}

/// The media engine plugin. `enabled: false` (from `--disable-web-media`) /
/// `video_enabled: false` (from `--disable-video-media`) register the
/// resources but never initialise that engine, so its consumers see a
/// permanently empty surface table.
#[derive(Debug)]
pub struct MediaEnginePlugin {
    /// Whether the web (CEF) engine may initialise at all.
    pub enabled: bool,
    /// Whether the video (GStreamer) engine may initialise at all.
    pub video_enabled: bool,
    /// Whether the viewer runs with no display (`--headless`), so the web
    /// engine must not look for one either.
    pub headless: bool,
}

impl Plugin for MediaEnginePlugin {
    fn build(&self, app: &mut App) {
        app.insert_non_send(MediaEngine {
            backend: None,
            video_backend: None,
            initialized: false,
            enabled: self.enabled,
            video_enabled: self.video_enabled,
            display: if self.headless {
                EngineDisplay::Absent
            } else {
                EngineDisplay::Present
            },
        });
        app.insert_non_send(MediaSurfaces::default());
        app.add_systems(Startup, initialize_media_engine);
        app.add_systems(Update, pump_media_engine.in_set(MediaEngineSystems::Pump));
        app.add_systems(Last, shutdown_media_engine_on_exit);
    }
}

/// Startup: initialise the engine runtimes (once) — CEF pointed at the
/// `sl-cef-helper` binary next to the viewer executable and the shared cache
/// directory, GStreamer with a loud log of the system's playback gaps
/// (missing HTTP source / decoders). Failure is soft: the viewer runs
/// without the failed engine.
fn initialize_media_engine(
    mut engine: NonSendMut<MediaEngine>,
    paths: Option<Res<sl_viewer_platform::paths::ViewerPaths>>,
) {
    if engine.initialized {
        return;
    }
    engine.initialized = true;
    if engine.video_enabled {
        match sl_gst::GstMediaBackend::initialize() {
            Ok(backend) => {
                engine.video_backend = Some(Box::new(backend));
                info!("video-media engine (GStreamer) initialised");
                for gap in sl_gst::playback_gaps() {
                    warn!("video-media capability gap: {gap}");
                }
            }
            Err(error) => {
                warn!("video-media engine failed to initialise; continuing without it: {error}");
            }
        }
    }
    if !engine.enabled {
        return;
    }
    let subprocess_path = helper_path();
    if subprocess_path.is_none() {
        warn!(
            "sl-cef-helper not found next to the viewer binary; web media (media-on-a-prim, \
             embedded browser) is disabled"
        );
        return;
    }
    // A profile of this process's own: Chromium locks its profile, so a shared
    // one would let only the first of several viewers start web media.
    let root = paths.and_then(|paths| paths.media_engine_cache_dir());
    let cache_dir = match sl_viewer_platform::paths::claim_media_engine_profile(root.as_deref()) {
        Ok(dir) => dir,
        Err(error) => {
            warn!("web media (media-on-a-prim, embedded browser) is disabled: {error}");
            return;
        }
    };
    info!("web-media profile: {}", cache_dir.display());
    let config = BackendConfig {
        cache_dir,
        subprocess_path,
        locale: None,
        user_agent_product: Some(format!("SLClientBevyViewer/{}", clap::crate_version!())),
        headless: engine.display == EngineDisplay::Absent,
    };
    match CefMediaBackend::initialize(&config) {
        Ok(backend) => {
            engine.backend = Some(Box::new(backend));
            info!("web-media engine (CEF) initialised");
        }
        Err(error) => {
            warn!("web-media engine failed to initialise; continuing without it: {error}");
        }
    }
}

/// The expected path of the CEF subprocess helper: `sl-cef-helper` next to
/// the running executable — or, for a test binary cargo built, next to the
/// binaries in its profile directory, where cargo put the helper. `None` when
/// it is in neither place.
fn helper_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let beside = dir.join("sl-cef-helper");
    if beside.is_file() {
        return Some(beside);
    }
    let helper = test_binary_profile(dir)?.join("sl-cef-helper");
    helper.is_file().then_some(helper)
}

/// The profile directory (`target/debug`, …) of a cargo-built test binary in
/// `dir`: `<profile>/deps/` in cargo's old layout, and
/// `<profile>/build/<package>/<hash>/out/` in the build-dir layout cargo 1.100
/// builds test binaries into. `None` for a directory in neither layout.
fn test_binary_profile(dir: &Path) -> Option<&Path> {
    let name = dir.file_name()?;
    if name == "deps" {
        return dir.parent();
    }
    if name != "out" {
        return None;
    }
    let build = dir.parent()?.parent()?.parent()?;
    if build.file_name()? == "build" {
        build.parent()
    } else {
        None
    }
}

/// Per-frame: pump CEF (all paint / status callbacks fire inside), then
/// mirror each surface's new frame into its [`Image`] and refresh its status
/// snapshot. Prunes slots whose browser finished closing.
///
/// The mirror deliberately distinguishes two cases:
/// - **Same size**: mutate the existing image's pixel data in place. Bevy's
///   `GpuImage::prepare_asset` sees an unchanged texture descriptor with
///   `COPY_DST` and streams the new data into the **same** GPU texture, so
///   every material / UI bind group referencing it stays valid — no rebuild.
/// - **Size changed** (first real frame after the 1×1 placeholder, resizes):
///   insert a fresh image (new GPU texture) and touch the materials sampling
///   it once so their cached bind groups rebuild. Replacing the asset every
///   frame instead (the first attempt) starved `bevy_pbr`'s material
///   re-prepare and left faces permanently sampling the placeholder.
fn pump_media_engine(
    mut engine: NonSendMut<MediaEngine>,
    mut surfaces: NonSendMut<MediaSurfaces>,
    mut images: ResMut<Assets<Image>>,
    // Optional: the shared mixer exists in the full viewer but may be absent (no
    // audio device, or a UI-only host), in which case the surfaces' audio bridges
    // simply never open — the frames still mirror.
    mut mixer: Option<NonSendMut<Mixer>>,
    // Optional: the in-world PBR face-material store exists in the full viewer but
    // not in a UI-only host (the gallery renders the browser surface into a UI
    // `ImageNode`, which registers no `touch_materials`), so a missing store just
    // means there are no media faces to refresh — not an error.
    mut materials: Option<ResMut<Assets<FaceMaterial>>>,
) {
    if let Some(backend) = engine.backend.as_mut() {
        backend.pump();
    }
    if let Some(backend) = engine.video_backend.as_mut() {
        backend.pump();
    }

    let mut finished: Vec<MediaSurfaceId> = Vec::new();
    for (&id, slot) in &mut surfaces.slots {
        // Reconcile the surface's mixer input with its format / stop / position.
        if let Some(mixer) = mixer.as_deref_mut()
            && let Some(audio) = slot.audio.as_mut()
        {
            audio.service(mixer);
        }
        slot.status = slot.surface.status();
        if slot.status.closed {
            if slot.closing {
                finished.push(id);
            }
            continue;
        }
        let mut new_image: Option<Image> = None;
        let mut updated = false;
        let slot_size = slot.size;
        let image_id = slot.image.id();
        slot.surface
            .with_new_frame(&mut slot.seen_frame, &mut |frame| {
                let frame_size = UVec2::new(frame.width, frame.height);
                if frame_size == slot_size
                    && let Some(mut image) = images.get_mut(image_id)
                    && let Some(data) = image.data.as_mut()
                    && data.len() == frame.bgra.len()
                {
                    data.clear();
                    data.extend_from_slice(frame.bgra);
                    updated = true;
                } else {
                    let mut image = Image::new(
                        Extent3d {
                            width: frame.width,
                            height: frame.height,
                            depth_or_array_layers: 1,
                        },
                        TextureDimension::D2,
                        frame.bgra.to_vec(),
                        TextureFormat::Bgra8UnormSrgb,
                        RenderAssetUsages::default(),
                    );
                    // COPY_DST lets later same-size frames stream into this
                    // texture without recreating it (see the system docs).
                    image.texture_descriptor.usage =
                        bevy::render::render_resource::TextureUsages::TEXTURE_BINDING
                            | bevy::render::render_resource::TextureUsages::COPY_DST;
                    // Second Life samples face textures with GL_REPEAT, and a
                    // media face honours the face's authored texture repeats /
                    // offsets (the reference wraps media picks with fmod), so
                    // the media image must wrap too — the default clamp
                    // sampler smears the page's edge pixels across the rest of
                    // the face wherever the transform leaves [0, 1].
                    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
                        address_mode_u: ImageAddressMode::Repeat,
                        address_mode_v: ImageAddressMode::Repeat,
                        address_mode_w: ImageAddressMode::Repeat,
                        ..ImageSamplerDescriptor::linear()
                    });
                    new_image = Some(image);
                }
            });
        if let Some(image) = new_image {
            let new_size = UVec2::new(image.width(), image.height());
            let _replaced = images.insert(image_id, image);
            slot.size = new_size;
            // A new GPU texture: rebuild the bind group of every material
            // sampling this image (see MediaSlot::touch_materials). With no
            // material store (a UI-only host), there are no faces to touch.
            // The touch and the prune are the same pass: a material still alive
            // is marked changed and kept, one whose last strong handle (the
            // face's `MeshMaterial3d`) is gone is dropped from the list. The
            // mark is `into_inner`: `get_mut` alone raises no
            // `AssetEvent::Modified` until the `AssetMut` is mutably borrowed.
            if let Some(materials) = materials.as_mut() {
                slot.touch_materials.retain(|material| {
                    materials
                        .get_mut(*material)
                        .map(AssetMut::into_inner)
                        .is_some()
                });
            }
            debug!(
                "media surface resized to {}x{} ({:?}, {} material(s) touched)",
                new_size.x,
                new_size.y,
                image_id,
                slot.touch_materials.len()
            );
            updated = true;
        }
        // Internal debugging: dump each surface's newest mirrored frame as a
        // PPM so a black-face report can be split into "engine sent black"
        // vs "render path lost it".
        if updated && let Some(dir) = std::env::var_os("SL_VIEWER_DUMP_MEDIA_FRAMES") {
            dump_media_frame(std::path::Path::new(&dir), id, &images, slot);
        }
    }
    for id in finished {
        if let Some(mut slot) = surfaces.slots.remove(&id)
            && let Some(mixer) = mixer.as_deref_mut()
            && let Some(mut audio) = slot.audio.take()
        {
            audio.close(mixer);
        }
    }
}

/// Internal debugging (`SL_VIEWER_DUMP_MEDIA_FRAMES=<dir>`): write `slot`'s
/// newest mirrored frame as `media-surface-<id>.ppm` under `dir`.
fn dump_media_frame(
    dir: &std::path::Path,
    id: MediaSurfaceId,
    images: &Assets<Image>,
    slot: &MediaSlot,
) {
    let Some(image) = images.get(slot.image.id()) else {
        return;
    };
    let Some(data) = image.data.as_ref() else {
        return;
    };
    let mut out = format!("P6\n{} {}\n255\n", slot.size.x, slot.size.y).into_bytes();
    for &[b, g, r, _a] in data.as_chunks::<4>().0 {
        out.push(r);
        out.push(g);
        out.push(b);
    }
    let _created = fs_err::create_dir_all(dir);
    let _written = fs_err::write(dir.join(format!("media-surface-{id:?}.ppm")), &out);
}

/// On app exit: close every surface and tear the engine down cleanly (CEF
/// must shut down on its own thread; the backend's `Drop` would also do this,
/// but doing it while the world is still intact keeps the teardown ordered).
fn shutdown_media_engine_on_exit(
    mut exits: MessageReader<AppExit>,
    mut engine: NonSendMut<MediaEngine>,
    mut surfaces: NonSendMut<MediaSurfaces>,
) {
    if exits.read().next().is_none() {
        return;
    }
    for slot in surfaces.slots.values_mut() {
        slot.surface.request_close();
    }
    surfaces.slots.clear();
    if let Some(mut backend) = engine.backend.take() {
        backend.shutdown();
    }
    if let Some(mut backend) = engine.video_backend.take() {
        backend.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use pretty_assertions::assert_eq;

    use super::test_binary_profile;

    #[test]
    fn a_test_binary_in_deps_belongs_to_the_profile_above() {
        assert_eq!(
            test_binary_profile(Path::new("/w/target/debug/deps")),
            Some(Path::new("/w/target/debug"))
        );
    }

    #[test]
    fn a_test_binary_in_the_build_dir_layout_belongs_to_its_profile() {
        assert_eq!(
            test_binary_profile(Path::new(
                "/w/target/debug/build/sl-client-bevy-viewer/0406984910e1fb47/out"
            )),
            Some(Path::new("/w/target/debug"))
        );
    }

    #[test]
    fn other_directories_belong_to_no_profile() {
        assert_eq!(test_binary_profile(Path::new("/w/target/debug")), None);
        assert_eq!(test_binary_profile(Path::new("/w/a/b/c/out")), None);
    }
}
