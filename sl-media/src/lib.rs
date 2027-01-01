//! Engine-agnostic media-surface traits and types for Second Life / OpenSim
//! viewers.
//!
//! A viewer renders two very different kinds of media onto the same in-world
//! surfaces (prim faces, UI panels): **web pages** (an offscreen browser —
//! the `sl-cef` crate) and **video / audio streams** (a media player — the
//! `sl-gst` crate). This crate is the boundary both engines implement, so the
//! viewer's surface-driving, input-routing and texture-mirroring code never
//! touches an engine type:
//!
//! - [`MediaBackend`] — an engine: initialise once, create surfaces, pump
//!   once per frame, shut down.
//! - [`MediaSurface`] — one offscreen surface: navigation, resize, portable
//!   mouse/keyboard input in, BGRA frames and status snapshots out — plus
//!   the time-based playback controls ([`MediaSurface::play`] /
//!   [`pause`](MediaSurface::pause) / [`seek`](MediaSurface::seek)) a video
//!   surface honours and a browser surface ignores.
//! - [`ValidatedMediaUrl`] — a URL that passed the **scheme allowlist**, and
//!   the only thing a surface can be pointed at. Parcel and prim media URLs
//!   come from any land or object owner, so the scheme is checked once, at the
//!   boundary, and the type carries that evidence from there on.
//! - [`classify_url`] — the URL → [`MediaKind`] dispatch that decides which
//!   engine a media URL goes to (the reference viewer's `mime_types.xml`
//!   dispatch, by URL scheme / extension).
//!
//! Design notes (see `roadmap/in-progress/viewer-media-prim-browser.md` and
//! `roadmap/done/viewer-video-playback.md` in the workspace): input
//! crosses the boundary as portable *Windows virtual-key code + text* (never
//! native key blobs), frames cross as CPU BGRA buffers (zero-copy is deferred
//! headroom), and everything is **single-threaded** from the caller's view:
//! backends are pumped on the caller's thread and none of the trait objects
//! are required to be `Send`.

use std::path::PathBuf;
use std::sync::Arc;

/// A realtime PCM sink a media engine pushes decoded audio into, so the viewer's
/// **shared mixer** — not the engine — owns the audio device.
///
/// This is the audio counterpart of the BGRA frame path: both GStreamer and CEF
/// produce PCM on their own threads and their own clocks (a network stream's
/// clock, a decoder's clock, the browser's audio thread), all different from the
/// sound card's. An implementation must therefore be cheap and thread-safe — it
/// may only hand the samples to a realtime-safe channel and must never block on,
/// or touch, engine or UI state. The viewer supplies the implementation (a bridge
/// to one mixer input, with the clock-drift correction living there); the engines
/// call it.
///
/// Samples are always 32-bit float. The engines deliver whatever channel count
/// the source produces; the implementation is free to down-/up-mix to the layout
/// its mixer input expects.
pub trait AudioSink: Send + Sync {
    /// (Re)establish the source PCM format: `sample_rate` in Hz and `channels`
    /// (the source's channel count). Called once when a stream starts and again
    /// whenever the source changes format — CEF may switch sample rate / channels
    /// several times within one page. The implementation rebuilds its resampling
    /// channel for the new rate; pushes are dropped until the new format is in
    /// place.
    fn configure(&self, sample_rate: u32, channels: u16);
    /// Push interleaved f32 PCM (`samples.len() == frames * channels`), the shape
    /// GStreamer's `appsink` delivers.
    fn push_interleaved(&self, samples: &[f32], channels: u16);
    /// Push planar (de-interleaved) f32 PCM, one slice of `frames` samples per
    /// channel — the shape CEF's `on_audio_stream_packet` delivers.
    fn push_planar(&self, planes: &[&[f32]]);
    /// Mute or unmute this source at the mixer input, retaining the level. This is
    /// the per-surface control the reference viewer reduces to; the mixer keeps
    /// feeding the input (silence while muted) rather than tearing the source
    /// down, so a looped / attached source stays time-coherent.
    fn set_muted(&self, muted: bool);
    /// The source stopped producing (end of stream, or the stream was stopped);
    /// the mixer input may be closed until the next [`configure`](Self::configure).
    fn stopped(&self);
}

/// Errors surfaced by a media backend.
#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    /// The engine's global runtime failed to initialise (or was initialised
    /// twice).
    #[error("media engine initialisation failed: {0}")]
    Init(String),
    /// Creating a media surface failed.
    #[error("media surface creation failed: {0}")]
    SurfaceCreation(String),
    /// Injecting or clearing a cookie in the shared request context failed.
    #[error("shared-context cookie operation failed: {0}")]
    Cookie(String),
}

/// Why a URL was refused a media surface.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MediaUrlError {
    /// The text is not a URL at all.
    #[error("not a URL: {0}")]
    Malformed(#[from] url::ParseError),
    /// The URL parses, but its scheme is not one a media surface may open.
    #[error(
        "URL scheme `{scheme}` is not one a media surface may open (allowed: {allowed}) — {url}"
    )]
    SchemeNotAllowed {
        /// The rejected scheme, lower-cased.
        scheme: String,
        /// The rejected URL, for the log line that reports the refusal.
        url: String,
        /// The allowed schemes, comma-separated, so the message is
        /// self-contained.
        allowed: String,
    },
}

