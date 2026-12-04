//! UI sound effects (`viewer-ui-sound-effects`): the viewer's own 2-D feedback
//! sounds — the typing chirp, money paid / received, teleport, the snapshot
//! shutter — played on the mixer's [`Bus::Ui`] with no position and no
//! attenuation, the non-spatial half of sound.
//!
//! The reference viewer models each feedback sound as an overridable asset UUID
//! (`UISnd*`) with a per-sound enable toggle (`PlayModeUISnd*`) under a shared
//! volume category. This mirrors that: [`UiSound`] enumerates the sounds, each
//! with its reference default asset id and default-enabled state; a persisted
//! `<key>_asset` (UUID string) and `<key>_enabled` (bool) settings pair lets a
//! user re-point or silence any one; and they all share the **UI** volume bus the
//! volume panel already exposes (so there is no parallel notion of "UI sound
//! volume").
//!
//! Any surface raises a sound by writing a [`PlayUiSound`] message — it never
//! reaches into the audio engine. The clips are fetched and decoded once through
//! the shared `SoundCache` (over the region's
//! `ViewerAsset` capability, so a grid that lacks a given asset simply plays
//! nothing) and prefetched at login so a trigger is not late.
//!
//! # Overriding a sound: user, then skin, then default
//!
//! Each sound resolves in priority order (see `resolve`): an explicit **user**
//! setting (a non-blank `<key>_asset` UUID) wins; otherwise a **skin/theme** may
//! override it through a `-sk-uisnd-<key>` CSS property — a `url("file.ogg")`
//! bundled with the skin (loaded as a Bevy [`AudioSource`] and decoded through
//! *our* pipeline onto the UI bus, not `bevy_audio`) or a `"uuid"` grid asset;
//! otherwise the reference **default** UUID. The CSS side ([`SkinUiSounds`]) is
//! `bevy_flair`, registered from the skin plugin.
//!
//! Wired emitters today: the **typing** chirp (closing the gap `typing.rs`
//! recorded — P31.9 shipped the animation without the sound), **money up /
//! down** on a balance change, **teleport out** at a teleport's start, and the
//! **snapshot** shutter. The remaining catalogue entries (click, alert, chat /
//! IM chimes, window open / close, offers) are registered and playable through
//! [`PlayUiSound`] for the surfaces that will raise them — the gesture runtime's
//! sound steps ([[viewer-gesture-runtime]]) being the next planned caller — but
//! are intentionally not auto-emitted yet, to avoid a chime on every widget
//! interaction before there is a preferences surface to tune them.

use std::any::TypeId;
use std::collections::{HashMap, HashSet};

use bevy::asset::ParseAssetPathError;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy_flair::parser::{CssError, Parser, ReflectParseCss, parse_property_value_with};
use bevy_flair::prelude::*;
use bevy_flair::style::placeholder::{
    AssetPathPlaceholder, Placeholder, ReflectPlaceholder, ResolvePlaceholderContext,
};
use sl_audio::{AudioMixer as _, Bus, ClipParams, DecodedClip, Importance, Mixer, decode_clip};
use sl_client_bevy::{AssetKey, Uuid};
use sl_settings::SettingValue;

use sl_viewer_platform::sound_cache::SoundCache;
use sl_viewer_settings::ViewerSettings;
use sl_viewer_ui_core::ui::UiRoot;

/// The persisted-settings section the UI-sound overrides live under
/// (`[audio.ui_sounds]`), kept distinct from the bus levels (`[audio.bus]`) and
/// the parcel stream (`[audio]`).
const UI_SOUND_SECTION: &[&str] = &["audio", "ui_sounds"];

/// One of the viewer's own feedback sounds. Each maps to a reference `UISnd*`
/// asset and a `PlayModeUISnd*` enable toggle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UiSound {
    /// A generic button click (`UISndClick`).
    Click,
    /// The typing chirp played while entering local chat (`UISndTyping`).
    Typing,
    /// A generic alert / notification (`UISndAlert`).
    Alert,
    /// An invalid operation / rejected input (`UISndInvalidOp`).
    InvalidOp,
    /// Money received — a credit (`UISndMoneyChangeUp`).
    MoneyUp,
    /// Money paid — a debit (`UISndMoneyChangeDown`).
    MoneyDown,
    /// Teleport initiated (`UISndTeleportOut`).
    TeleportOut,
    /// The snapshot shutter (`UISndSnapshot`).
    Snapshot,
    /// A window / floater opening (`UISndWindowOpen`).
    WindowOpen,
    /// A window / floater closing (`UISndWindowClose`).
    WindowClose,
    /// A new incoming IM session (`UISndNewIncomingIMSession`).
    IncomingIm,
    /// A nearby-chat message arrived (`UISndNearbyChat`).
    NearbyChat,
    /// An inventory offer arrived (`UISndInventoryOffer`).
    InventoryOffer,
    /// A teleport offer arrived (`UISndTeleportOffer`).
    TeleportOffer,
    /// A radar enter / leave / age alert (the reference's seven
    /// `UISndRadar*` settings, which all default to the same asset).
    RadarAlert,
}

