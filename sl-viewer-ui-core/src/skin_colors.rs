//! The skin-colour bridge (`viewer-preferences-colors-skins-tab`): the active
//! skin's user-tunable colour palette, fed from CSS into the settings store.
//!
//! Each tunable colour — chat text by source, the name-tag palette, the
//! keyword-alert highlight — is a CSS custom property in every skin's
//! `:root {}` (hex values only). [`bevy_flair`] resolves those onto the styled
//! [`UiRoot`] entity as [`StyleVars`]; `apply_skin_color_defaults` reads them
//! whenever they change and installs each as its setting's **declared default**
//! ([`ViewerSettings::set_default`]). Per-account user overrides then sit above
//! that in the store, so:
//!
//! - a consumer reads one effective value (`get_color3`) and never cares
//!   whether it came from the user or the skin;
//! - "reset to default" is literally dropping the account override — the skin
//!   value shows through;
//! - switching skin or theme (and `--watch-skins` hot reload) live-updates
//!   every colour the user has not overridden, while overrides stay put;
//! - only genuine overrides are persisted, the reference viewer's
//!   save-only-if-different `colors.xml` behaviour.
//!
//! This is the counterpart of the reference's `LLUIColorTable` (per-skin
//! `colors.xml` defaults under user `colors.xml` overrides), with the settings
//! store as the single resolution point.
//!
//! The bridge reads in `Update`, one frame after `bevy_flair` computes the
//! vars in `PostUpdate` — a deliberate, harmless lag (colours are cosmetic and
//! the skin rarely changes).

use bevy::prelude::*;
use bevy_flair::style::components::StyleVars;
use bevy_flair::style::{VarOrToken, VarToken, VarTokens};
use sl_settings::SettingValue;
use tracing::warn;

use crate::ui::UiRoot;
use sl_viewer_settings::ViewerSettings;

/// The settings section the colour palette is grouped under in the persisted
/// TOML.
const SECTION: &[&str] = &["colors"];

/// Chat-overlay / transcript colour of the user's own lines (reference
/// `UserChatColor`).
pub const SETTING_CHAT_SELF: &str = "ChatColorSelf";

/// Chat colour of other avatars' lines (reference `AgentChatColor`).
pub const SETTING_CHAT_OTHERS: &str = "ChatColorOthers";

/// Chat colour of object chat (reference `ObjectChatColor`).
pub const SETTING_CHAT_OBJECTS: &str = "ChatColorObjects";

/// Colour of instant-message / group-chat lines (reference `AgentIMColor`).
pub const SETTING_CHAT_IM: &str = "ChatColorIm";

/// Colour of system / viewer-notice chat lines (reference `SystemChatColor`).
pub const SETTING_CHAT_SYSTEM: &str = "ChatColorSystem";

/// Colour of a script's `DEBUG_CHANNEL` lines — its run-time errors and
/// warnings — wherever they are shown: the Script Errors window, and nearby
/// chat when they are routed there (reference `ScriptErrorColor`).
pub const SETTING_CHAT_SCRIPT_ERROR: &str = "ChatColorScriptError";

/// Chat colour of friends' lines, in nearby chat, IMs and chat bubbles
/// (reference `FriendsChatColor`).
pub const SETTING_CHAT_FRIENDS: &str = "ChatColorFriends";

/// Chat colour of a blocked resident's lines still in a transcript (reference
/// `MutedChatColor`).
pub const SETTING_CHAT_MUTED: &str = "ChatColorMuted";

/// Chat colour of Lindens' lines (reference `LindenChatColor`).
pub const SETTING_CHAT_LINDEN: &str = "ChatColorLinden";

/// The keyword-alert highlight colour. Registered with the palette now; the
/// chat keyword-alerts feature (`viewer-chat-keyword-alerts`) is its consumer.
pub const SETTING_KEYWORD_ALERT: &str = "KeywordAlertColor";

/// Base name-tag colour: legacy names and matching display names (reference
/// `NameTagLegacy` / `NameTagMatch`).
pub const SETTING_NAME_TAG_DEFAULT: &str = "NameTagColorDefault";

/// The own avatar's name-tag colour (reference `NameTagSelf`).
pub const SETTING_NAME_TAG_SELF: &str = "NameTagColorSelf";