/// A URL a media surface may be pointed at: one whose **scheme** passed
/// [`MEDIA_URL_SCHEMES`].
///
/// Media URLs are attacker-supplied data — any land owner sets a parcel's
/// media and music URL, any object owner sets a prim face's. Without a filter
/// they reach CEF (`file://`, `data:`, `javascript:`) and GStreamer's
/// `uridecodebin` (`file://`, which it opens happily), letting that owner make
/// another avatar's viewer open and render a local file on a prim face.
///
/// The check therefore happens **once**, where remote data enters, and the
/// type carries the evidence from there: [`SurfaceConfig::initial_url`],
/// [`MediaSurface::navigate`] and [`classify_url`] take this type and nothing
/// else, so no path into an engine can skip the filter by accident. The two
/// deliberate exceptions are named for what they are —
/// [`blank`](Self::blank) and [`viewer_authored`](Self::viewer_authored) —
/// and neither may be handed remote data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedMediaUrl(MediaUrlSource);

/// Where a [`ValidatedMediaUrl`] came from.
///
/// [`Blank`](Self::Blank) is a variant of its own rather than a parsed
/// `about:blank` so that [`ValidatedMediaUrl::blank`] is infallible (a
/// `Result` there would push an unhandleable error into every
/// [`SurfaceConfig::default`] caller).
#[derive(Debug, Clone, PartialEq, Eq)]
enum MediaUrlSource {
    /// The engine's own empty page, `about:blank` — never remote data.
    Blank,
    /// A URL that passed the allowlist, or one the viewer itself authored.
    Url(url::Url),
}

/// The engine's empty page.
const BLANK_URL: &str = "about:blank";

impl ValidatedMediaUrl {
    /// The engine's empty page (`about:blank`): a surface with nothing loaded.
    ///
    /// Not reachable through [`parse`](Self::parse) — `about:` is exactly the
    /// kind of scheme the allowlist keeps remote data away from, so the empty
    /// page is a constructor of its own.
    #[must_use]
    pub const fn blank() -> Self {
        Self(MediaUrlSource::Blank)
    }

    /// Validate an already-parsed URL.
    ///
    /// # Errors
    /// [`MediaUrlError::SchemeNotAllowed`] when the scheme is not in
    /// [`MEDIA_URL_SCHEMES`].
    pub fn from_url(url: &url::Url) -> Result<Self, MediaUrlError> {
        let scheme = url.scheme().to_ascii_lowercase();
        if MEDIA_URL_SCHEMES.contains(&scheme.as_str()) {
            Ok(Self(MediaUrlSource::Url(url.clone())))
        } else {
            Err(MediaUrlError::SchemeNotAllowed {
                scheme,
                url: url.to_string(),
                allowed: MEDIA_URL_SCHEMES.join(", "),
            })
        }
    }

    /// Parse and validate a URL supplied as text (a grid field, a typed
    /// address, a page's popup request).
    ///
    /// # Errors
    /// [`MediaUrlError::Malformed`] when the text is not a URL,
    /// [`MediaUrlError::SchemeNotAllowed`] when its scheme is not in
    /// [`MEDIA_URL_SCHEMES`].
    pub fn parse(text: &str) -> Result<Self, MediaUrlError> {
        Self::from_url(&url::Url::parse(text)?)
    }

    /// A URL the **viewer itself** composed, exempt from the allowlist — the
    /// offline `data:` specimen page of the widget gallery is the one case.
    ///
    /// Never call this with anything derived from grid data, a page, or user
    /// input: it is the one door past the filter, and it is named so that a
    /// reviewer sees a claim about provenance being made.
    ///
    /// # Errors
    /// [`MediaUrlError::Malformed`] when the text is not a URL. The scheme is
    /// deliberately not checked — that is what this constructor is for.
    pub fn viewer_authored(text: &str) -> Result<Self, MediaUrlError> {
        Ok(Self(MediaUrlSource::Url(url::Url::parse(text)?)))
    }

    /// The URL as text, the form the engines take.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match &self.0 {
            MediaUrlSource::Blank => BLANK_URL,
            MediaUrlSource::Url(url) => url.as_str(),
        }
    }

    /// The URL's scheme, lower-case.
    #[must_use]
    pub fn scheme(&self) -> &str {
        match &self.0 {
            MediaUrlSource::Blank => "about",
            MediaUrlSource::Url(url) => url.scheme(),
        }
    }

    /// The parsed URL, for callers needing more than the text (a host name,
    /// say). [`None`] for the empty page, which has no host, path or query
    /// worth reading.
    #[must_use]
    pub const fn url(&self) -> Option<&url::Url> {
        match &self.0 {
            MediaUrlSource::Blank => None,
            MediaUrlSource::Url(url) => Some(url),
        }
    }

    /// The URL's path, for the extension-based [`classify_url`] dispatch.
    #[must_use]
    pub fn path(&self) -> &str {
        match &self.0 {
            MediaUrlSource::Blank => "blank",
            MediaUrlSource::Url(url) => url.path(),
        }
    }
}