impl UiSound {
    /// Every UI sound, for registering settings and prefetching clips.
    const ALL: [Self; 15] = [
        Self::Click,
        Self::Typing,
        Self::Alert,
        Self::InvalidOp,
        Self::MoneyUp,
        Self::MoneyDown,
        Self::TeleportOut,
        Self::Snapshot,
        Self::WindowOpen,
        Self::WindowClose,
        Self::IncomingIm,
        Self::NearbyChat,
        Self::InventoryOffer,
        Self::TeleportOffer,
        Self::RadarAlert,
    ];

    /// A short stable identifier used for the setting keys and logs.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Click => "click",
            Self::Typing => "typing",
            Self::Alert => "alert",
            Self::InvalidOp => "invalid_op",
            Self::MoneyUp => "money_up",
            Self::MoneyDown => "money_down",
            Self::TeleportOut => "teleport_out",
            Self::Snapshot => "snapshot",
            Self::WindowOpen => "window_open",
            Self::WindowClose => "window_close",
            Self::IncomingIm => "incoming_im",
            Self::NearbyChat => "nearby_chat",
            Self::InventoryOffer => "inventory_offer",
            Self::TeleportOffer => "teleport_offer",
            Self::RadarAlert => "radar_alert",
        }
    }

    /// The reference viewer's default asset UUID for this sound (its `UISnd*`
    /// settings default). These are the built-in SL UI sound assets, fetched over
    /// `ViewerAsset` like any other asset — no viewer ships them — so the ids are
    /// shared with the grid side ([`sl_client_bevy::BUILTIN_UI_SOUNDS`]) rather than
    /// spelled out again here: a fake grid answers exactly the set this catalogue
    /// can ask for.
    const fn default_asset(self) -> Uuid {
        match self {
            Self::Click => sl_client_bevy::UI_SOUND_CLICK,
            Self::Typing => sl_client_bevy::UI_SOUND_TYPING,
            Self::Alert => sl_client_bevy::UI_SOUND_ALERT,
            Self::InvalidOp => sl_client_bevy::UI_SOUND_INVALID_OP,
            Self::MoneyUp => sl_client_bevy::UI_SOUND_MONEY_UP,
            Self::MoneyDown => sl_client_bevy::UI_SOUND_MONEY_DOWN,
            Self::TeleportOut => sl_client_bevy::UI_SOUND_TELEPORT_OUT,
            Self::Snapshot => sl_client_bevy::UI_SOUND_SNAPSHOT,
            Self::WindowOpen => sl_client_bevy::UI_SOUND_WINDOW_OPEN,
            Self::WindowClose => sl_client_bevy::UI_SOUND_WINDOW_CLOSE,
            Self::IncomingIm | Self::InventoryOffer | Self::TeleportOffer => {
                sl_client_bevy::UI_SOUND_IM_OR_OFFER
            }
            Self::NearbyChat | Self::RadarAlert => sl_client_bevy::UI_SOUND_NEARBY_CHAT,
        }
    }

    /// Whether this sound plays by default. The auto-emitted feedback sounds are
    /// on; the rest are registered but default-off until a surface raises them.
    /// The radar alert is on because its alerts already have their own opt-in
    /// report settings (enabling an alert should be audible, as the reference's
    /// `PlayModeUISndRadar*` defaults are).
    const fn default_enabled(self) -> bool {
        matches!(
            self,
            Self::Typing
                | Self::MoneyUp
                | Self::MoneyDown
                | Self::TeleportOut
                | Self::Snapshot
                | Self::RadarAlert
        )
    }

    /// The setting key for this sound's overridable asset UUID.
    fn asset_key(self) -> String {
        format!("{}_asset", self.key())
    }

    /// The setting key for this sound's enable toggle.
    fn enabled_key(self) -> String {
        format!("{}_enabled", self.key())
    }
}