/// A friend's name-tag colour — the friend highlight (reference
/// `NameTagFriend`).
pub const SETTING_NAME_TAG_FRIEND: &str = "NameTagColorFriend";

/// A muted avatar's name-tag colour (reference `NameTagMuted`).
pub const SETTING_NAME_TAG_MUTED: &str = "NameTagColorMuted";

/// A Linden / grid-staff name-tag colour (reference `NameTagLinden`).
pub const SETTING_NAME_TAG_LINDEN: &str = "NameTagColorLinden";

/// Name-tag colour of a custom (mismatching) display name (reference
/// `NameTagMismatch`).
pub const SETTING_NAME_TAG_MISMATCH: &str = "NameTagColorMismatch";

/// Distance-band tag colour inside whisper range (reference
/// `NameTagWhisperDistanceColor`).
pub const SETTING_NAME_TAG_DISTANCE_WHISPER: &str = "NameTagDistanceColorWhisper";

/// Distance-band tag colour inside normal chat range (reference
/// `NameTagChatDistanceColor`).
pub const SETTING_NAME_TAG_DISTANCE_CHAT: &str = "NameTagDistanceColorChat";

/// Distance-band tag colour inside shout range (reference
/// `NameTagShoutDistanceColor`).
pub const SETTING_NAME_TAG_DISTANCE_SHOUT: &str = "NameTagDistanceColorShout";

/// Distance-band tag colour beyond shout range (reference
/// `NameTagBeyondShoutDistanceColor`).
pub const SETTING_NAME_TAG_DISTANCE_BEYOND: &str = "NameTagDistanceColorBeyond";

/// The base minimap avatar-dot colour (reference `MapAvatarColor`).
pub const SETTING_MINIMAP_AVATAR: &str = "MinimapColorAvatar";

/// A friend's minimap dot (reference `MapAvatarFriendColor`).
pub const SETTING_MINIMAP_AVATAR_FRIEND: &str = "MinimapColorAvatarFriend";

/// A blocked resident's minimap dot (reference `MapAvatarMutedColor`).
pub const SETTING_MINIMAP_AVATAR_MUTED: &str = "MinimapColorAvatarMuted";

/// The own-avatar minimap marker (reference `MapAvatarSelfColor`).
pub const SETTING_MINIMAP_AVATAR_SELF: &str = "MinimapColorAvatarSelf";

/// A Linden / grid-staff minimap dot (reference `MapAvatarLindenColor`).
pub const SETTING_MINIMAP_AVATAR_LINDEN: &str = "MinimapColorAvatarLinden";

/// The map tracking beacon (reference `MapTrackColor`).
///
/// Tunable alongside the dot colours on purpose: the beacon is only legible as
/// a beacon while it wears a colour no avatar dot does, so whoever retunes one
/// needs the other in front of them.
pub const SETTING_MINIMAP_TRACK: &str = "MinimapColorTrack";

/// One user-tunable colour: its setting name, the skin CSS custom property
/// that supplies its default, and the built-in fallback used until (or in
/// place of) a skin value.
#[derive(Debug)]
pub struct ColorTokenDef {
    /// The settings-store name (see the `SETTING_*` consts).
    pub setting: &'static str,
    /// The CSS custom-property name, **without** the `--` prefix — the form
    /// [`StyleVars`] keys use.
    css_var: &'static str,
    /// The sRGB fallback, used when no skin supplies the token (and before the
    /// first styled frame). Matches the pre-tab hardcoded values.
    fallback: [f32; 3],
    /// The Fluent key of this token's description — resolved into the store's
    /// comment by `i18n::apply_setting_descriptions`, and from there into the
    /// raw settings editor and the persisted file.
    description_key: &'static str,
}

impl ColorTokenDef {
    /// The CSS custom-property name, without the `--` prefix.
    ///
    /// Public for the shipped-skin check, which lives in the crate that owns
    /// `assets/skins/` and asserts every skin defines every token.
    #[must_use]
    pub const fn css_var(&self) -> &'static str {
        self.css_var
    }
}