impl core::fmt::Display for ValidatedMediaUrl {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Configuration for initialising a [`MediaBackend`].
#[derive(Debug, Clone)]
pub struct BackendConfig {
    /// Root directory for the engine's caches and logs. Must be absolute and
    /// writable; created if missing.
    pub cache_dir: PathBuf,
    /// Path to the subprocess helper executable (`sl-cef-helper`). When
    /// `None`, an engine needing subprocesses re-executes the current binary,
    /// which requires the embedder to detect a child invocation at the very
    /// top of `main`. Engines without subprocesses ignore this.
    pub subprocess_path: Option<PathBuf>,
    /// BCP-47 locale for the engine UI and `Accept-Language`, e.g. `en-US`.
    pub locale: Option<String>,
    /// Extra product token appended to the user agent, e.g.
    /// `SLClientViewer/0.1`.
    pub user_agent_product: Option<String>,
    /// Whether the embedder runs with no display at all (a headless viewer):
    /// the engine must then not reach for a windowing system either. For
    /// Chromium that is its `headless` Ozone platform, without which it exits
    /// on start when there is no Wayland or X display to connect to.
    pub headless: bool,
}

/// Who wrote the content a surface loads — the viewer itself, or whoever
/// owns the object/parcel the media hangs off.
///
/// This is the surface's whole trust decision, and two things read it: the
/// **request context** (an in-world page must never see the grid web-session
/// cookie the trusted panels carry) and the **capability set** the engine
/// grants the page (clipboard, storage, window control — see
/// `sl_cef::chromium`). Both used to hang off one `isolated: bool`, which
/// named the storage half and left the capability half at the engine's
/// defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SurfaceTrust {
    /// Content the viewer chose: a search tab, a profile page, the web
    /// floater, a viewer-authored page. These share the global request
    /// context, so a grid login persists across them.
    Viewer,
    /// Content an object or parcel owner wrote: media-on-a-prim, parcel
    /// media. Hostile by assumption — the default.
    #[default]
    InWorld,
}

impl SurfaceTrust {
    /// Whether the surface needs its own request context (cookies, storage)
    /// rather than the shared trusted-UI one.
    #[must_use]
    pub const fn is_isolated(self) -> bool {
        matches!(self, Self::InWorld)
    }
}

/// Configuration for creating one [`MediaSurface`].
#[derive(Debug, Clone)]
pub struct SurfaceConfig {
    /// Initial surface width in pixels (clamped to at least 1).
    pub width: u32,
    /// Initial surface height in pixels (clamped to at least 1).
    pub height: u32,
    /// The URL to load on creation (see [`ValidatedMediaUrl`]).
    pub initial_url: ValidatedMediaUrl,
    /// Who wrote the content: decides both the request context the surface
    /// runs in and the capabilities the engine grants it. Engines without a
    /// request-context or capability notion (the video player) ignore this.
    pub trust: SurfaceTrust,
    /// Maximum paint rate in frames per second (1–60).
    pub max_fps: u8,
    /// Whether audio starts muted.
    pub muted: bool,
    /// Whether time-based playback restarts from the beginning when it ends
    /// (a `MediaEntry`'s `auto_loop`). Browser surfaces ignore this.
    pub loop_media: bool,
}

impl Default for SurfaceConfig {
    fn default() -> Self {
        Self {
            width: 1024,
            height: 768,
            initial_url: ValidatedMediaUrl::blank(),
            trust: SurfaceTrust::InWorld,
            max_fps: 30,
            muted: false,
            loop_media: false,
        }
    }
}

/// A mouse button, viewer-side vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    /// The primary button.
    Left,
    /// The middle button / wheel click.
    Middle,
    /// The secondary button.
    Right,
}

/// Modifier state accompanying an input event.
#[expect(
    clippy::struct_excessive_bools,
    reason = "a modifier snapshot genuinely is a set of independent key states"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    /// A Shift key is held.
    pub shift: bool,
    /// A Control key is held.
    pub control: bool,
    /// An Alt key is held.
    pub alt: bool,
    /// The primary mouse button is held (during drags).
    pub left_button: bool,
}

/// A portable keyboard event: a Windows virtual-key code plus modifier state
/// (the browser engine's `vk` module maps Bevy key codes onto these). Text
/// input travels separately via [`MediaSurface::insert_text`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyInput {
    /// `true` for key-down, `false` for key-up.
    pub down: bool,
    /// The Windows virtual-key code (used on every platform — CEF's portable
    /// `windows_key_code` convention).
    pub vk: i32,
    /// Modifier state at the time of the event.
    pub modifiers: Modifiers,
}

/// The pointer cursor a page requests while hovering it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorKind {
    /// The default arrow pointer.
    #[default]
    Pointer,
    /// A hand (link) cursor.
    Hand,
    /// An I-beam (text) cursor.
    IBeam,
    /// Any other cursor (resize handles, crosshairs, …).
    Other,
}

/// A read-only view of the newest BGRA frame, valid only inside the
/// [`MediaSurface::with_new_frame`] callback.
#[derive(Debug)]
pub struct FrameView<'buffer> {
    /// Tightly packed BGRA pixel rows, top-down; `width * height * 4` bytes.
    pub bgra: &'buffer [u8],
    /// Frame width in pixels.
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
}

/// Where a time-based playback surface currently is in its lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaybackState {
    /// The pipeline is still starting up (prerolling / connecting).
    #[default]
    Loading,
    /// Playback is stalled while the network buffer refills.
    Buffering,
    /// The media is playing.
    Playing,
    /// The media is paused (user pause, or stopped-at-position).
    Paused,
    /// Playback reached the end of the stream (and the surface does not
    /// loop).
    Ended,
    /// Playback failed; [`SurfaceStatus::load_error`] carries the reason.
    Error,
}