/// Raise a UI feedback sound. Any surface writes this; the driver resolves the
/// asset, honours the per-sound enable toggle, and plays it on the UI bus.
#[derive(Message, Debug, Clone, Copy)]
pub struct PlayUiSound(pub UiSound);

/// Register every UI sound's persisted enable toggle and overridable asset UUID.
/// Called from `ViewerSettings::load`.
pub fn register_settings(settings: &mut ViewerSettings) {
    for sound in UiSound::ALL {
        settings.register_in(
            UI_SOUND_SECTION,
            &sound.enabled_key(),
            SettingValue::Bool(sound.default_enabled()),
            "setting-desc-ui-sound-enabled",
        );
        // Empty by default so the resolution order can tell "user has not
        // overridden this" (fall through to a skin override, then the reference
        // default) from an explicit user UUID.
        settings.register_in(
            UI_SOUND_SECTION,
            &sound.asset_key(),
            SettingValue::String(String::new()),
            "setting-desc-ui-sound-asset",
        );
    }
}

/// Where a UI sound's clip comes from once resolved: a grid asset fetched by the
/// [`SoundCache`], or a skin-bundled file loaded as a Bevy [`AudioSource`] and
/// decoded through the same pipeline (its clip cached in [`SkinSoundClips`]).
enum ResolvedUiSound {
    /// A grid asset (the reference default, a user override, or a skin's UUID).
    Grid(AssetKey),
    /// A skin-bundled audio file, keyed by its loaded-asset id.
    Skin(AssetId<AudioSource>),
}

/// Resolve a UI sound to its clip source, in priority order: an explicit user
/// setting (a non-blank, valid UUID) wins; then a skin/theme override
/// ([`SkinUiSounds`], `url()` file or UUID); then the reference default UUID.
fn resolve(
    settings: &ViewerSettings,
    skin: Option<&SkinUiSounds>,
    sound: UiSound,
) -> Option<ResolvedUiSound> {
    // 1. Explicit user override.
    if let Ok(raw) = settings.store().get_str(&sound.asset_key())
        && !raw.is_empty()
        && let Ok(uuid) = Uuid::parse_str(raw)
        && !uuid.is_nil()
    {
        return Some(ResolvedUiSound::Grid(AssetKey::from(uuid)));
    }
    // 2. Skin / theme override.
    if let Some(skin) = skin {
        match skin.get(sound) {
            SkinUiSound::Grid(bits) => {
                let uuid = Uuid::from_u128(*bits);
                if !uuid.is_nil() {
                    return Some(ResolvedUiSound::Grid(AssetKey::from(uuid)));
                }
            }
            SkinUiSound::File(handle) => return Some(ResolvedUiSound::Skin(handle.id())),
            SkinUiSound::Unset => {}
        }
    }
    // 3. Reference default.
    let uuid = sound.default_asset();
    (!uuid.is_nil()).then(|| ResolvedUiSound::Grid(AssetKey::from(uuid)))
}

/// The active skin's UI-sound overrides: the [`SkinUiSounds`] bevy_flair writes
/// onto the styled `:root` node, which is the entity the [`UiRoot`] resource
/// names.
///
/// Looked up through the resource rather than a `With<UiRoot>` filter, because
/// `UiRoot` is a resource and in Bevy 0.20 a resource lives on an entity of its
/// own: `With<UiRoot>` matches *that* entity, which never carries the skin's
/// properties, so every skin override used to be silently ignored.
#[derive(SystemParam, Debug)]
pub struct RootSkinUiSounds<'w, 's> {
    /// The resource naming the styled root node; absent before the UI scaffold
    /// has spawned it (and in a headless app with no UI at all).
    root: Option<Res<'w, UiRoot>>,
    /// Every entity's skin overrides; only the root's is read.
    skins: Query<'w, 's, &'static SkinUiSounds>,
}

impl RootSkinUiSounds<'_, '_> {
    /// The root node's skin overrides, or `None` when there is no UI root yet or
    /// the active skin sets no `-sk-uisnd-*` property (bevy_flair inserts the
    /// component only once a rule sets one of its fields).
    fn get(&self) -> Option<&SkinUiSounds> {
        let root = self.root.as_deref()?;
        self.skins.get(root.0).ok()
    }
}

/// Whether a UI sound is enabled (its persisted toggle, defaulting to the
/// sound's built-in default).
fn is_enabled(settings: &ViewerSettings, sound: UiSound) -> bool {
    settings
        .store()
        .get_bool(&sound.enabled_key())
        .unwrap_or_else(|_| sound.default_enabled())
}