/// Every user-tunable skin colour, in the order the preferences tab lists
/// them.
pub const COLOR_TOKENS: &[ColorTokenDef] = &[
    ColorTokenDef {
        setting: SETTING_CHAT_SELF,
        css_var: "chat-self",
        fallback: [1.0, 1.0, 1.0],
        description_key: "setting-desc-ChatColorSelf",
    },
    ColorTokenDef {
        setting: SETTING_CHAT_OTHERS,
        css_var: "chat-others",
        fallback: [1.0, 1.0, 1.0],
        description_key: "setting-desc-ChatColorOthers",
    },
    ColorTokenDef {
        setting: SETTING_CHAT_OBJECTS,
        css_var: "chat-objects",
        fallback: [0.75, 0.75, 0.75],
        description_key: "setting-desc-ChatColorObjects",
    },
    ColorTokenDef {
        setting: SETTING_CHAT_IM,
        css_var: "chat-im",
        fallback: [0.66, 0.78, 0.92],
        description_key: "setting-desc-ChatColorIm",
    },
    ColorTokenDef {
        setting: SETTING_CHAT_SYSTEM,
        css_var: "chat-system",
        fallback: [1.0, 1.0, 1.0],
        description_key: "setting-desc-ChatColorSystem",
    },
    ColorTokenDef {
        setting: SETTING_CHAT_SCRIPT_ERROR,
        css_var: "chat-script-error",
        fallback: [1.0, 0.25, 0.25],
        description_key: "setting-desc-ChatColorScriptError",
    },
    ColorTokenDef {
        setting: SETTING_CHAT_FRIENDS,
        css_var: "chat-friends",
        fallback: [1.0, 1.0, 1.0],
        description_key: "setting-desc-ChatColorFriends",
    },
    ColorTokenDef {
        setting: SETTING_CHAT_MUTED,
        css_var: "chat-muted",
        fallback: [0.4, 0.4, 0.4],
        description_key: "setting-desc-ChatColorMuted",
    },
    ColorTokenDef {
        setting: SETTING_CHAT_LINDEN,
        css_var: "chat-linden",
        fallback: [0.0, 0.5, 1.0],
        description_key: "setting-desc-ChatColorLinden",
    },
    ColorTokenDef {
        setting: SETTING_KEYWORD_ALERT,
        css_var: "keyword-alert",
        fallback: [1.0, 0.78, 0.25],
        description_key: "setting-desc-KeywordAlertColor",
    },
    ColorTokenDef {
        setting: SETTING_NAME_TAG_DEFAULT,
        css_var: "name-tag-default",
        fallback: [1.0, 1.0, 1.0],
        description_key: "setting-desc-NameTagColorDefault",
    },
    ColorTokenDef {
        setting: SETTING_NAME_TAG_SELF,
        css_var: "name-tag-self",
        fallback: [1.0, 1.0, 1.0],
        description_key: "setting-desc-NameTagColorSelf",
    },
    ColorTokenDef {
        setting: SETTING_NAME_TAG_FRIEND,
        css_var: "name-tag-friend",
        fallback: [0.75, 0.92, 0.49],
        description_key: "setting-desc-NameTagColorFriend",
    },
    ColorTokenDef {
        setting: SETTING_NAME_TAG_MUTED,
        css_var: "name-tag-muted",
        fallback: [0.4, 0.4, 0.4],
        description_key: "setting-desc-NameTagColorMuted",
    },
    ColorTokenDef {
        setting: SETTING_NAME_TAG_LINDEN,
        css_var: "name-tag-linden",
        fallback: [0.0, 0.5, 1.0],
        description_key: "setting-desc-NameTagColorLinden",
    },
    ColorTokenDef {
        setting: SETTING_NAME_TAG_MISMATCH,
        css_var: "name-tag-mismatch",
        fallback: [0.9, 0.9, 0.9],
        description_key: "setting-desc-NameTagColorMismatch",
    },
    ColorTokenDef {
        setting: SETTING_NAME_TAG_DISTANCE_WHISPER,
        css_var: "name-tag-distance-whisper",
        fallback: [0.0, 1.0, 0.0],
        description_key: "setting-desc-NameTagDistanceColorWhisper",
    },
    ColorTokenDef {
        setting: SETTING_NAME_TAG_DISTANCE_CHAT,
        css_var: "name-tag-distance-chat",
        fallback: [0.0, 1.0, 0.0],
        description_key: "setting-desc-NameTagDistanceColorChat",
    },
    ColorTokenDef {
        setting: SETTING_NAME_TAG_DISTANCE_SHOUT,
        css_var: "name-tag-distance-shout",
        fallback: [1.0, 1.0, 0.0],
        description_key: "setting-desc-NameTagDistanceColorShout",
    },
    ColorTokenDef {
        setting: SETTING_NAME_TAG_DISTANCE_BEYOND,
        css_var: "name-tag-distance-beyond",
        fallback: [1.0, 0.0, 0.0],
        description_key: "setting-desc-NameTagDistanceColorBeyond",
    },
    // The minimap dot palette. Every fallback here is the reference Vintage
    // skin's value for the matching `MapAvatar*Color` / `MapTrackColor`, and
    // `minimap_math`'s `COLOR_*` constants hold the same numbers as `Rgba` —
    // `sl-viewer-map` has a test pinning the two together, because a skin that
    // defines only some of these leaves the rest resolving to what is here.
    ColorTokenDef {
        setting: SETTING_MINIMAP_AVATAR,
        css_var: "minimap-avatar",
        fallback: [0.0, 1.0, 0.0],
        description_key: "setting-desc-MinimapColorAvatar",
    },
    ColorTokenDef {
        setting: SETTING_MINIMAP_AVATAR_FRIEND,
        css_var: "minimap-avatar-friend",
        fallback: [1.0, 1.0, 0.0],
        description_key: "setting-desc-MinimapColorAvatarFriend",
    },
    ColorTokenDef {
        setting: SETTING_MINIMAP_AVATAR_MUTED,
        css_var: "minimap-avatar-muted",
        fallback: [0.4, 0.4, 0.4],
        description_key: "setting-desc-MinimapColorAvatarMuted",
    },
    ColorTokenDef {
        setting: SETTING_MINIMAP_AVATAR_SELF,
        css_var: "minimap-avatar-self",
        fallback: [1.0, 1.0, 0.0],
        description_key: "setting-desc-MinimapColorAvatarSelf",
    },
    ColorTokenDef {
        setting: SETTING_MINIMAP_AVATAR_LINDEN,
        css_var: "minimap-avatar-linden",
        fallback: [0.0, 0.0, 1.0],
        description_key: "setting-desc-MinimapColorAvatarLinden",
    },
    ColorTokenDef {
        setting: SETTING_MINIMAP_TRACK,
        css_var: "minimap-track",
        fallback: [0.729, 0.0, 0.121],
        description_key: "setting-desc-MinimapColorTrack",
    },
];