/// A snapshot of a time-based (video / audio) surface's playback position —
/// [`None`] on surfaces without a media clock (a web page).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlaybackStatus {
    /// The playback lifecycle state.
    pub state: PlaybackState,
    /// The current position in seconds from the start of the media.
    pub position_seconds: f64,
    /// The media duration in seconds; [`None`] while unknown, and for
    /// unbounded live streams.
    pub duration_seconds: Option<f64>,
    /// Whether the media supports seeking (a file does; a live radio stream
    /// does not).
    pub seekable: bool,
    /// The fill level of the network buffer in percent while
    /// [`Buffering`](PlaybackState::Buffering), if known.
    pub buffering_percent: Option<u8>,
}

/// A snapshot of a surface's navigation and load state. Cheap to clone; the
/// `generation` counter advances whenever any field changes so callers can
/// skip unchanged snapshots.
#[expect(
    clippy::struct_excessive_bools,
    reason = "a status snapshot mirrors several independent engine flags (loading, history \
              availability, closed); folding them into state enums would misrepresent that \
              they vary independently"
)]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SurfaceStatus {
    /// Monotonic change counter for this snapshot.
    pub generation: u64,
    /// The current page / media URL.
    pub url: String,
    /// The current page title — for streams, the "now playing" title from the
    /// stream's metadata (ICY / media tags), when the stream sends one.
    pub title: String,
    /// Whether a load is in progress.
    pub loading: bool,
    /// Whether the document the surface is at has presented: its first
    /// contentful paint, or for a page with nothing to paint, its network
    /// falling idle. Until then a web engine keeps the previous page on screen
    /// and drops input aimed at the new one, so a click waits for it. Always
    /// `false` on surfaces that never paint a document (video, audio).
    pub presented: bool,
    /// Whether history back-navigation is possible.
    pub can_go_back: bool,
    /// Whether history forward-navigation is possible.
    pub can_go_forward: bool,
    /// Load progress in `[0, 1]`.
    pub progress: f64,
    /// The last load error, if the most recent navigation failed.
    pub load_error: Option<String>,
    /// Whether [`load_error`](Self::load_error) is a generic HTTP-**source**
    /// failure whose real DNS / TCP / TLS / HTTP cause the engine could not
    /// report (GStreamer's `souphttpsrc` hides it). When set, the owner can
    /// probe [`url`](Self::url) itself to recover a precise reason. Always
    /// `false` on browser (web) surfaces.
    pub network_diagnosable: bool,
    /// The cursor the page currently requests.
    pub cursor: CursorKind,
    /// A page the page asked to open in another window (popups are
    /// suppressed; the viewer decides whether to open it elsewhere). Cleared
    /// on read via [`MediaSurface::take_popup_request`].
    pub popup_request: Option<PopupRequest>,
    /// Whether the surface has been fully closed (its engine side is gone and
    /// the surface can be dropped).
    pub closed: bool,
    /// Time-based playback state ([`None`] on web surfaces).
    pub playback: Option<PlaybackStatus>,
}

/// A page's request to open a URL in another window — a `target=` link or a
/// `window.open` — which the engine suppresses and hands to the viewer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopupRequest {
    /// The URL the page asked to open. The page's choice, so remote data: the
    /// viewer validates it before anything navigates to it.
    pub url: String,
    /// The window the page named, so a second link to the same name lands in
    /// the same window — or `None` for a fresh one (no name, or `_blank`).
    pub target: Option<String>,
    /// Whether the user's own click or key in the page asked for it, rather
    /// than the page by itself.
    pub clicked: bool,
}

impl PopupRequest {
    /// A request for `url` in the window the page called `target_frame` —
    /// the engine's raw name, where empty and `_blank` both mean "a new
    /// window" and are folded into `None` — which the user `clicked` for, or
    /// not.
    #[must_use]
    pub fn new(url: String, target_frame: &str, clicked: bool) -> Self {
        let target = (!target_frame.is_empty() && !target_frame.eq_ignore_ascii_case("_blank"))
            .then(|| target_frame.to_owned());
        Self {
            url,
            target,
            clicked,
        }
    }
}