/// Prefetch every enabled UI sound's clip once, after login, so a trigger is not
/// late. The [`SoundCache`] parks requests until the `ViewerAsset` capability and
/// the device sample rate are known and retries them, so this only needs to run
/// once the account settings (which may override an asset) have loaded.
pub fn prefetch_ui_sounds(
    settings: Option<Res<ViewerSettings>>,
    skin: RootSkinUiSounds,
    mut cache: ResMut<SoundCache>,
    mut done: Local<bool>,
) {
    if *done {
        return;
    }
    let Some(settings) = settings else {
        return;
    };
    if !settings.account_loaded() {
        return;
    }
    let skin = skin.get();
    for sound in UiSound::ALL {
        // Only grid assets are prefetched here; skin-bundled files are decoded by
        // `decode_skin_sounds` once Bevy has loaded them.
        if is_enabled(&settings, sound)
            && let Some(ResolvedUiSound::Grid(asset)) = resolve(&settings, skin, sound)
        {
            cache.request(asset);
        }
    }
    *done = true;
}

/// Decode each skin-bundled UI sound (a `url()` in the active skin) once Bevy has
/// loaded its [`AudioSource`], caching the decoded clip in [`SkinSoundClips`] so
/// the driver can play it through the mixer like any other clip.
pub fn decode_skin_sounds(
    skin: RootSkinUiSounds,
    audio_assets: Res<Assets<AudioSource>>,
    cache: Res<SoundCache>,
    mut clips: ResMut<SkinSoundClips>,
) {
    let Some(skin) = skin.get() else {
        return;
    };
    let Some(rate) = cache.device_sample_rate() else {
        return;
    };
    for sound in UiSound::ALL {
        let SkinUiSound::File(handle) = skin.get(sound) else {
            continue;
        };
        let id = handle.id();
        if clips.clips.contains_key(&id) || clips.unavailable.contains(&id) {
            continue;
        }
        let Some(source) = audio_assets.get(handle) else {
            continue; // not loaded yet
        };
        match decode_clip(source.bytes.to_vec(), rate) {
            Ok(clip) => {
                let _previous = clips.clips.insert(id, clip);
            }
            Err(error) => {
                warn!("decoding skin UI sound {id:?}: {error}");
                let _inserted = clips.unavailable.insert(id);
            }
        }
    }
}

/// Play each raised UI sound: honour its enable toggle, resolve its source
/// (user / skin / default), and trigger it on the UI bus once the clip is ready
/// (a not-yet-fetched grid clip is requested and the trigger dropped — prefetch
/// makes this rare).
pub fn drive_ui_sounds(
    mut events: MessageReader<PlayUiSound>,
    settings: Option<Res<ViewerSettings>>,
    skin: RootSkinUiSounds,
    skin_clips: Res<SkinSoundClips>,
    mut cache: ResMut<SoundCache>,
    mixer: Option<NonSendMut<Mixer>>,
) {
    let (Some(settings), Some(mut mixer)) = (settings, mixer) else {
        events.clear();
        return;
    };
    let skin = skin.get();
    let params = ClipParams {
        bus: Bus::Ui,
        gain: 1.0,
        importance: Importance::Ui,
        looped: false,
    };
    for PlayUiSound(sound) in events.read() {
        if !is_enabled(&settings, *sound) {
            continue;
        }
        match resolve(&settings, skin, *sound) {
            Some(ResolvedUiSound::Grid(asset)) => match cache.clip(asset) {
                Some(clip) => {
                    let _voice = mixer.play_clip(clip, params);
                }
                // Not fetched yet (played before prefetch completed): request it
                // so a repeat plays, and drop this one.
                None => cache.request(asset),
            },
            Some(ResolvedUiSound::Skin(id)) => {
                if let Some(clip) = skin_clips.clips.get(&id) {
                    let _voice = mixer.play_clip(clip, params);
                }
            }
            None => {}
        }
    }
}

// ---------------------------------------------------------------------------
// A grid sound asset, played locally.
// ---------------------------------------------------------------------------

/// How long a [`PlayAssetSound`] waits for its clip to fetch and decode before
/// it is given up on, in seconds. Longer than a world one-shot's wait: this is
/// a sound the resident asked for by clicking it, and nothing prefetched it.
const ASSET_SOUND_MAX_WAIT_SECONDS: f32 = 10.0;