/// Register every palette setting with its built-in fallback default. The skin
/// supplies the real default a frame after it is applied
/// (`apply_skin_color_defaults`).
pub fn register_settings(settings: &mut ViewerSettings) {
    for def in COLOR_TOKENS {
        settings.register_in(
            SECTION,
            def.setting,
            SettingValue::Color3(def.fallback),
            def.description_key,
        );
    }
}

/// The effective colour of a palette setting: the store's resolved value
/// (account override → skin default → fallback), or the table fallback when no
/// store is available (the gallery, early startup, tests).
#[must_use]
pub fn setting_color(settings: Option<&ViewerSettings>, setting_name: &str) -> Color {
    if let Some(settings) = settings
        && let Ok(rgb) = settings.store().get_color3(setting_name)
    {
        return color_from_rgb(rgb);
    }
    let fallback = COLOR_TOKENS
        .iter()
        .find(|def| def.setting == setting_name)
        .map_or([1.0, 1.0, 1.0], |def| def.fallback);
    color_from_rgb(fallback)
}

/// An opaque [`Color`] from a stored sRGB triple.
const fn color_from_rgb(rgb: [f32; 3]) -> Color {
    let [red, green, blue] = rgb;
    Color::srgb(red, green, blue)
}

/// Feed the active skin's palette tokens into the settings store as declared
/// defaults, whenever the styled [`UiRoot`]'s resolved vars change (initial
/// dress, skin/theme switch, stylesheet hot reload).
///
/// A skin that omits a token simply leaves the previous default standing —
/// third-party skins may define a subset. A token that is not a single hex
/// value is reported and skipped, never guessed at.
fn apply_skin_color_defaults(
    root: Option<Res<UiRoot>>,
    vars: Query<Ref<StyleVars>>,
    settings: Option<ResMut<ViewerSettings>>,
) {
    let Some(root) = root else {
        return;
    };
    let Ok(vars) = vars.get(root.0) else {
        return;
    };
    if !vars.is_changed() {
        return;
    }
    let Some(mut settings) = settings else {
        return;
    };
    for def in COLOR_TOKENS {
        let Some(tokens) = vars.get(def.css_var) else {
            continue;
        };
        let Some(rgb) = parse_hex_rgb(tokens) else {
            warn!(
                "skin colours: --{} is not a single hex colour; keeping the previous default",
                def.css_var
            );
            continue;
        };
        settings.set_default(def.setting, SettingValue::Color3(rgb));
    }
}