/// One offscreen media surface.
///
/// All methods are cheap fire-and-forget calls into the engine; effects
/// (frames, status changes) materialise during subsequent
/// [`MediaBackend::pump`] calls.
///
/// The input methods and history navigation are meaningful on browser
/// surfaces and no-ops on playback surfaces; the playback methods
/// ([`play`](Self::play) / [`pause`](Self::pause) / [`seek`](Self::seek) /
/// [`set_volume`](Self::set_volume)) are the reverse — the default
/// implementations do nothing so each engine only implements its half.
pub trait MediaSurface {
    /// Navigates the surface to `url` (see [`ValidatedMediaUrl`] — a surface
    /// is never handed an unfiltered scheme).
    fn navigate(&self, url: &ValidatedMediaUrl);
    /// Reloads the current page (bypassing the cache). On a playback surface:
    /// restarts the media from the beginning.
    fn reload(&self);
    /// Stops an in-progress load. On a playback surface: stops playback
    /// (pausing at the current position).
    fn stop(&self);
    /// Navigates one step back in history.
    fn go_back(&self);
    /// Navigates one step forward in history.
    fn go_forward(&self);
    /// Resizes the surface to `width` × `height` pixels (each clamped to at
    /// least 1). Playback surfaces keep the media's own frame size and may
    /// ignore this.
    fn resize(&self, width: u32, height: u32);
    /// Grants or removes keyboard focus.
    fn set_focus(&self, focused: bool);
    /// Moves the pointer to surface-local pixel coordinates.
    fn mouse_move(&self, x: i32, y: i32, modifiers: Modifiers);
    /// Tells the page the pointer left the surface.
    fn mouse_leave(&self);
    /// Presses or releases a mouse button at surface-local coordinates.
    /// `click_count` is 1 for single clicks, 2 for double clicks.
    fn mouse_button(
        &self,
        x: i32,
        y: i32,
        button: MouseButton,
        down: bool,
        click_count: u8,
        modifiers: Modifiers,
    );
    /// Scrolls at surface-local coordinates by pixel deltas.
    fn mouse_wheel(&self, x: i32, y: i32, delta_x: i32, delta_y: i32);
    /// Sends a portable key event (see [`KeyInput`]).
    fn key(&self, input: KeyInput);
    /// Inserts committed text (from the platform's text/IME pipeline) as
    /// character input.
    fn insert_text(&self, text: &str);
    /// Shows `text` as the platform IME's in-progress composition (its
    /// *preedit*), replacing any earlier one, with the caret or selection at
    /// `cursor` — UTF-8 byte offsets into `text`, as the windowing layer
    /// reports them. An empty `text` is the same as [`ime_cancel`].
    ///
    /// The default does nothing, which is right for a surface with nothing to
    /// type into (a video): the composition is only shown by an engine that can
    /// draw it inline.
    ///
    /// [`ime_cancel`]: Self::ime_cancel
    fn ime_set_composition(&self, _text: &str, _cursor: Option<(usize, usize)>) {}
    /// Commits `text` from the platform IME, ending any composition. The
    /// default types it as plain character input ([`insert_text`]).
    ///
    /// [`insert_text`]: Self::insert_text
    fn ime_commit(&self, text: &str) {
        self.insert_text(text);
    }
    /// Drops the in-progress IME composition without committing it.
    fn ime_cancel(&self) {}
    /// Sets the maximum paint rate in frames per second (1–60) — the
    /// interest-throttle knob.
    fn set_max_fps(&self, fps: u8);
    /// Mutes or unmutes the surface's audio.
    fn set_muted(&self, muted: bool);
    /// Whether the surface's audio is muted.
    fn muted(&self) -> bool;
    /// Routes this surface's audio into `sink` (one input of the viewer's shared
    /// mixer) instead of the engine's own audio device, so media-on-a-prim audio
    /// becomes positional and every source shares one device and one set of
    /// buses. The default is a no-op for surfaces with no separable audio path.
    ///
    /// Once a sink is attached, [`set_muted`](Self::set_muted) drives the sink's
    /// mute rather than the engine's device mute, so the surface delivers
    /// full-level PCM into the mixer and the mixer owns the volume.
    fn set_audio_sink(&self, sink: Arc<dyn AudioSink>) {
        let _unused = sink;
    }
    /// Starts / resumes time-based playback (no-op on web surfaces).
    fn play(&self) {}
    /// Pauses time-based playback at the current position (no-op on web
    /// surfaces).
    fn pause(&self) {}
    /// Seeks time-based playback to `seconds` from the start (no-op on web
    /// surfaces and unseekable streams).
    fn seek(&self, seconds: f64) {
        let _unused = seconds;
    }
    /// Sets the playback volume in `[0, 1]` (no-op on web surfaces, whose
    /// audio control is [`set_muted`](Self::set_muted) only for now).
    fn set_volume(&self, volume: f64) {
        let _unused = volume;
    }
    /// Invokes `consumer` with the newest frame if its generation is newer
    /// than `*seen_generation`, then updates `*seen_generation`. Returns
    /// `true` if the consumer ran.
    fn with_new_frame(
        &self,
        seen_generation: &mut u64,
        consumer: &mut dyn FnMut(FrameView<'_>),
    ) -> bool;
    /// Returns the current status snapshot (see [`SurfaceStatus`]).
    fn status(&self) -> SurfaceStatus;
    /// Takes (and clears) a pending popup-open request, if any.
    fn take_popup_request(&self) -> Option<PopupRequest>;
    /// Asks the engine to close the surface. The surface reports
    /// [`SurfaceStatus::closed`] once tear-down completed (which may require
    /// further [`MediaBackend::pump`] calls).
    fn request_close(&self);
}

/// A cookie to inject into the engine's **shared** (trusted-UI) request
/// context, so the embedded browser surfaces that use it open already
/// authenticated.
///
/// Only the shared context is ever targeted — never the isolated per-in-world
/// contexts a hostile media prim runs in, which must not see the grid session.
/// This carries the grid's web-session cookie minted from the login response's
/// OpenID handshake (`viewer-web-openid-auth`).
#[derive(Debug, Clone)]
pub struct SharedCookie {
    /// The URL the cookie is being set for. CEF requires this to match
    /// [`domain`](Self::domain) (its host), so both come from the OpenID host.
    pub url: String,
    /// The cookie name (the part before the first `=` of the `Set-Cookie`).
    pub name: String,
    /// The cookie value (up to the first `;` of the `Set-Cookie`).
    pub value: String,
    /// The host the cookie is scoped to (the OpenID endpoint's host).
    pub domain: String,
    /// The cookie path (`/` for the grid session cookie).
    pub path: String,
    /// Whether the cookie is `Secure` (HTTPS only).
    pub secure: bool,
    /// Whether the cookie is `HttpOnly` (not exposed to page scripts).
    pub http_only: bool,
}

/// A media engine: owns its global runtime, creates surfaces, and pumps the
/// engine's per-frame work.
pub trait MediaBackend {
    /// Creates a new offscreen surface.
    ///
    /// # Errors
    /// Returns [`MediaError::SurfaceCreation`] if the engine could not create
    /// the surface.
    fn create_surface(
        &mut self,
        config: &SurfaceConfig,
    ) -> Result<Box<dyn MediaSurface>, MediaError>;
    /// Performs one iteration of engine work. Call once per frame on the
    /// thread that initialised the backend; all surface callbacks (paints,
    /// status updates) fire inside this call.
    fn pump(&mut self);
    /// The number of live (not yet fully closed) surfaces.
    fn live_surfaces(&self) -> usize;
    /// Shuts the engine down: closes remaining surfaces, pumps until they
    /// are gone (bounded), and tears down the global runtime. Idempotent.
    fn shutdown(&mut self);
    /// Injects `cookie` into the engine's **shared** (trusted-UI) request
    /// context, so browser surfaces created with [`SurfaceTrust::Viewer`] see
    /// it. The isolated in-world contexts are never touched. Must be called on
    /// the engine's pump thread.
    ///
    /// The default is a no-op returning `Ok(())` for engines with no
    /// cookie/request-context notion (the video player).
    ///
    /// # Errors
    /// Returns [`MediaError::Cookie`] if the shared context's cookie store is
    /// unavailable or rejects the cookie.
    fn set_shared_cookie(&mut self, _cookie: &SharedCookie) -> Result<(), MediaError> {
        Ok(())
    }
    /// Clears every cookie in the engine's **shared** (trusted-UI) request
    /// context, so a logged-out / switched avatar's web session does not
    /// persist. The isolated in-world contexts are never touched. Must be
    /// called on the engine's pump thread.
    ///
    /// The default is a no-op returning `Ok(())`.
    ///
    /// # Errors
    /// Returns [`MediaError::Cookie`] if the shared context's cookie store is
    /// unavailable.
    fn clear_shared_cookies(&mut self) -> Result<(), MediaError> {
        Ok(())
    }
}

/// Which engine a media URL belongs to — the reference viewer's
/// `mime_types.xml` dispatch ("web" widgets vs the "movie" media plugin).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    /// A web page: render through the browser engine.
    Web,
    /// A video (or video-capable container / streaming manifest): render
    /// through the playback engine.
    Video,
    /// An audio stream / file: play through the playback engine (the surface
    /// shows no frames).
    Audio,
}