/// Play a grid **sound asset** once, locally — heard by this viewer only, on the
/// UI bus, with no position.
///
/// The reference's `triggerSound(asset, agent, 1.0, AUDIO_TYPE_UI, …)`: what a
/// click on a sound embedded in a notecard does before offering to copy it. Not
/// a [`PlayUiSound`]: that names one of the viewer's own feedback sounds and
/// honours its toggle, where this names an arbitrary asset the resident chose.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayAssetSound {
    /// The sound asset to play.
    pub asset: AssetKey,
}

/// The [`PlayAssetSound`]s whose clip is still being fetched, with the time
/// ([`Time::elapsed_secs`]) each was asked for.
#[derive(Resource, Debug, Default)]
pub struct PendingAssetSounds(Vec<(AssetKey, f32)>);

/// Play each requested asset sound once its clip is ready: request the fetch,
/// hold the request until the clip decodes, and give it up — loudly — when the
/// asset turns out unavailable or takes longer than
/// ten seconds.
pub fn drive_asset_sounds(
    mut requests: MessageReader<PlayAssetSound>,
    mut pending: ResMut<PendingAssetSounds>,
    mut cache: ResMut<SoundCache>,
    time: Res<Time>,
    mixer: Option<NonSendMut<Mixer>>,
) {
    let now = time.elapsed_secs();
    for request in requests.read() {
        cache.request(request.asset);
        pending.0.push((request.asset, now));
    }
    // No output device, no sound: the missing device is reported where the
    // mixer is opened, and a request held for one would only pile up.
    let Some(mut mixer) = mixer else {
        pending.0.clear();
        return;
    };
    let params = ClipParams {
        bus: Bus::Ui,
        gain: 1.0,
        importance: Importance::Ui,
        looped: false,
    };
    pending.0.retain(|(asset, asked)| {
        if let Some(clip) = cache.clip(*asset) {
            let _voice = mixer.play_clip(clip, params);
            return false;
        }
        if cache.is_unavailable(*asset) {
            warn!("sound asset {asset} is unavailable; not played");
            return false;
        }
        if now - asked > ASSET_SOUND_MAX_WAIT_SECONDS {
            warn!(
                "sound asset {asset} did not arrive in {ASSET_SOUND_MAX_WAIT_SECONDS} s; not played"
            );
            return false;
        }
        true
    });
}

/// The UI-sounds plugin: the [`PlayUiSound`] message, the login prefetch, the
/// skin-sound decode, the per-frame driver, and the `-sk-uisnd-<key>` CSS
/// properties. Settings are registered from `ViewerSettings::load`.
///
/// **Add this after `sl_viewer_ui_core::skin::ViewerSkinPlugin`**: the CSS
/// property registration ([`register_skin_sound_properties`]) extends the
/// `bevy_flair` registries that plugin's `FlairPlugin` creates, and panics if
/// they are absent. It is still early enough — `bevy_flair` snapshots the
/// registry into its CSS loader in `Plugin::finish`, after every `build` has
/// run.
#[derive(Debug)]
pub struct UiSoundsPlugin;

impl Plugin for UiSoundsPlugin {
    fn build(&self, app: &mut App) {
        register_skin_sound_properties(app);
        app.add_message::<PlayUiSound>()
            .add_message::<PlayAssetSound>()
            .init_resource::<SkinSoundClips>()
            .init_resource::<PendingAssetSounds>()
            .add_systems(
                Update,
                (
                    prefetch_ui_sounds,
                    decode_skin_sounds,
                    drive_ui_sounds,
                    drive_asset_sounds,
                ),
            );
    }
}

// ---------------------------------------------------------------------------
// Skin / theme overrides.
//
// A skin sets a `-sk-uisnd-<key>` CSS property to a `url("file")` (bundled with
// the skin, decoded through our own pipeline onto the UI bus) or a `"uuid"`
// (a grid asset). bevy_flair parses the value (resolving `url()` relative to the
// skin's stylesheet) into a `SkinUiSounds` component on the `:root` node, the
// entity the `UiRoot` resource names (read through `RootSkinUiSounds`).
// ---------------------------------------------------------------------------

/// A skin/theme override for one UI sound: a grid asset by UUID, a skin-bundled
/// file loaded as a Bevy [`AudioSource`], or unset (fall through to the default).
#[derive(Reflect, Debug, Clone, PartialEq, Eq, Default)]
pub enum SkinUiSound {
    /// No skin override for this sound.
    #[default]
    Unset,
    /// A grid asset, the UUID stored as raw bits (`Uuid` is not `Reflect`).
    Grid(u128),
    /// A skin-bundled audio file, resolved to a loaded-asset handle.
    File(Handle<AudioSource>),
}