/// Parse a custom property's tokens as one CSS hex colour (`#rgb`, `#rgba`,
/// `#rrggbb` or `#rrggbbaa`), returning the sRGB triple. Any alpha digits are
/// accepted and ignored — the palette settings are RGB. `None` for anything
/// that is not exactly one hash token of a valid length.
fn parse_hex_rgb(tokens: &VarTokens) -> Option<[f32; 3]> {
    let mut iter = tokens.iter();
    let first = iter.next()?;
    if iter.next().is_some() {
        return None;
    }
    let VarOrToken::Token(VarToken::Hash(hex)) = first else {
        return None;
    };
    let hex = hex.as_str();
    let (red, green, blue) = match hex.len() {
        3 | 4 => (
            hex_nibble(hex, 0)?,
            hex_nibble(hex, 1)?,
            hex_nibble(hex, 2)?,
        ),
        6 | 8 => (hex_pair(hex, 0)?, hex_pair(hex, 2)?, hex_pair(hex, 4)?),
        _other => return None,
    };
    Some([channel(red), channel(green), channel(blue)])
}

/// A `0..=255` channel as the `0.0..=1.0` float the store keeps.
fn channel(value: u8) -> f32 {
    f32::from(value) / 255.0
}

/// The two hex digits starting at `start`, as a byte.
fn hex_pair(hex: &str, start: usize) -> Option<u8> {
    let slice = hex.get(start..start.checked_add(2)?)?;
    u8::from_str_radix(slice, 16).ok()
}

/// The single hex digit at `index`, expanded shorthand-style (`f` → `0xff`).
fn hex_nibble(hex: &str, index: usize) -> Option<u8> {
    let slice = hex.get(index..index.checked_add(1)?)?;
    let nibble = u8::from_str_radix(slice, 16).ok()?;
    nibble.checked_mul(17)
}

/// Registers `apply_skin_color_defaults`; the palette settings themselves are
/// registered with the rest in `ViewerSettings::load`.
#[derive(Debug)]
pub struct SkinColorsPlugin;