/// Video container / manifest file extensions dispatched to the playback
/// engine (Firestorm's `mime_types.xml` `video/*` rows, plus the adaptive
/// manifests).
const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mov", "qt", "webm", "mkv", "avi", "ogv", "mpg", "mpeg", "m2v", "ts", "m2ts",
    "3gp", "3g2", "wmv", "flv", "m3u8", "mpd",
];

/// Audio file / playlist extensions dispatched to the playback engine
/// (Firestorm's `mime_types.xml` `audio/*` rows).
const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "aac", "m4a", "oga", "ogg", "opus", "wav", "flac", "wma", "aif", "aiff", "pls", "m3u",
];

/// URL schemes that are always streaming media, whatever the path looks like.
const STREAM_SCHEMES: &[&str] = &["rtsp", "rtsps", "rtmp", "rtmps", "mms"];

/// Every scheme a media surface may be pointed at: the web transports plus the
/// streaming ones [`classify_url`] dispatches to the playback engine.
///
/// Deliberately a short list of *network* transports. `file://` and `data:`
/// are the ones this keeps out — GStreamer's `uridecodebin` opens a `file://`
/// URI happily and CEF renders both, so without the filter a land or object
/// owner could make another avatar's viewer open a local file on a prim face.
/// `javascript:`, `chrome://` and `about:` are refused for the same reason:
/// nothing on the grid has any business naming them.
///
/// The streaming half is spelled out rather than concatenated (slice
/// concatenation is not `const`); the `stream_schemes_are_all_allowed` test
/// pins the two lists together.
pub const MEDIA_URL_SCHEMES: &[&str] = &["http", "https", "rtsp", "rtsps", "rtmp", "rtmps", "mms"];

/// Which engine `url` should be handed to.
///
/// The reference viewer resolves the *served* MIME type with an HTTP probe
/// and dispatches through `mime_types.xml`; this classifier is the
/// deliberate simplification of that — dispatch by URL scheme and path
/// extension, with everything unrecognised going to the browser (which is
/// also the reference's default for unknown types). A media file served
/// under an extension-less URL therefore lands in the browser; revisit with
/// a content-type probe if that turns out to matter in practice.
#[must_use]
pub fn classify_url(url: &ValidatedMediaUrl) -> MediaKind {
    let scheme = url.scheme().to_ascii_lowercase();
    if STREAM_SCHEMES.contains(&scheme.as_str()) {
        return MediaKind::Video;
    }
    let path = url.path();
    let extension = path
        .rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_stem, extension)| extension.to_ascii_lowercase());
    match extension {
        Some(extension) if VIDEO_EXTENSIONS.contains(&extension.as_str()) => MediaKind::Video,
        Some(extension) if AUDIO_EXTENSIONS.contains(&extension.as_str()) => MediaKind::Audio,
        _other => MediaKind::Web,
    }
}