/// The placeholder a `url(...)` parses into: an asset path resolved (relative to
/// the skin's stylesheet) to a [`Handle<AudioSource>`] at `bevy_flair` resolve
/// time, then wrapped as [`SkinUiSound::File`].
#[derive(Reflect, Debug, Clone, PartialEq)]
#[reflect(Placeholder)]
struct SkinUiSoundFile(AssetPathPlaceholder<AudioSource>);

impl Placeholder for SkinUiSoundFile {
    type Error = ParseAssetPathError;
    type ResolvedValue = SkinUiSound;

    fn resolve_placeholder(
        &self,
        context: &mut ResolvePlaceholderContext,
    ) -> Result<Option<SkinUiSound>, ParseAssetPathError> {
        Ok(self.0.resolve_placeholder(context)?.map(SkinUiSound::File))
    }
}

/// The per-UI-sound skin overrides, a `bevy_flair` component written onto the
/// `:root` node (the one [`UiRoot`] names) from the `-sk-uisnd-<key>` CSS
/// properties, and read through [`RootSkinUiSounds`]. One field per
/// [`UiSound`]; unset fields fall through to the reference default.
#[derive(Debug, Component, ComponentProperties, Reflect, Default)]
#[properties(auto_insert_remove)]
#[reflect(Default)]
pub struct SkinUiSounds {
    /// `-sk-uisnd-click`.
    click: SkinUiSound,
    /// `-sk-uisnd-typing`.
    typing: SkinUiSound,
    /// `-sk-uisnd-alert`.
    alert: SkinUiSound,
    /// `-sk-uisnd-invalid-op`.
    invalid_op: SkinUiSound,
    /// `-sk-uisnd-money-up`.
    money_up: SkinUiSound,
    /// `-sk-uisnd-money-down`.
    money_down: SkinUiSound,
    /// `-sk-uisnd-teleport-out`.
    teleport_out: SkinUiSound,
    /// `-sk-uisnd-snapshot`.
    snapshot: SkinUiSound,
    /// `-sk-uisnd-window-open`.
    window_open: SkinUiSound,
    /// `-sk-uisnd-window-close`.
    window_close: SkinUiSound,
    /// `-sk-uisnd-incoming-im`.
    incoming_im: SkinUiSound,
    /// `-sk-uisnd-nearby-chat`.
    nearby_chat: SkinUiSound,
    /// `-sk-uisnd-inventory-offer`.
    inventory_offer: SkinUiSound,
    /// `-sk-uisnd-teleport-offer`.
    teleport_offer: SkinUiSound,
    /// `-sk-uisnd-radar-alert`.
    radar_alert: SkinUiSound,
}

impl SkinUiSounds {
    /// The skin override for `sound`.
    const fn get(&self, sound: UiSound) -> &SkinUiSound {
        match sound {
            UiSound::Click => &self.click,
            UiSound::Typing => &self.typing,
            UiSound::Alert => &self.alert,
            UiSound::InvalidOp => &self.invalid_op,
            UiSound::MoneyUp => &self.money_up,
            UiSound::MoneyDown => &self.money_down,
            UiSound::TeleportOut => &self.teleport_out,
            UiSound::Snapshot => &self.snapshot,
            UiSound::WindowOpen => &self.window_open,
            UiSound::WindowClose => &self.window_close,
            UiSound::IncomingIm => &self.incoming_im,
            UiSound::NearbyChat => &self.nearby_chat,
            UiSound::InventoryOffer => &self.inventory_offer,
            UiSound::TeleportOffer => &self.teleport_offer,
            UiSound::RadarAlert => &self.radar_alert,
        }
    }
}

/// The decoded clips of the active skin's bundled UI sounds, keyed by their
/// loaded-[`AudioSource`] id (see [`decode_skin_sounds`]).
#[derive(Debug, Resource, Default)]
pub struct SkinSoundClips {
    /// Successfully decoded skin sounds.
    clips: HashMap<AssetId<AudioSource>, DecodedClip>,
    /// Skin sounds whose file failed to decode, so it is not retried each frame.
    unavailable: HashSet<AssetId<AudioSource>>,
}