impl Plugin for SkinColorsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, apply_skin_color_defaults);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use pretty_assertions::assert_eq;
    use sl_settings::{Scope, SettingsStore};

    use super::*;

    /// A boxed error so tests can use `?` instead of the disallowed
    /// `unwrap` / `expect`.
    type TestError = Box<dyn core::error::Error>;

    /// Assert two `f32` slices are element-wise equal within tolerance.
    fn approx_slice(actual: &[f32], expected: &[f32]) {
        assert_eq!(actual.len(), expected.len(), "length mismatch");
        for (got, want) in actual.iter().zip(expected) {
            assert!(
                (got - want).abs() < 1e-6,
                "{got} != {want} (within 1e-6) in {actual:?} vs {expected:?}"
            );
        }
    }

    /// A [`VarTokens`] holding one hash token, as `bevy_flair` stores a hex
    /// custom-property value.
    fn hash_tokens(hex: &str) -> VarTokens {
        VarTokens::from_iter([VarToken::Hash(hex.into())])
    }

    /// The hex forms parse to the expected sRGB triples, and every invalid
    /// shape is rejected rather than guessed at.
    #[test]
    fn hex_parsing_accepts_css_forms_only() {
        let cases: &[(&str, [f32; 3])] = &[
            ("ffffff", [1.0, 1.0, 1.0]),
            ("000000", [0.0, 0.0, 0.0]),
            ("bfeb7d", [0.749_019_6, 0.921_568_63, 0.490_196_08]),
            // Shorthand digits duplicate.
            ("f00", [1.0, 0.0, 0.0]),
            // Alpha digits are accepted and ignored.
            ("f008", [1.0, 0.0, 0.0]),
            ("1c1f26f2", [0.109_803_92, 0.121_568_63, 0.149_019_6]),
        ];
        for (hex, expected) in cases {
            let parsed = parse_hex_rgb(&hash_tokens(hex));
            assert!(parsed.is_some(), "{hex} failed to parse");
            if let Some(rgb) = parsed {
                approx_slice(&rgb, expected);
            }
        }

        // Wrong length, non-hex digits, a non-hash token, several tokens.
        assert_eq!(parse_hex_rgb(&hash_tokens("fffff")), None);
        assert_eq!(parse_hex_rgb(&hash_tokens("ggg")), None);
        assert_eq!(
            parse_hex_rgb(&VarTokens::from_iter([VarToken::Ident("red".into())])),
            None
        );
        assert_eq!(
            parse_hex_rgb(&VarTokens::from_iter([
                VarToken::Hash("ffffff".into()),
                VarToken::Hash("000000".into()),
            ])),
            None
        );
        assert_eq!(parse_hex_rgb(&VarTokens::new()), None);
    }
    #[test]
    fn palette_table_names_are_distinct() {
        let mut settings: Vec<&str> = COLOR_TOKENS.iter().map(|def| def.setting).collect();
        settings.sort_unstable();
        settings.dedup();
        assert_eq!(settings.len(), COLOR_TOKENS.len(), "duplicate setting name");

        let mut vars: Vec<&str> = COLOR_TOKENS.iter().map(|def| def.css_var).collect();
        vars.sort_unstable();
        vars.dedup();
        assert_eq!(vars.len(), COLOR_TOKENS.len(), "duplicate css var name");
    }

    /// The bridge system installs a styled root's hex tokens as declared
    /// defaults: an un-overridden setting follows the skin, an account
    /// override stays put, and [`setting_color`] resolves accordingly.
    #[test]
    fn skin_vars_become_defaults_under_overrides() -> Result<(), TestError> {
        let mut app = App::new();
        let mut settings = ViewerSettings::from_store_for_test(SettingsStore::new());
        register_settings(&mut settings);
        // The user has overridden the friend colour; the skin must not clobber it.
        settings.set(
            Scope::Account,
            SETTING_NAME_TAG_FRIEND,
            SettingValue::Color3([0.1, 0.2, 0.3]),
        );
        app.insert_resource(settings);

        let mut vars = StyleVars::default();
        vars.insert(Arc::from("chat-self"), hash_tokens("ff0000"));
        vars.insert(Arc::from("name-tag-friend"), hash_tokens("00ff00"));
        let root = app.world_mut().spawn(vars).id();
        app.insert_resource(UiRoot(root));
        app.add_systems(Update, apply_skin_color_defaults);
        app.update();

        let settings = app.world().resource::<ViewerSettings>();
        approx_slice(
            &settings.store().get_color3(SETTING_CHAT_SELF)?,
            &[1.0, 0.0, 0.0],
        );
        approx_slice(
            &settings.store().get_color3(SETTING_NAME_TAG_FRIEND)?,
            &[0.1, 0.2, 0.3],
        );
        // A token the styled root does not carry keeps its fallback default.
        approx_slice(
            &settings.store().get_color3(SETTING_NAME_TAG_MUTED)?,
            &[0.4, 0.4, 0.4],
        );

        // The accessor resolves through the same store, and falls back to the
        // table without one.
        let effective = setting_color(Some(settings), SETTING_CHAT_SELF).to_srgba();
        approx_slice(
            &[effective.red, effective.green, effective.blue],
            &[1.0, 0.0, 0.0],
        );
        let fallback = setting_color(None, SETTING_NAME_TAG_LINDEN).to_srgba();
        approx_slice(
            &[fallback.red, fallback.green, fallback.blue],
            &[0.0, 0.5, 1.0],
        );
        Ok(())
    }
}