/// The MIME type a parcel declares when its media is switched off — the
/// reference's `LLMIMETypes::getDefaultMimeType()`, which it never plays.
pub const NO_MEDIA_MIME_TYPE: &str = "none/none";

/// What a **declared** MIME type says about the engine — a parcel's media type
/// (`ParcelMediaUpdate` / the `MediaData` block of `ParcelProperties`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MimeDispatch {
    /// `none/none`: the media is off and must never play.
    Never,
    /// A type `mime_types.xml` names a plugin for: use that engine.
    Kind(MediaKind),
    /// Empty, or a type the table does not know: the reference probes the
    /// served type; [`classify_media`] falls back to [`classify_url`].
    Unknown,
}

/// Which engine a declared MIME type `mime` dispatches to, after the
/// reference's `mime_types.xml`: `video/*`, `audio/*`, `application/ogg` and
/// `application/octet-stream` play on the playback engine (GStreamer); `text/*`,
/// `image/*` and the document types render in the browser. The legacy default
/// `video/vnd.secondlife.qt.legacy` is a `video/*` type and goes to the
/// playback engine, as it does there. Case and parameters (`; charset=…`) are
/// ignored.
#[must_use]
pub fn classify_mime(mime: &str) -> MimeDispatch {
    let essence = mime
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if essence.is_empty() {
        return MimeDispatch::Unknown;
    }
    if essence == NO_MEDIA_MIME_TYPE {
        return MimeDispatch::Never;
    }
    let Some((family, subtype)) = essence.split_once('/') else {
        return MimeDispatch::Unknown;
    };
    match (family, subtype) {
        ("video", _) | ("application", "ogg" | "octet-stream") => {
            MimeDispatch::Kind(MediaKind::Video)
        }
        ("audio", _) => MimeDispatch::Kind(MediaKind::Audio),
        ("text" | "image", _)
        | (
            "application",
            "xhtml+xml" | "javascript" | "pdf" | "postscript" | "rtf" | "smil" | "x-director",
        ) => MimeDispatch::Kind(MediaKind::Web),
        _other => MimeDispatch::Unknown,
    }
}