/// The `-sk-uisnd-<key>` CSS property name for each [`SkinUiSounds`] field.
const UI_SOUND_CSS_PROPERTIES: [(&str, &str); 15] = [
    ("-sk-uisnd-click", "click"),
    ("-sk-uisnd-typing", "typing"),
    ("-sk-uisnd-alert", "alert"),
    ("-sk-uisnd-invalid-op", "invalid_op"),
    ("-sk-uisnd-money-up", "money_up"),
    ("-sk-uisnd-money-down", "money_down"),
    ("-sk-uisnd-teleport-out", "teleport_out"),
    ("-sk-uisnd-snapshot", "snapshot"),
    ("-sk-uisnd-window-open", "window_open"),
    ("-sk-uisnd-window-close", "window_close"),
    ("-sk-uisnd-incoming-im", "incoming_im"),
    ("-sk-uisnd-nearby-chat", "nearby_chat"),
    ("-sk-uisnd-inventory-offer", "inventory_offer"),
    ("-sk-uisnd-teleport-offer", "teleport_offer"),
    ("-sk-uisnd-radar-alert", "radar_alert"),
];

/// Parse a `-sk-uisnd-*` value: a valid UUID string is a grid asset; anything
/// else (`url(...)` or a path string) is a skin-bundled file. `bevy_flair`
/// resolves the file placeholder to a handle later, against the skin stylesheet.
fn parse_skin_ui_sound(parser: &mut Parser) -> Result<ReflectValue, CssError> {
    let raw = parser.expect_url_or_string()?;
    let raw = raw.as_ref();
    match Uuid::parse_str(raw) {
        Ok(uuid) => Ok(ReflectValue::new(SkinUiSound::Grid(uuid.as_u128()))),
        Err(_not_a_uuid) => Ok(ReflectValue::new(SkinUiSoundFile(
            AssetPathPlaceholder::new(raw),
        ))),
    }
}