/// Which engine media of declared type `mime` at `url` plays on, `None` for a
/// `none/none` type — the reference's `navigateInternal`: a declared type the
/// table knows wins (so a server that serves a bogus type cannot override the
/// owner's choice), and anything else falls back to the URL ([`classify_url`]),
/// where the reference would probe the served type.
#[must_use]
pub fn classify_media(mime: &str, url: &ValidatedMediaUrl) -> Option<MediaKind> {
    match classify_mime(mime) {
        MimeDispatch::Never => None,
        MimeDispatch::Kind(kind) => Some(kind),
        MimeDispatch::Unknown => Some(classify_url(url)),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{
        MEDIA_URL_SCHEMES, MediaKind, MediaUrlError, MimeDispatch, STREAM_SCHEMES,
        ValidatedMediaUrl, classify_media, classify_mime, classify_url,
    };

    #[test]
    fn declared_mime_types_pick_the_engine() {
        assert_eq!(classify_mime("none/none"), MimeDispatch::Never);
        assert_eq!(classify_mime("None/None"), MimeDispatch::Never);
        assert_eq!(
            classify_mime("video/vnd.secondlife.qt.legacy"),
            MimeDispatch::Kind(MediaKind::Video)
        );
        assert_eq!(
            classify_mime("video/mp4"),
            MimeDispatch::Kind(MediaKind::Video)
        );
        assert_eq!(
            classify_mime("application/ogg"),
            MimeDispatch::Kind(MediaKind::Video)
        );
        assert_eq!(
            classify_mime("audio/mpeg"),
            MimeDispatch::Kind(MediaKind::Audio)
        );
        assert_eq!(
            classify_mime("text/html; charset=utf-8"),
            MimeDispatch::Kind(MediaKind::Web)
        );
        assert_eq!(
            classify_mime("image/png"),
            MimeDispatch::Kind(MediaKind::Web)
        );
        assert_eq!(classify_mime(""), MimeDispatch::Unknown);
        assert_eq!(classify_mime("  "), MimeDispatch::Unknown);
        assert_eq!(classify_mime("model/gltf"), MimeDispatch::Unknown);
        assert_eq!(classify_mime("nonsense"), MimeDispatch::Unknown);
    }

    #[test]
    fn a_known_type_beats_the_url_and_an_unknown_one_falls_back() -> Result<(), String> {
        let page =
            ValidatedMediaUrl::parse("https://example.com/").map_err(|error| error.to_string())?;
        let clip = ValidatedMediaUrl::parse("https://example.com/clip.mp4")
            .map_err(|error| error.to_string())?;
        // The owner's declared type wins over what the URL looks like.
        assert_eq!(classify_media("video/mp4", &page), Some(MediaKind::Video));
        assert_eq!(classify_media("text/html", &clip), Some(MediaKind::Web));
        // An empty type is the URL's call.
        assert_eq!(classify_media("", &clip), Some(MediaKind::Video));
        assert_eq!(classify_media("", &page), Some(MediaKind::Web));
        // Switched-off media never plays.
        assert_eq!(classify_media("none/none", &clip), None);
        Ok(())
    }

    /// The [`MediaKind`] for a literal URL the allowlist accepts.
    fn kind(text: &str) -> Result<MediaKind, String> {
        let url = ValidatedMediaUrl::parse(text)
            .map_err(|error| format!("test url {text} rejected: {error}"))?;
        Ok(classify_url(&url))
    }

    /// Assert the allowlist refuses `text`, reporting what happened instead.
    fn rejected(text: &str) -> Result<(), String> {
        match ValidatedMediaUrl::parse(text) {
            Err(_refused) => Ok(()),
            Ok(accepted) => Err(format!("{text} was accepted as {accepted}")),
        }
    }

    #[test]
    fn video_extensions_dispatch_to_video() -> Result<(), String> {
        assert_eq!(kind("https://a.example/clip.mp4")?, MediaKind::Video);
        assert_eq!(kind("http://a.example/Movie.WebM")?, MediaKind::Video);
        assert_eq!(
            kind("https://cdn.example/live/master.m3u8?token=x")?,
            MediaKind::Video
        );
        assert_eq!(kind("https://a.example/v.ogv")?, MediaKind::Video);
        Ok(())
    }

    #[test]
    fn audio_extensions_dispatch_to_audio() -> Result<(), String> {
        assert_eq!(kind("https://a.example/song.mp3")?, MediaKind::Audio);
        assert_eq!(kind("http://radio.example/stream.pls")?, MediaKind::Audio);
        assert_eq!(kind("https://a.example/track.flac")?, MediaKind::Audio);
        Ok(())
    }

    #[test]
    fn stream_schemes_dispatch_to_video() -> Result<(), String> {
        assert_eq!(kind("rtsp://cam.example/feed")?, MediaKind::Video);
        assert_eq!(kind("rtmp://live.example/app/key")?, MediaKind::Video);
        Ok(())
    }

    #[test]
    fn everything_else_is_web() -> Result<(), String> {
        assert_eq!(kind("https://example.com/")?, MediaKind::Web);
        assert_eq!(kind("https://example.com/page.html")?, MediaKind::Web);
        // Extension-less media URLs (a Shoutcast mount, say) land in the
        // browser — the documented simplification.
        assert_eq!(kind("http://radio.example:8000/stream")?, MediaKind::Web);
        // A dot in a directory, not the file name, is not an extension.
        assert_eq!(kind("https://a.example/v1.2/index")?, MediaKind::Web);
        Ok(())
    }

    /// The schemes a land or object owner must not be able to name. Before the
    /// allowlist each of these reached CEF (which renders `file://`, `data:`
    /// and `javascript:`) or GStreamer's `uridecodebin` (which opens
    /// `file://`) as an ordinary "web" URL.
    #[test]
    fn disallowed_schemes_are_rejected() -> Result<(), String> {
        for text in [
            "file:///etc/passwd",
            "file://localhost/home/user/.ssh/id_ed25519",
            "data:text/html,<script>alert(1)</script>",
            "javascript:alert(document.cookie)",
            "about:blank",
            "about:config",
            "chrome://settings",
            "chrome-devtools://devtools/bundled/inspector.html",
            "blob:https://a.example/2b7d",
            "ftp://a.example/movie.mp4",
        ] {
            match ValidatedMediaUrl::parse(text) {
                Err(MediaUrlError::SchemeNotAllowed { .. }) => {}
                Err(other) => return Err(format!("{text} rejected for the wrong reason: {other}")),
                Ok(accepted) => return Err(format!("{text} was accepted as {accepted}")),
            }
        }
        Ok(())
    }

    /// Case does not smuggle a scheme past the allowlist: the URL parser
    /// lower-cases the scheme, and the check lower-cases again rather than
    /// trusting that.
    #[test]
    fn scheme_matching_is_case_folded() -> Result<(), String> {
        rejected("FILE:///etc/passwd")?;
        rejected("JavaScript:alert(1)")?;
        assert_eq!(kind("HTTPS://a.example/page.html")?, MediaKind::Web);
        Ok(())
    }

    /// Text that is not a URL at all is refused as malformed, not silently
    /// turned into a relative load.
    #[test]
    fn non_urls_are_rejected() -> Result<(), String> {
        for text in ["not a url", "", "//a.example/clip.mp4"] {
            match ValidatedMediaUrl::parse(text) {
                Err(MediaUrlError::Malformed(_error)) => {}
                Err(other) => {
                    return Err(format!("{text:?} rejected for the wrong reason: {other}"));
                }
                Ok(accepted) => return Err(format!("{text:?} was accepted as {accepted}")),
            }
        }
        Ok(())
    }

    /// Every streaming scheme the classifier dispatches to the video engine is
    /// one the allowlist admits — otherwise that dispatch arm is dead code.
    #[test]
    fn stream_schemes_are_all_allowed() -> Result<(), String> {
        for scheme in STREAM_SCHEMES {
            if !MEDIA_URL_SCHEMES.contains(scheme) {
                return Err(format!("streaming scheme {scheme} is not in the allowlist"));
            }
        }
        Ok(())
    }

    /// The empty page is reachable only through its own constructor, and it
    /// classifies as a web page (the browser engine owns it).
    #[test]
    fn blank_is_its_own_door() -> Result<(), String> {
        let blank = ValidatedMediaUrl::blank();
        assert_eq!(blank.as_str(), "about:blank");
        assert_eq!(classify_url(&blank), MediaKind::Web);
        rejected(blank.as_str())
    }
}