/// Register the `-sk-uisnd-<key>` CSS properties on the `bevy_flair` registries,
/// mapping each onto a [`SkinUiSounds`] field. Called from [`UiSoundsPlugin`]'s
/// `build`, which is why that plugin has to be added after the skin plugin that
/// stands `bevy_flair` up — and which is still before the CSS loader snapshots
/// the registry, because `bevy_flair` takes that snapshot in `Plugin::finish`.
pub fn register_skin_sound_properties(app: &mut App) {
    {
        let parse =
            ReflectParseCss(|parser| parse_property_value_with(parser, parse_skin_ui_sound));
        let type_registry = app.world().resource::<AppTypeRegistry>();
        let mut registry = type_registry.write();
        registry.register::<SkinUiSound>();
        if let Some(registration) = registry.get_mut(TypeId::of::<SkinUiSound>()) {
            registration.insert(parse);
        }
    }
    app.register_type::<SkinUiSoundFile>();
    app.register_type::<AssetPathPlaceholder<AudioSource>>();
    app.register_component_properties::<SkinUiSounds>();
    let css = app.world().resource::<CssPropertyRegistry>();
    for (property, field) in UI_SOUND_CSS_PROPERTIES {
        css.register_property(property, SkinUiSounds::property_field_ref(field));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    /// Building [`UiSoundsPlugin`] puts **every** `-sk-uisnd-<key>` property on
    /// the CSS registry. Registering them used to be the skin plugin's job, and
    /// it moved here when this catalogue left `sl-viewer-ui-core`; an
    /// unregistered property is not a compile error but a skin rule that parses
    /// to nothing, so the wiring is asserted rather than assumed.
    #[test]
    fn the_plugin_registers_every_skin_css_property() {
        let mut app = App::new();
        // `FlairPlugin` stands up the registries this extends — in the viewer it
        // arrives with `sl_viewer_ui_core::skin::ViewerSkinPlugin`, which is why
        // that one is added first there.
        app.add_plugins((AssetPlugin::default(), FlairPlugin, UiSoundsPlugin));
        let css = app.world().resource::<CssPropertyRegistry>();
        for (property, _field) in UI_SOUND_CSS_PROPERTIES {
            assert!(
                css.get_property(property).is_some(),
                "`{property}` is not on the CSS property registry"
            );
        }
    }

    /// Every UI sound has a unique setting key and a real (non-nil) default
    /// asset — a nil id is how the reference spells "this sound is off", which
    /// no catalogue entry's *default* may be.
    #[test]
    fn keys_unique_and_assets_are_real() {
        let mut keys: Vec<&str> = UiSound::ALL.iter().map(|sound| sound.key()).collect();
        let count = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), count, "UI sound keys are unique");
        for sound in UiSound::ALL {
            assert!(
                !sound.default_asset().is_nil(),
                "default asset for {sound:?} is the nil id"
            );
        }
    }

    /// The catalogue and the shared grid-side list name **the same twelve
    /// assets**. That agreement is what lets a fake grid serve exactly what a
    /// viewer can ask for: a catalogue id missing from the list is a sound no
    /// fixture grid answers (a silent event and a failed fetch on arrival), and
    /// a list id no catalogue entry names is bytes registered under a key
    /// nothing will ever ask for.
    #[test]
    fn the_catalogue_and_the_shared_list_agree() {
        let mut catalogue: Vec<Uuid> = UiSound::ALL
            .into_iter()
            .map(UiSound::default_asset)
            .collect();
        catalogue.sort_unstable();
        catalogue.dedup();
        let mut shared = sl_client_bevy::BUILTIN_UI_SOUNDS.to_vec();
        shared.sort_unstable();
        assert_eq!(catalogue, shared);
    }

    /// One `-sk-uisnd-<key>` CSS property per UI sound, names unique, and a fresh
    /// skin override leaves every sound unset (falls through to the default).
    #[test]
    fn skin_css_properties_cover_every_sound() {
        assert_eq!(UI_SOUND_CSS_PROPERTIES.len(), UiSound::ALL.len());
        let mut names: Vec<&str> = UI_SOUND_CSS_PROPERTIES
            .iter()
            .map(|(property, _)| *property)
            .collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), UiSound::ALL.len(), "CSS property names unique");
        let skin = SkinUiSounds::default();
        for sound in UiSound::ALL {
            assert_eq!(*skin.get(sound), SkinUiSound::Unset);
        }
    }

    /// Resolve `sound` through [`RootSkinUiSounds`] in `app`'s world, with the
    /// catalogue's settings registered and no user override, returning the grid
    /// asset it resolves to (`None` for a skin file or nothing), or why the
    /// resolving system did not run.
    fn resolve_in(app: &mut App, sound: UiSound) -> Result<Option<AssetKey>, String> {
        use bevy::ecs::system::RunSystemOnce as _;

        let mut settings = ViewerSettings::from_store_for_test(sl_settings::SettingsStore::new());
        register_settings(&mut settings);
        app.world_mut()
            .run_system_once(move |skin: RootSkinUiSounds| {
                match resolve(&settings, skin.get(), sound) {
                    Some(ResolvedUiSound::Grid(asset)) => Some(asset),
                    Some(ResolvedUiSound::Skin(_)) | None => None,
                }
            })
            .map_err(|error| format!("the resolving system did not run: {error:?}"))
    }

    /// A skin override bevy_flair wrote onto the root node is what the UI-sound
    /// systems read. They used to filter `With<UiRoot>`, which matches the entity
    /// the `UiRoot` *resource* lives on rather than the node it names, so the
    /// skin was never found and this resolved to the reference default.
    #[test]
    fn a_skin_override_on_the_root_node_is_read() -> Result<(), String> {
        let skin_asset = Uuid::from_u128(0x5ca1_ab1e_0000_4000_8000_0000_0000_0001);
        let mut app = App::new();
        let root = app
            .world_mut()
            .spawn(SkinUiSounds {
                typing: SkinUiSound::Grid(skin_asset.as_u128()),
                ..SkinUiSounds::default()
            })
            .id();
        app.insert_resource(UiRoot(root));
        assert_eq!(
            resolve_in(&mut app, UiSound::Typing)?,
            Some(AssetKey::from(skin_asset))
        );
        // A sound the skin leaves unset still falls through to the default.
        assert_eq!(
            resolve_in(&mut app, UiSound::Snapshot)?,
            Some(AssetKey::from(UiSound::Snapshot.default_asset()))
        );
        Ok(())
    }

    /// Before the UI scaffold has spawned its root (or in an app with no UI) there
    /// is no skin to read, and every sound resolves to its default.
    #[test]
    fn without_a_ui_root_sounds_resolve_to_the_default() -> Result<(), String> {
        let mut app = App::new();
        assert_eq!(
            resolve_in(&mut app, UiSound::Typing)?,
            Some(AssetKey::from(UiSound::Typing.default_asset()))
        );
        Ok(())
    }

    /// Only the auto-emitted feedback sounds default to enabled.
    #[test]
    fn default_enabled_is_the_wired_set() {
        let enabled: Vec<UiSound> = UiSound::ALL
            .into_iter()
            .filter(|sound| sound.default_enabled())
            .collect();
        assert_eq!(
            enabled,
            vec![
                UiSound::Typing,
                UiSound::MoneyUp,
                UiSound::MoneyDown,
                UiSound::TeleportOut,
                UiSound::Snapshot,
                UiSound::RadarAlert,
            ]
        );
    }
}
