//! The **Phototools** window (`viewer-phototools`): the one panel a
//! photographer keeps open beside the shot — the environment on one tab and the
//! render knobs that change the *look* on the others, so neither Preferences nor
//! the environment editor has to be opened between frames.
//!
//! Firestorm's `floater_phototools.xml` is the model, and it is telling that it
//! is the largest single XUI layout in that viewer: photographers live in it. It
//! is also, in the reference, **the same C++ class as Quick Preferences**
//! (`FloaterQuickPrefs`, keyed on the floater's name) with a different layout —
//! which is the architecture this module keeps. Phototools is a *second curated
//! view* over the settings store, not a second implementation of the controls.
//!
//! # A table, not a pile of controls
//!
//! Every graphics row here is one row of one static table: a Fluent
//! label key, the setting it binds, the scope an edit writes to, and which
//! control draws it. The build walks the table, the tests walk the table, and a
//! row that named a setting the store does not declare — or drew a checkbox over
//! a number — is a **test failure**, not a control that quietly does nothing.
//!
//! The rows deliberately reuse the Preferences graphics tab's own label keys and
//! its `(option, value)` lists ([`crate::preferences_graphics`]). That is the
//! point of a view: *Shadow detail* is one setting with one name and one set of
//! levels, whichever window the user reached it through. A second spelling of
//! the option list would be a second place for a level to be added to, and the
//! window that missed it would bind a value nothing matches.
//!
//! # The environment tab is not settings
//!
//! The environment controls do not touch the store at all — they drive the live
//! [`EnvironmentState`] the World ▸ Environment menu drives, so a pin made here
//! is the same pin the menu shows a check mark for. They are therefore built by
//! hand rather than from the table, and they
//! carry the same `@setenv` restriction the menu entries do: a collar holding
//! the sky takes the buttons here too. As in the reference
//! (`FloaterQuickPrefs::enableWindlightButtons`), `@setsphere` takes them as
//! well, though it leaves the menu alone.
//!
//! What this window deliberately does **not** do is grow a second sun-and-moon
//! column. The full local override — the colour swatches, the atmosphere
//! sliders, the trackballs — is the Personal Lighting window
//! (`viewer-environment-personal-lighting`), and the reference's own Phototools
//! answers the same way: a **Personal Lighting** button. Duplicating that column
//! is the "parallel pile of controls" this task exists to avoid.
//!
//! Reference (Firestorm, read-only): `floater_phototools.xml`, `quickprefs.cpp`
//! (`FloaterQuickPrefs::getIsPhototools`), `menu_viewer.xml`
//! (World ▸ Photo and Video ▸ Phototools, `alt|P`).

use crate::skin::{ACTION_BUTTON_CLASS, TEXT_CLASS, text_role};
use crate::skin_palette::SkinPalette;
use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use bevy::input_focus::tab_navigation::TabIndex;
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy::ui::{Checked, InteractionDisabled};
use bevy::ui_widgets::{
    Activate, Button, Slider, SliderRange, SliderStep, SliderValue, ValueChange,
};
use bevy_flair::style::components::ClassList;
use sl_client_bevy::{EnvironmentAsset, SkySettings};
use sl_settings::{Scope, SettingKind, SettingValue};
use sl_viewer_environment::knobs::{AimKnobs, SkyKnob};
use sl_viewer_environment::rows::{
    AimTrackball, KnobScale, RowsPlugin, spawn_slider_row as spawn_env_slider_row,
    spawn_trackball_row, tag_aim_slider,
};
use sl_viewer_ui_core::semantic::LabelledBy;
use sl_viewer_ui_widgets::ui_trackball::TrackballAim;

use crate::environment::{EnvironmentState, FixedEnvironment};
use crate::floater::{
    DeferredFloaterContent, Floater, FloaterCaps, FloaterHandle, FloaterSpec, floater_panel,
    spawn_floater, toggle_floater,
};
use crate::i18n::Translated;
use crate::personal_lighting::PERSONAL_LIGHTING_FLOATER_ID;
use crate::preferences_graphics::QualityTierControl;
use crate::settings::ViewerSettings;
use crate::settings_binding::{ComboBindingValues, SettingBinding, bound_checkbox, bound_slider};
use crate::sky::day_position;
use crate::sky_presets::FixedSky;
use crate::ui::{UiPanelShown, UiRoot, UiScaffoldSystems, column, row};
use crate::ui_combo::{ComboSelection, ComboSpec, spawn_combo};
use crate::ui_element::ElementCx;
use crate::ui_font::UiFont;
use crate::ui_slider::{SliderFormat, SliderLabels, SliderStyle, spawn_slider};
use crate::ui_spawn::{self, UiLabel};
use crate::ui_spinner::{SpinStep, Spinner, SpinnerSpec, format_spin_value, spawn_spinner};
use crate::ui_tab::{
    DEFAULT_ELLIPSIS, TabPlacement, TabSpec, fill_tab_container, spawn_tab_container,
};
use crate::ui_text_input::{TextInputKind, TextInputSpec};
use crate::world_api::rlv::{RlvSession, can_pick_environment_presets};

/// The stable floater id: its geometry-persistence key, its menu-toggle handle,
/// and its id in the floater registry and the sweeps.
pub const PHOTOTOOLS_FLOATER_ID: &str = "phototools";

/// The body font size, in logical pixels.
const FONT: f32 = 13.0;
/// A section heading's font size.
const SECTION_FONT: f32 = 14.0;
/// The gap between rows.
const ROW_GAP: f32 = 8.0;

/// How this window's sliders are drawn, their readouts at `font_size`.
const fn slider_style(font_size: f32) -> SliderStyle {
    SliderStyle {
        track_width: 120.0,
        track_height: 14.0,
        border: 2.0,
        border_color: CONTROL_BORDER,
        track_fill: TRACK_FILL,
        thumb_width: 12.0,
        thumb_fill: THUMB_FILL,
        font_size,
    }
}

/// The section heading size that goes with body text at `font_size`: the step
/// [`SECTION_FONT`] is above [`FONT`], kept at every size.
fn section_font(font_size: f32) -> f32 {
    font_size + (SECTION_FONT - FONT)
}

/// A section label — the heading role.
const SECTION_COLOR: Color = SkinPalette::FALLBACK.text_heading;
/// A row label's colour.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;
/// A control's border.
const CONTROL_BORDER: Color = Color::srgb(0.4, 0.5, 0.62);
/// A slider track's fill.
const TRACK_FILL: Color = Color::srgb(0.16, 0.19, 0.25);
/// A slider thumb's fill.
const THUMB_FILL: Color = Color::srgb(0.62, 0.72, 0.86);
/// A button's border.
const BUTTON_BORDER: Color = Color::srgb(0.3, 0.34, 0.42);
/// A button's fill.
const BUTTON_FILL: Color = Color::srgb(0.16, 0.17, 0.2);

// ---------------------------------------------------------------------------
// The table.
// ---------------------------------------------------------------------------

/// How a [`PhotoRow`] draws its setting.
enum PhotoControl {
    /// A boolean setting, as a checkbox.
    Check,
    /// A numeric setting, as a slider with a trailing readout — or, where the
    /// reference pairs the slider with a spinner, with that spinner instead.
    Slider {
        /// The slider's inclusive minimum.
        min: f32,
        /// The slider's inclusive maximum.
        max: f32,
        /// The slider's step.
        step: f32,
        /// Whether the readout shows whole numbers.
        integer: bool,
        /// The reference's spinner beside the slider (its `floater_phototools`
        /// `S_*` spinners), which replaces the readout — `None` for a row whose
        /// reference slider shows its value as text.
        spin: Option<SpinStep>,
    },
    /// An enumerated setting, as a combo over a **shared** option list — a
    /// function rather than a literal so the Preferences graphics tab and this
    /// window cannot drift apart on what the levels are.
    Combo(fn() -> Vec<(&'static str, SettingValue)>),
    /// The quality-tier combo: a [`Combo`](Self::Combo) whose anchor also
    /// carries [`QualityTierControl`], so a pick here runs the same applier the
    /// graphics tab's row does.
    QualityTier,
}

/// One row: a setting drawn with a control.
struct PhotoRow {
    /// The row's Fluent label key.
    label: &'static str,
    /// The element id the control reports, and the prefix of its node names.
    /// Spelled out rather than derived because a combo's element id must be
    /// `&'static` — and because it must *not* collide with the Preferences
    /// tab's row for the same setting, which the label key alone would.
    element: &'static str,
    /// The setting this row binds.
    setting: &'static str,
    /// The scope a user edit writes to.
    scope: Scope,
    /// Whether the setting is only read at start-up, so the row carries the
    /// shared restart note (the Preferences tab's row for it carries the same).
    /// The note is all this window adds: it has no OK to raise a notice on.
    restart: bool,
    /// The control that draws it.
    control: PhotoControl,
}

/// A heading over a run of rows.
struct PhotoSection {
    /// The heading's Fluent key.
    heading: &'static str,
    /// The rows under it.
    rows: &'static [PhotoRow],
}

/// One tab of the window.
struct PhotoTab {
    /// The tab label's Fluent key.
    label: &'static str,
    /// The tab's slug, used in its panel's [`Name`].
    slug: &'static str,
    /// Content built above the sections that is not a settings row — the
    /// environment tab's live controls. The `&str` is the seed label the preset
    /// combos open showing.
    prologue: Option<fn(&mut Commands, Entity, &str, f32)>,
    /// The tab's sections, in order.
    sections: &'static [PhotoSection],
}

/// The window's tabs, in order.
///
/// The set is the reference's, minus the tabs whose contents this viewer does
/// not have: its *Aids* tab is the Advanced-menu render toggles plus a
/// statistics strip, and its *Cam* tab is the camera / joystick window
/// (`viewer-camera-controls-window`), both of which are their own tasks. What is
/// here is every render knob the store actually declares.
static PHOTO_TABS: &[PhotoTab] = &[
    PhotoTab {
        label: "phototools-tab-environment",
        slug: "environment",
        prologue: Some(build_environment_prologue),
        sections: &[PhotoSection {
            heading: "preferences-section-reflections",
            rows: &[
                PhotoRow {
                    label: "preferences-row-probe-dynamic",
                    element: "phototools:probe-dynamic",
                    setting: crate::probes::PROBE_DYNAMIC_SETTING,
                    scope: Scope::Global,
                    restart: false,
                    control: PhotoControl::Check,
                },
                PhotoRow {
                    label: "preferences-row-mirrors",
                    element: "phototools:mirrors",
                    setting: crate::probes::RENDER_MIRRORS_SETTING,
                    scope: Scope::Global,
                    restart: false,
                    control: PhotoControl::Check,
                },
                PhotoRow {
                    label: "preferences-row-mirror-resolution",
                    element: "phototools:mirror-resolution",
                    setting: crate::probes::HERO_RESOLUTION_SETTING,
                    scope: Scope::Global,
                    restart: true,
                    control: PhotoControl::Combo(
                        crate::preferences_graphics::mirror_resolution_options,
                    ),
                },
                PhotoRow {
                    label: "preferences-row-mirror-update-rate",
                    element: "phototools:mirror-update-rate",
                    setting: crate::probes::HERO_UPDATE_RATE_SETTING,
                    scope: Scope::Global,
                    restart: false,
                    control: PhotoControl::Combo(
                        crate::preferences_graphics::mirror_update_rate_options,
                    ),
                },
            ],
        }],
    },
    PhotoTab {
        label: "phototools-tab-shadows",
        slug: "shadows",
        prologue: None,
        sections: &[PhotoSection {
            heading: "preferences-section-shadows",
            rows: &[
                PhotoRow {
                    label: "preferences-row-shadow-detail",
                    element: "phototools:shadow-detail",
                    setting: crate::preferences_graphics::SETTING_SHADOW_DETAIL,
                    scope: Scope::Global,
                    restart: false,
                    control: PhotoControl::Combo(
                        crate::preferences_graphics::shadow_detail_options,
                    ),
                },
                PhotoRow {
                    label: "preferences-row-shadow-map-size",
                    element: "phototools:shadow-map-size",
                    setting: crate::preferences_graphics::SETTING_SHADOW_MAP_SIZE,
                    scope: Scope::Global,
                    restart: false,
                    control: PhotoControl::Combo(
                        crate::preferences_graphics::shadow_map_size_options,
                    ),
                },
                PhotoRow {
                    label: "preferences-row-shadow-cascades",
                    element: "phototools:shadow-cascades",
                    setting: crate::preferences_graphics::SETTING_SHADOW_CASCADES,
                    scope: Scope::Global,
                    restart: false,
                    control: PhotoControl::Slider {
                        min: 1.0,
                        max: 4.0,
                        step: 1.0,
                        integer: true,
                        spin: None,
                    },
                },
            ],
        }],
    },
    PhotoTab {
        label: "phototools-tab-look",
        slug: "look",
        prologue: None,
        sections: &[
            PhotoSection {
                heading: "preferences-section-tonemap",
                rows: &[
                    PhotoRow {
                        label: "preferences-row-tonemap-type",
                        element: "phototools:tonemap-type",
                        setting: crate::tonemap::SETTING_TONEMAP_TYPE,
                        scope: Scope::Global,
                        restart: false,
                        control: PhotoControl::Combo(
                            crate::preferences_graphics::tonemap_type_options,
                        ),
                    },
                    PhotoRow {
                        label: "preferences-row-tonemap-mix",
                        element: "phototools:tonemap-mix",
                        setting: crate::tonemap::SETTING_TONEMAP_MIX,
                        scope: Scope::Global,
                        restart: false,
                        control: PhotoControl::Slider {
                            min: 0.0,
                            max: 1.0,
                            step: crate::preferences_graphics::TONEMAP_MIX_STEP,
                            integer: false,
                            spin: Some(SpinStep::new(0.001, 0.0, 1.0, 3)),
                        },
                    },
                    PhotoRow {
                        label: "preferences-row-exposure",
                        element: "phototools:exposure",
                        setting: crate::tonemap::SETTING_EXPOSURE,
                        scope: Scope::Global,
                        restart: false,
                        control: PhotoControl::Slider {
                            min: crate::preferences_graphics::EXPOSURE_MIN,
                            max: crate::preferences_graphics::EXPOSURE_MAX,
                            step: crate::preferences_graphics::EXPOSURE_STEP,
                            integer: false,
                            spin: Some(SpinStep::new(0.01, 0.0, 10.0, 2)),
                        },
                    },
                    PhotoRow {
                        label: "preferences-row-dynamic-exposure",
                        element: "phototools:dynamic-exposure",
                        setting: crate::exposure::SETTING_ENABLED,
                        scope: Scope::Global,
                        restart: false,
                        control: PhotoControl::Check,
                    },
                    PhotoRow {
                        label: "preferences-row-auto-adjust-legacy",
                        element: "phototools:auto-adjust-legacy",
                        setting: crate::exposure::SETTING_AUTO_ADJUST_LEGACY,
                        scope: Scope::Global,
                        restart: false,
                        control: PhotoControl::Check,
                    },
                ],
            },
            PhotoSection {
                heading: "preferences-section-glow",
                rows: &[
                    PhotoRow {
                        label: "preferences-row-glow",
                        element: "phototools:glow",
                        setting: crate::glow::SETTING_ENABLED,
                        scope: Scope::Global,
                        restart: false,
                        control: PhotoControl::Check,
                    },
                    PhotoRow {
                        label: "preferences-row-glow-strength",
                        element: "phototools:glow-strength",
                        setting: crate::glow::SETTING_STRENGTH,
                        scope: Scope::Global,
                        restart: false,
                        control: PhotoControl::Slider {
                            min: 0.0,
                            max: crate::preferences_graphics::GLOW_STRENGTH_MAX,
                            step: crate::preferences_graphics::GLOW_STRENGTH_STEP,
                            integer: false,
                            spin: Some(SpinStep::new(0.000_01, 0.0, 10.0, 5)),
                        },
                    },
                    PhotoRow {
                        label: "preferences-row-glow-width",
                        element: "phototools:glow-width",
                        setting: crate::glow::SETTING_WIDTH,
                        scope: Scope::Global,
                        restart: false,
                        control: PhotoControl::Slider {
                            min: 0.0,
                            max: crate::preferences_graphics::GLOW_WIDTH_MAX,
                            step: crate::preferences_graphics::GLOW_WIDTH_STEP,
                            integer: false,
                            spin: Some(SpinStep::new(0.001, 0.0, 5000.0, 3)),
                        },
                    },
                    PhotoRow {
                        label: "preferences-row-glow-iterations",
                        element: "phototools:glow-iterations",
                        setting: crate::glow::SETTING_ITERATIONS,
                        scope: Scope::Global,
                        restart: false,
                        control: PhotoControl::Slider {
                            min: crate::preferences_graphics::GLOW_ITERATIONS_MIN,
                            max: crate::preferences_graphics::GLOW_ITERATIONS_MAX,
                            step: 1.0,
                            integer: true,
                            spin: Some(SpinStep::new(1.0, 0.0, 500.0, 0)),
                        },
                    },
                ],
            },
        ],
    },
    PhotoTab {
        label: "phototools-tab-general",
        slug: "general",
        prologue: None,
        sections: &[
            PhotoSection {
                heading: "preferences-section-render-quality",
                rows: &[
                    PhotoRow {
                        label: "preferences-row-render-quality",
                        element: "phototools:render-quality",
                        setting: crate::preferences_graphics::SETTING_RENDER_QUALITY,
                        scope: Scope::Global,
                        restart: false,
                        control: PhotoControl::QualityTier,
                    },
                    PhotoRow {
                        label: "preferences-row-draw-distance",
                        element: "phototools:draw-distance",
                        setting: crate::session::SETTING_DRAW_DISTANCE,
                        scope: Scope::Global,
                        restart: false,
                        control: PhotoControl::Slider {
                            min: 32.0,
                            max: 1024.0,
                            step: 8.0,
                            integer: true,
                            spin: Some(SpinStep::new(8.0, 32.0, 1024.0, 0)),
                        },
                    },
                    PhotoRow {
                        label: "preferences-row-lod-factor",
                        element: "phototools:lod-factor",
                        setting: crate::render_priority::SETTING_LOD_FACTOR,
                        scope: Scope::Global,
                        restart: false,
                        control: PhotoControl::Slider {
                            min: crate::render_priority::LOD_FACTOR_MIN,
                            max: crate::render_priority::LOD_FACTOR_MAX,
                            step: crate::preferences_graphics::LOD_FACTOR_STEP,
                            integer: false,
                            // The reference shows no decimals, but the factor
                            // is fractional (1.125): three keep a step from
                            // rounding it to a whole number.
                            spin: Some(SpinStep::new(1.0, 0.0, 8.0, 3)),
                        },
                    },
                    PhotoRow {
                        label: "preferences-row-max-particles",
                        element: "phototools:max-particles",
                        setting: crate::particles::SETTING_MAX_PARTICLES,
                        scope: Scope::Global,
                        restart: false,
                        control: PhotoControl::Slider {
                            min: 0.0,
                            max: 8192.0,
                            step: 256.0,
                            integer: true,
                            spin: Some(SpinStep::new(1.0, 0.0, 10_000.0, 0)),
                        },
                    },
                ],
            },
            PhotoSection {
                heading: "preferences-section-avatar-complexity",
                rows: &[
                    PhotoRow {
                        label: "preferences-row-avatar-max-complexity",
                        element: "phototools:avatar-max-complexity",
                        setting: crate::avatar_complexity::SETTING_MAX_COMPLEXITY,
                        scope: Scope::Global,
                        restart: false,
                        control: PhotoControl::Slider {
                            min: 0.0,
                            max: crate::avatar_complexity::MAX_COMPLEXITY_SLIDER_MAX,
                            step: crate::avatar_complexity::MAX_COMPLEXITY_SLIDER_STEP,
                            integer: true,
                            spin: None,
                        },
                    },
                    PhotoRow {
                        label: "preferences-row-avatar-complexity-mode",
                        element: "phototools:avatar-complexity-mode",
                        setting: crate::avatar_complexity::SETTING_COMPLEXITY_MODE,
                        scope: Scope::Global,
                        restart: false,
                        control: PhotoControl::Combo(
                            crate::preferences_graphics::complexity_mode_options,
                        ),
                    },
                    // Per avatar, like the setting itself: whose friends are
                    // drawn is not a property of the machine.
                    PhotoRow {
                        label: "quick-prefs-friends-only",
                        element: "phototools:friends-only",
                        setting: crate::derender::SETTING_FRIENDS_ONLY,
                        scope: Scope::Account,
                        restart: false,
                        control: PhotoControl::Check,
                    },
                ],
            },
            PhotoSection {
                heading: "preferences-section-display",
                rows: &[
                    PhotoRow {
                        label: "preferences-row-vsync",
                        element: "phototools:vsync",
                        setting: crate::preferences_graphics::SETTING_VSYNC,
                        scope: Scope::Global,
                        restart: false,
                        control: PhotoControl::Check,
                    },
                    PhotoRow {
                        label: "preferences-row-limit-framerate",
                        element: "phototools:limit-framerate",
                        setting: crate::preferences_graphics::SETTING_LIMIT_FRAMERATE,
                        scope: Scope::Global,
                        restart: false,
                        control: PhotoControl::Check,
                    },
                    PhotoRow {
                        label: "preferences-row-fps-limit",
                        element: "phototools:fps-limit",
                        setting: crate::preferences_graphics::SETTING_FPS_LIMIT,
                        scope: Scope::Global,
                        restart: false,
                        control: PhotoControl::Slider {
                            min: crate::preferences_graphics::FPS_LIMIT_MIN,
                            max: crate::preferences_graphics::FPS_LIMIT_MAX,
                            step: crate::preferences_graphics::FPS_LIMIT_STEP,
                            integer: true,
                            spin: None,
                        },
                    },
                ],
            },
        ],
    },
];

// ---------------------------------------------------------------------------
// The environment tab's live controls.
// ---------------------------------------------------------------------------

/// The preset-group combo's options, in order: the three groups the World ▸
/// Environment menu offers. There is no *shared* row — un-pinning is the
/// **Shared Environment** button below, which is what the reference's own
/// Phototools offers and what keeps the combo a pure "which library".
const ENV_GROUP_KEYS: [&str; 3] = [
    "quick-prefs-env-daycycle",
    "quick-prefs-env-legacy",
    "quick-prefs-env-modern",
];

/// The element id of the preset-group combo.
const ENV_GROUP_ELEMENT: &str = "phototools:env-group";

/// The four times of day, in button order, with their labels.
const ENV_TIMES: [(FixedSky, &str); 4] = [
    (FixedSky::Sunrise, "quick-prefs-time-sunrise"),
    (FixedSky::Midday, "quick-prefs-time-midday"),
    (FixedSky::Sunset, "quick-prefs-time-sunset"),
    (FixedSky::Midnight, "quick-prefs-time-midnight"),
];

/// The [`FixedEnvironment`] a (group index, time) pair pins.
const fn fixed_for(group_index: usize, sky: FixedSky) -> FixedEnvironment {
    match group_index {
        1 => FixedEnvironment::Legacy(sky),
        2 => FixedEnvironment::Modern(sky),
        // Index 0 and any out-of-range value: the region's own day cycle,
        // frozen at that time.
        _ => FixedEnvironment::DayCycle(sky),
    }
}

/// The group-combo index a pinned environment sits in.
const fn group_index_of(fixed: FixedEnvironment) -> usize {
    match fixed {
        FixedEnvironment::DayCycle(_) => 0,
        FixedEnvironment::Legacy(_) => 1,
        FixedEnvironment::Modern(_) => 2,
    }
}

/// The time of day a pinned environment is frozen at. `FixedEnvironment::time`
/// says the same thing and is private to its own crate; it is one match either
/// way, and this one is the half of the pair [`group_index_of`] is the other of.
const fn time_of(fixed: FixedEnvironment) -> FixedSky {
    match fixed {
        FixedEnvironment::DayCycle(sky)
        | FixedEnvironment::Legacy(sky)
        | FixedEnvironment::Modern(sky) => sky,
    }
}

/// The preset-group combo's anchor.
#[derive(Component, Debug, Clone, Copy)]
struct PhotoEnvGroupCombo;

/// A time-of-day button, tagged with the time it pins.
#[derive(Component, Debug, Clone, Copy)]
struct PhotoTimeButton(FixedSky);

/// The **Shared Environment** button: drop the local environment entirely.
#[derive(Component, Debug, Clone, Copy)]
struct PhotoSharedButton;

/// The **Personal Lighting…** button.
#[derive(Component, Debug, Clone, Copy)]
struct PhotoPersonalLightingButton;

/// The **Pause Clouds** toggle, lit while the clouds hold still — the same
/// switch as World ▸ Environment ▸ Pause Clouds.
#[derive(Debug, Component)]
struct PhotoPauseCloudsButton;

/// Marks every control `@setenv` and `@setsphere` take away, so one system
/// greys and refuses them together.
#[derive(Component, Debug, Clone, Copy)]
struct PhotoEnvGated;

/// The sun-and-moon scrubber's element prefix — the `scope` the shared
/// trackball / slider pairing systems in `sl_viewer_environment::rows` match on,
/// so this window's pair never drives Personal Lighting's.
const AIM_ELEMENT: &str = "phototools-aim";

/// One of the four angle sliders, tagged with the knob it writes.
#[derive(Component, Debug, Clone, Copy)]
struct PhotoAimSliderRow(SkyKnob);

/// The sky the scrubber is editing.
///
/// A buffer rather than writing straight through, for the same reason Personal
/// Lighting keeps one: a slider writes **one** field of a `SkySettings`, so
/// something has to hold the other forty between drags.
#[derive(Resource, Debug, Default)]
struct PhotoAimEdit {
    /// The captured sky, once the window has been open with an environment.
    sky: Option<Box<SkySettings>>,
    /// The buffer has an edit the environment has not been given yet.
    dirty: bool,
    /// The widgets must be re-seeded from the buffer.
    reseed: bool,
    /// The next environment change is this window's **own** push, so the capture
    /// pass must not read it back as news.
    ///
    /// Without this the recapture would run on the frame after every drag frame
    /// and reseed the trackball from the sky it had just written — and that
    /// round trip is lossy exactly where it hurts: a body at a pole has no
    /// azimuth stored in its rotation, so the compass would be handed back a
    /// zero nobody typed. The same trap Personal Lighting's reseed-on-request
    /// design avoids by never reseeding during a drag.
    ours: bool,
}

/// Build the environment tab's live controls: which preset library, the four
/// times of day, the way back to the region's environment, the door to the full
/// local override, the three settings-asset tracks, and the sun-and-moon
/// scrubber.
///
/// `seed` is the label the three preset combos open showing, before the
/// inventory walk has filled them.
fn build_environment_prologue(commands: &mut Commands, panel: Entity, seed: &str, font_size: f32) {
    spawn_section(commands, panel, "phototools-section-fixed-sky", font_size);

    let group_row = commands
        .spawn((
            row_node(),
            Name::new("phototools:row:env-group"),
            ChildOf(panel),
        ))
        .id();
    let _caption = spawn_label(commands, group_row, "phototools-env-group", font_size);
    let labels: Vec<String> = ENV_GROUP_KEYS.iter().map(|key| (*key).to_owned()).collect();
    let group = spawn_combo(
        commands,
        group_row,
        &ComboSpec {
            element: ENV_GROUP_ELEMENT,
            labels: &labels,
            active: 0,
            tab_index: 0,
            font_size,
            translate_labels: true,
        },
    );
    commands
        .entity(group)
        .insert((PhotoEnvGroupCombo, PhotoEnvGated));

    // The four times, wrapping rather than clipping: four translated words at a
    // large UI font do not fit one 400 px line, and the window is meant to be
    // narrow.
    let times = commands
        .spawn((
            Node {
                flex_wrap: FlexWrap::Wrap,
                ..row(Val::Px(6.0))
            },
            Name::new("phototools:row:env-times"),
            ChildOf(panel),
        ))
        .id();
    for (sky, label) in ENV_TIMES {
        let button = spawn_photo_button(commands, times, label, "env-time", font_size);
        commands
            .entity(button)
            .insert((PhotoTimeButton(sky), PhotoEnvGated))
            .observe(on_time_button);
    }

    let actions = commands
        .spawn((
            Node {
                flex_wrap: FlexWrap::Wrap,
                ..row(Val::Px(6.0))
            },
            Name::new("phototools:row:env-actions"),
            ChildOf(panel),
        ))
        .id();
    let shared = spawn_photo_button(
        commands,
        actions,
        "phototools-env-shared",
        "env-shared",
        font_size,
    );
    commands
        .entity(shared)
        .insert((PhotoSharedButton, PhotoEnvGated))
        .observe(on_shared_button);
    let personal = spawn_photo_button(
        commands,
        actions,
        "phototools-personal-lighting",
        "personal-lighting",
        font_size,
    );
    commands
        .entity(personal)
        .insert((PhotoPersonalLightingButton, PhotoEnvGated))
        .observe(on_personal_lighting_button);
    let pause = spawn_photo_button(
        commands,
        actions,
        "phototools-pause-clouds",
        "pause-clouds",
        font_size,
    );
    commands
        .entity(pause)
        .insert((PhotoPauseCloudsButton, PhotoEnvGated))
        .observe(on_pause_clouds_button);

    // The three settings-asset tracks, from the same shared rows the Quick
    // Preferences panel hosts — a different `PresetHost`, the same lists.
    spawn_section(commands, panel, "phototools-section-presets", font_size);
    crate::quick_prefs_environment::spawn_preset_rows(
        commands,
        panel,
        &crate::quick_prefs_environment::PHOTOTOOLS_HOST,
        0,
        seed,
        font_size,
    );

    // The sun and the moon, each a trackball over its two angle sliders.
    spawn_section(commands, panel, "phototools-section-sun-moon", font_size);
    let bodies = commands
        .spawn((
            Node {
                flex_wrap: FlexWrap::Wrap,
                ..row(Val::Px(12.0))
            },
            Name::new("phototools:row:aim"),
            ChildOf(panel),
        ))
        .id();
    let mut tab = 0;
    for knobs in AimKnobs::ALL {
        let column = commands
            .spawn((
                Node {
                    ..column(Val::Px(4.0))
                },
                ChildOf(bodies),
            ))
            .id();
        let trackball =
            spawn_trackball_row(commands, column, AIM_ELEMENT, *knobs, &mut tab, font_size);
        commands
            .entity(trackball)
            .insert(PhotoEnvGated)
            .observe(on_photo_trackball_aim);
        for knob in [knobs.azimuth, knobs.elevation] {
            let slider = spawn_env_slider_row(
                commands,
                column,
                AIM_ELEMENT,
                knob.slug(),
                KnobScale {
                    range: knob.range(),
                    decimals: knob.decimals(),
                },
                &mut tab,
                font_size,
            );
            commands
                .entity(slider)
                .insert((PhotoAimSliderRow(knob), PhotoEnvGated))
                .observe(on_photo_aim_slider);
            tag_aim_slider(commands, slider, AIM_ELEMENT, knob);
        }
    }
}

/// Observer: pin the selected library's sky at this button's time of day.
fn on_time_button(
    activate: On<Activate>,
    buttons: Query<(&PhotoTimeButton, Has<InteractionDisabled>)>,
    groups: Query<&ComboSelection, With<PhotoEnvGroupCombo>>,
    environment: Option<ResMut<EnvironmentState>>,
    settings: Option<Res<ViewerSettings>>,
) {
    let Ok((button, disabled)) = buttons.get(activate.entity) else {
        return;
    };
    // Bevy's `InteractionDisabled` only tells the a11y tree; refusing the press
    // is this observer's job.
    if disabled {
        return;
    }
    let Some(mut environment) = environment else {
        return;
    };
    let group = groups.single().map_or(0, |selection| selection.active);
    let wanted = fixed_for(group, button.0);
    // Picking what is already pinned un-pins it, when the user asked for that
    // (`EnvironmentRepeatedTogglesShared`) — the same choke point the menu uses,
    // so the two surfaces cannot disagree about what a second press does.
    let fixed = if crate::environment::repeated_toggles_shared(settings.as_deref())
        && environment.fixed() == Some(wanted)
    {
        None
    } else {
        Some(wanted)
    };
    environment.set_fixed(fixed);
}

/// Observer: drop the local environment and go back to the region's.
fn on_shared_button(
    activate: On<Activate>,
    buttons: Query<Has<InteractionDisabled>, With<PhotoSharedButton>>,
    environment: Option<ResMut<EnvironmentState>>,
) {
    let Ok(disabled) = buttons.get(activate.entity) else {
        return;
    };
    if disabled {
        return;
    }
    if let Some(mut environment) = environment {
        environment.set_fixed(None);
    }
}

/// Observer: open (or close) the Personal Lighting window.
fn on_personal_lighting_button(
    activate: On<Activate>,
    buttons: Query<Has<InteractionDisabled>, With<PhotoPersonalLightingButton>>,
    floaters: Query<(Entity, &Floater)>,
    mut panels: Query<&mut UiPanelShown>,
) {
    let Ok(disabled) = buttons.get(activate.entity) else {
        return;
    };
    if disabled {
        return;
    }
    toggle_floater(&floaters, &mut panels, PERSONAL_LIGHTING_FLOATER_ID);
}

/// Observer: hold the clouds still, or let them drift again.
fn on_pause_clouds_button(
    activate: On<Activate>,
    buttons: Query<Has<InteractionDisabled>, With<PhotoPauseCloudsButton>>,
    environment: Option<ResMut<EnvironmentState>>,
) {
    let Ok(disabled) = buttons.get(activate.entity) else {
        return;
    };
    if disabled {
        return;
    }
    if let Some(mut environment) = environment {
        let paused = environment.cloud_scroll_paused();
        environment.set_cloud_scroll_paused(!paused);
    }
}

/// Keep the environment controls showing the environment in force, and refuse
/// them while `@setenv` holds the sky or `@setsphere` draws over it.
///
/// The group combo follows an external pin (the World ▸ Environment menu, a
/// script) because it is the same state; a **local settings asset** — a sky from
/// inventory, which this window cannot describe — leaves the combo where it is
/// and simply lights no time button, which is the honest answer.
fn sync_environment_controls(
    environment: Option<Res<EnvironmentState>>,
    rlv: Option<Res<RlvSession>>,
    mut groups: Query<&mut ComboSelection, With<PhotoEnvGroupCombo>>,
    times: Query<(Entity, &PhotoTimeButton, Has<Checked>)>,
    gated: Query<(Entity, Has<InteractionDisabled>), With<PhotoEnvGated>>,
    pause: Query<(Entity, Has<Checked>), With<PhotoPauseCloudsButton>>,
    mut commands: Commands,
) {
    let allowed = rlv
        .as_deref()
        .is_none_or(|session| can_pick_environment_presets(session.state()));
    let fixed = environment.as_deref().and_then(EnvironmentState::fixed);
    // Pause Clouds is lit while the clouds hold still, whether this button or
    // the menu entry stopped them.
    let paused = environment
        .as_deref()
        .is_some_and(EnvironmentState::cloud_scroll_paused);
    for (entity, lit) in &pause {
        if lit != paused {
            if paused {
                commands.entity(entity).insert(Checked);
            } else {
                commands.entity(entity).remove::<Checked>();
            }
        }
    }
    show_environment_controls(
        allowed,
        fixed,
        groups.single_mut().ok(),
        times.iter(),
        gated.iter(),
        &mut commands,
    );
}

/// Show the environment in force in the controls: grey and refuse every
/// `gated` control unless `allowed`, select `fixed`'s library in the `group`
/// combo, and light the `times` button it is frozen at. The drawing half of
/// [`sync_environment_controls`], shared with the specimen.
fn show_environment_controls<'a>(
    allowed: bool,
    fixed: Option<FixedEnvironment>,
    group: Option<Mut<ComboSelection>>,
    times: impl Iterator<Item = (Entity, &'a PhotoTimeButton, bool)>,
    gated: impl Iterator<Item = (Entity, bool)>,
    commands: &mut Commands,
) {
    for (entity, disabled) in gated {
        if disabled == allowed {
            if allowed {
                commands.entity(entity).remove::<InteractionDisabled>();
            } else {
                commands.entity(entity).insert(InteractionDisabled);
            }
        }
    }

    let mut group_shown = None;
    if let Some(mut group) = group {
        if let Some(fixed) = fixed {
            let index = group_index_of(fixed);
            if group.active != index {
                group.active = index;
            }
        }
        group_shown = Some(group.active);
    }
    for (entity, button, lit) in times {
        let active = fixed.is_some_and(|fixed| time_of(fixed) == button.0)
            && fixed.map(group_index_of) == group_shown;
        // Only the lit half is written here: the preset in force is a toggle
        // that is on, `:checked`. The refused half is the `InteractionDisabled`
        // the loop above already sets, which `.sk-action-button:disabled`
        // selects on — and which comes after `:checked` in the cascade, so a
        // button that is both lit and refused greys.
        if lit != active {
            if active {
                commands.entity(entity).insert(Checked);
            } else {
                commands.entity(entity).remove::<Checked>();
            }
        }
    }
}

/// Capture the sky the scrubber edits: on the window opening, and again
/// whenever the environment changed under it (a time button, the World ▸
/// Environment menu, a region change, a script).
///
/// Re-capturing is what keeps the four sliders honest — they show where the sun
/// *is*, not where it was when the window opened — and the [`PhotoAimEdit::ours`]
/// latch is what stops that honesty from eating the user's own drag.
fn capture_photo_aim(
    floaters: Query<(Entity, &Floater)>,
    shown: Query<Ref<UiPanelShown>>,
    environment: Option<Res<EnvironmentState>>,
    mut edit: ResMut<PhotoAimEdit>,
) {
    let Some(environment) = environment else {
        return;
    };
    let Some(panel) = floater_panel(&floaters, PHOTOTOOLS_FLOATER_ID) else {
        return;
    };
    let Ok(shown) = shown.get(panel) else {
        return;
    };
    if !shown.0 {
        return;
    }
    if edit.ours {
        edit.ours = false;
        return;
    }
    if !shown.is_changed() && !environment.is_changed() {
        return;
    }
    let Some(sky) = environment.sky_at(0.0, day_position(&environment)) else {
        // An environment with no sky frame at all: there is nothing to clone,
        // and inventing one would be a sky nobody asked for. The sliders stay
        // where they are rather than snapping to the bottom of their ranges.
        return;
    };
    edit.sky = Some(Box::new(sky));
    edit.reseed = true;
}

/// Observer: an angle slider moved — clamp it and write its knob.
fn on_photo_aim_slider(
    change: On<ValueChange<f32>>,
    sliders: Query<(&PhotoAimSliderRow, &SliderRange, Has<InteractionDisabled>)>,
    edit: Option<ResMut<PhotoAimEdit>>,
    mut commands: Commands,
) {
    let Ok((row_info, range, disabled)) = sliders.get(change.source) else {
        return;
    };
    if disabled {
        return;
    }
    let clamped = range.clamp(change.value);
    commands.entity(change.source).insert(SliderValue(clamped));
    // No buffer outside the window's own plugin (a gallery specimen): the
    // slider still moves, and there is no sky to write it into.
    let Some(mut edit) = edit else {
        return;
    };
    if let Some(sky) = edit.sky.as_deref_mut() {
        row_info.0.write(sky, clamped);
        edit.dirty = true;
    }
}

/// Observer: a trackball was aimed — write the body's whole direction.
///
/// The two sliders under it are put back in step by the shared `rows` systems,
/// which read the widget's own aim rather than this buffer, so nothing here has
/// to think about what a rotation can and cannot store.
fn on_photo_trackball_aim(
    change: On<ValueChange<Vec2>>,
    trackballs: Query<(&AimTrackball, Has<InteractionDisabled>)>,
    edit: Option<ResMut<PhotoAimEdit>>,
) {
    let Ok((trackball, disabled)) = trackballs.get(change.source) else {
        return;
    };
    // No buffer outside the window's own plugin (a gallery specimen).
    let Some(mut edit) = edit else {
        return;
    };
    if disabled {
        return;
    }
    let aim = TrackballAim {
        azimuth: change.value.x,
        elevation: change.value.y,
    };
    if let Some(sky) = edit.sky.as_deref_mut() {
        trackball.knobs.write(sky, aim);
        edit.dirty = true;
    }
}

/// Seed the four sliders and the two trackballs from the captured sky.
fn reseed_photo_aim(
    mut commands: Commands,
    mut edit: ResMut<PhotoAimEdit>,
    sliders: Query<(Entity, &PhotoAimSliderRow, &SliderRange, &SliderValue)>,
    mut trackballs: Query<(&AimTrackball, &mut TrackballAim)>,
) {
    if !edit.reseed {
        return;
    }
    // The content is built on the window's first open by a deferred builder
    // whose commands land a frame later, so the capture that asked for this can
    // arrive before there is a widget to seed. Hold the request rather than
    // spend it on an empty query.
    if sliders.is_empty() {
        return;
    }
    edit.reseed = false;
    let Some(sky) = edit.sky.as_deref() else {
        return;
    };
    seed_aim(sky, sliders.iter(), trackballs.iter_mut(), &mut commands);
}

/// Seed the angle `sliders` and the `trackballs` from `sky`. The drawing half
/// of [`reseed_photo_aim`], shared with the specimen.
fn seed_aim<'a>(
    sky: &SkySettings,
    sliders: impl Iterator<
        Item = (
            Entity,
            &'a PhotoAimSliderRow,
            &'a SliderRange,
            &'a SliderValue,
        ),
    >,
    trackballs: impl Iterator<Item = (&'a AimTrackball, Mut<'a, TrackballAim>)>,
    commands: &mut Commands,
) {
    // `SliderValue` is immutable, so a new value is *inserted*, and only when it
    // differs — an insert marks the component changed whether or not it carries
    // a new number, and a spurious change would reach the pairing systems as a
    // drag that never happened.
    for (entity, row_info, range, value) in sliders {
        let wanted = range.clamp(row_info.0.read(sky));
        if value.0.to_bits() != wanted.to_bits() {
            commands.entity(entity).insert(SliderValue(wanted));
        }
    }
    // Seeded here rather than left to the pairing systems: those only reach a
    // trackball when a slider *changes*, and a sky whose sun happens to sit at
    // the sliders' current values would leave the marker where it was spawned.
    for (trackball, mut aim) in trackballs {
        if trackball.scope != AIM_ELEMENT {
            continue;
        }
        let wanted = trackball.knobs.read(sky);
        if *aim != wanted {
            *aim = wanted;
        }
    }
}

/// Push the scrubbed sky into the local environment layer.
///
/// Only when something was actually dragged: merely *opening* this window must
/// not pin a local sky over the region's, which is the one behaviour that would
/// make a photographer's quick look change the shot.
fn push_photo_aim(mut edit: ResMut<PhotoAimEdit>, environment: Option<ResMut<EnvironmentState>>) {
    if !edit.dirty {
        return;
    }
    let Some(mut environment) = environment else {
        return;
    };
    let Some(sky) = edit.sky.clone() else {
        return;
    };
    edit.dirty = false;
    edit.ours = true;
    // No asset id: this sky is the user's own edit, and no inventory row names
    // it — a preset list must not claim one is in force.
    environment.set_local_instant(EnvironmentAsset::Sky(sky), None);
}

// ---------------------------------------------------------------------------
// The plugin.
// ---------------------------------------------------------------------------

/// Owns the Phototools window: the floater chrome and deferred content, the
/// environment controls, and the control visuals.
#[derive(Debug, Clone, Copy, Default)]
pub struct PhototoolsPlugin;

impl Plugin for PhototoolsPlugin {
    fn build(&self, app: &mut App) {
        // The shared trackball / slider pairing systems, and the readout sync
        // every environment slider uses. Guarded because Personal Lighting and
        // the two settings editors add it too, and the first one wins.
        if !app.is_plugin_added::<RowsPlugin>() {
            app.add_plugins(RowsPlugin);
        }
        app.init_resource::<PhotoAimEdit>()
            .add_systems(
                Startup,
                spawn_phototools_floater.after(UiScaffoldSystems::SpawnRoot),
            )
            .add_systems(Update, sync_environment_controls)
            // Chained, and push first: the push is what sets the `ours` latch
            // the capture consumes in the same frame, so a drag never reads its
            // own write back through the lossy rotation round trip.
            .add_systems(
                Update,
                (push_photo_aim, capture_photo_aim, reseed_photo_aim).chain(),
            );
    }
}

/// The window's [`FloaterSpec`] — shared with the `FLOATERS` registry, so the
/// swept window is the one the viewer spawns.
#[must_use]
pub fn phototools_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: PHOTOTOOLS_FLOATER_ID,
        title: "Phototools".to_owned(),
        position: Vec2::new(80.0, 40.0),
        // A definite rect, the scroll-list carve-out from the content-driven
        // convention: each tab's panel scrolls, and a panel can only scroll
        // inside a box with a height of its own. Narrow and tall on purpose —
        // this window lives down one side of the screen while the shot is
        // composed in the rest of it. Tall enough that the Environment tab
        // shows whole, and placed high enough that it still fits a 1280×800
        // laptop.
        default_size: Some(Vec2::new(424.0, 680.0)),
        min_size: Some(Vec2::new(300.0, 320.0)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// Startup: spawn the chrome hidden, with the content deferred to first open.
fn spawn_phototools_floater(mut commands: Commands, root: Res<UiRoot>) {
    let handle = spawn_floater(&mut commands, root.0, phototools_floater_spec());
    commands
        .entity(handle.title_text)
        .insert(Translated::new("phototools-title"));
    let builder = commands.register_system(build_phototools_content);
    commands
        .entity(handle.root)
        .insert(DeferredFloaterContent { builder, handle });
}

/// First-open content build: the tab container, one panel per [`PHOTO_TABS`]
/// entry, each filled from the table.
fn build_phototools_content(
    In(handle): In<FloaterHandle>,
    mut commands: Commands,
    settings: Option<Res<ViewerSettings>>,
    translator: crate::i18n::Translator,
) {
    let seed = translator.get(crate::quick_prefs_environment::KEY_REGION_DEFAULT);
    spawn_phototools_body(
        &mut commands,
        handle.content,
        settings.as_deref(),
        &seed,
        FONT,
    );
}

/// Build the window's content into `slot`: the tab container, one panel per
/// [`PHOTO_TABS`] entry, each filled from the table with the rows `settings`
/// can bind (every row, with no store). `seed` is the preset combos' opening
/// label. Shared by the live floater and its specimen.
fn spawn_phototools_body(
    commands: &mut Commands,
    slot: Entity,
    settings: Option<&ViewerSettings>,
    seed: &str,
    font_size: f32,
) {
    let content = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                min_height: Val::Px(0.0),
                ..column(Val::Px(ROW_GAP))
            },
            Name::new("phototools:content"),
            ChildOf(slot),
        ))
        .id();

    let labels: Vec<String> = PHOTO_TABS.iter().map(|tab| tab.label.to_owned()).collect();
    let tabs = spawn_tab_container(
        commands,
        content,
        &TabSpec {
            element: "phototools-tabs",
            placement: TabPlacement::BlockStart,
            labels: &labels,
            active: 0,
            tab_index: 0,
            font_size,
            strip_width: None,
            ellipsis: DEFAULT_ELLIPSIS,
            translate_labels: true,
            names: &[],
        },
    );
    fill_tab_container(commands, TabPlacement::BlockStart, &tabs);
    for (tab, panel) in PHOTO_TABS.iter().zip(tabs.panels.iter().copied()) {
        commands
            .entity(panel)
            .insert(Name::new(format!("phototools:tab:{}", tab.slug)));
        if let Some(prologue) = tab.prologue {
            prologue(commands, panel, seed, font_size);
        }
        for section in tab.sections {
            spawn_section(commands, panel, section.heading, font_size);
            for row_def in section.rows {
                if bindable(settings, row_def) {
                    spawn_row(commands, panel, row_def, font_size);
                }
            }
        }
    }
}

/// Whether a row's setting is declared with a type its control can drive.
///
/// A row that names a setting the store has never heard of, or draws a checkbox
/// over a number, is skipped with a warning rather than bound to nothing — the
/// quick-preferences guard, kept because the same class of mistake is possible
/// here (a setting renamed in its own crate, a row moved between control kinds).
/// A unit test makes it a build-time failure for the shipped table; this is the
/// runtime backstop. With no store at all — the gallery app — every row is
/// admitted so the specimen has something to draw.
fn bindable(settings: Option<&ViewerSettings>, row_def: &PhotoRow) -> bool {
    let Some(settings) = settings else {
        return true;
    };
    let Some(declaration) = settings.store().declaration(row_def.setting) else {
        warn!(
            "phototools: setting {} is not declared; skipping its row",
            row_def.setting
        );
        return false;
    };
    let kind = declaration.kind();
    let ok = match row_def.control {
        PhotoControl::Check => kind == SettingKind::Bool,
        PhotoControl::Slider { .. } => {
            matches!(kind, SettingKind::F32 | SettingKind::I32 | SettingKind::U32)
        }
        PhotoControl::Combo(_) | PhotoControl::QualityTier => {
            matches!(kind, SettingKind::I32 | SettingKind::U32)
        }
    };
    if !ok {
        warn!(
            "phototools: setting {} is {kind:?}, which its control cannot drive; skipping its row",
            row_def.setting
        );
    }
    ok
}

/// The binding a row writes through, at its declared scope.
fn row_binding(row_def: &PhotoRow) -> SettingBinding {
    match row_def.scope {
        Scope::Account => SettingBinding::account(row_def.setting),
        Scope::Global => SettingBinding::global(row_def.setting),
    }
}

/// Spawn one row of the table.
fn spawn_row(commands: &mut Commands, parent: Entity, row_def: &PhotoRow, font_size: f32) {
    match row_def.control {
        PhotoControl::Check => spawn_check_row(commands, parent, row_def, font_size),
        PhotoControl::Slider {
            min,
            max,
            step,
            integer,
            spin,
        } => spawn_slider_row(
            commands,
            parent,
            row_def,
            SliderShape {
                min,
                max,
                step,
                integer,
                spin,
            },
            font_size,
        ),
        PhotoControl::Combo(options) => {
            spawn_combo_row(commands, parent, row_def, &options(), false, font_size);
        }
        PhotoControl::QualityTier => spawn_combo_row(
            commands,
            parent,
            row_def,
            &crate::preferences_graphics::quality_options(),
            true,
            font_size,
        ),
    }
}

/// A label + control row node.
fn row_node() -> Node {
    Node {
        align_items: AlignItems::Center,
        justify_content: JustifyContent::SpaceBetween,
        width: Val::Percent(100.0),
        // The control drops under its label when the two do not fit the
        // narrow window at a large UI font or in a long language.
        flex_wrap: FlexWrap::Wrap,
        row_gap: Val::Px(4.0),
        ..row(Val::Px(ROW_GAP))
    }
}

/// Spawn a section heading.
fn spawn_section(commands: &mut Commands, parent: Entity, key: &'static str, font_size: f32) {
    commands.spawn((
        Text::default(),
        Translated::new(key),
        UiFont::Sans.at(section_font(font_size)),
        text_role(SECTION_COLOR),
        Name::new(format!("phototools:section:{key}")),
        ChildOf(parent),
    ));
}

/// Spawn a row's translated label.
fn spawn_label(
    commands: &mut Commands,
    parent: Entity,
    key: &'static str,
    font_size: f32,
) -> Entity {
    ui_spawn::spawn_label(commands, parent, UiLabel::key(key), LABEL_COLOR, font_size)
}

/// Spawn a checkbox row.
fn spawn_check_row(commands: &mut Commands, parent: Entity, row_def: &PhotoRow, font_size: f32) {
    // No row-shell label here: the caption is the widget's own, so that clicking
    // it toggles (a sibling label is not part of the checkbox and would be
    // inert), and so that the box leads the caption the way the reference's
    // `<check_box label="…" left="3">` does — which is also what keeps a column
    // of boxes aligned whatever the captions' lengths.
    let row_entity = spawn_row_node(commands, parent, row_def);
    let checkbox = spawn_checkbox(
        commands,
        row_entity,
        &CheckboxSpec {
            element: row_def.element,
            label: row_def.label.to_owned(),
            tab_index: 0,
            font_size,
            translate_label: true,
        },
    );
    commands
        .entity(checkbox.checkbox)
        .insert(bound_checkbox(row_binding(row_def)));
    finish_row(commands, row_entity, row_def, font_size);
}

/// What a slider row draws: its range and step, how its readout shows the
/// value, and the reference spinner that takes the readout's place.
#[derive(Debug, Clone, Copy)]
struct SliderShape {
    /// The slider's inclusive minimum.
    min: f32,
    /// The slider's inclusive maximum.
    max: f32,
    /// The slider's step.
    step: f32,
    /// Whether the readout shows whole numbers.
    integer: bool,
    /// The spinner beside the slider, in place of the readout.
    spin: Option<SpinStep>,
}

/// A phototools spinner's field width, in `"0"`-glyph advances.
const SPIN_FIELD_GLYPHS: f32 = 7.0;

/// Spawn a slider row: the slider, then its readout — or the reference's
/// spinner, bound to the same setting, so dragging, typing and stepping all
/// move one value.
fn spawn_slider_row(
    commands: &mut Commands,
    parent: Entity,
    row_def: &PhotoRow,
    shape: SliderShape,
    font_size: f32,
) {
    let SliderShape {
        min,
        max,
        step,
        integer,
        spin,
    } = shape;
    let row_entity = spawn_row_shell(commands, parent, row_def, font_size);
    // A trailing group keeps the slider and its spinner together, so the label
    // sits at the leading edge and the control at the trailing one.
    let group = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                flex_shrink: 0.0,
                ..row(Val::Px(6.0))
            },
            ChildOf(row_entity),
        ))
        .id();
    let format = if integer {
        SliderFormat::Decimal(0)
    } else {
        SliderFormat::for_step(step)
    };
    // The spinner, when there is one, is the value's readout — one a user can
    // type into — so the slider shows only its bounds beside it.
    let labels = if spin.is_some() {
        SliderLabels::bounds_only(format)
    } else {
        SliderLabels::beside(format)
    };
    let track = spawn_slider(
        commands,
        group,
        slider_style(font_size),
        0,
        0.0,
        labels,
        bound_slider(
            row_binding(row_def),
            SliderRange::new(min, max),
            SliderStep(step),
        ),
    );
    commands
        .entity(track)
        .insert(Name::new(format!("{}:slider", row_def.element)));
    if let Some(spin) = spin {
        let kind = if spin.decimals > 0 {
            TextInputKind::Float
        } else if spin.min < 0.0 {
            TextInputKind::Integer
        } else {
            TextInputKind::NonNegativeInteger
        };
        let field = spawn_spinner(
            commands,
            group,
            &SpinnerSpec {
                input: TextInputSpec {
                    font_size,
                    width_glyphs: SPIN_FIELD_GLYPHS,
                    ..TextInputSpec::new(row_def.element, kind)
                },
                step: spin,
            },
        )
        .field;
        // Seeded empty; the binding's sync pass writes the stored value in.
        commands.entity(field).insert(row_binding(row_def));
    }
    finish_row(commands, row_entity, row_def, font_size);
}

/// Spawn a combo row over a shared option list.
fn spawn_combo_row(
    commands: &mut Commands,
    parent: Entity,
    row_def: &PhotoRow,
    options: &[(&'static str, SettingValue)],
    quality_tier: bool,
    font_size: f32,
) {
    let row_entity = spawn_row_shell(commands, parent, row_def, font_size);
    let labels: Vec<String> = options.iter().map(|(key, _)| (*key).to_owned()).collect();
    let anchor = spawn_combo(
        commands,
        row_entity,
        &ComboSpec {
            element: row_def.element,
            labels: &labels,
            active: 0,
            tab_index: 0,
            font_size,
            translate_labels: true,
        },
    );
    commands.entity(anchor).insert((
        row_binding(row_def),
        ComboBindingValues(options.iter().map(|(_, value)| value.clone()).collect()),
    ));
    if quality_tier {
        // The same marker the graphics tab puts on its row's anchor, so one
        // applier serves both surfaces — a tier picked here writes exactly the
        // settings a tier picked there does.
        commands.entity(anchor).insert(QualityTierControl);
    }
    finish_row(commands, row_entity, row_def, font_size);
}

/// The bare row node, without a caption — for the checkbox row, whose caption
/// belongs to the widget.
fn spawn_row_node(commands: &mut Commands, parent: Entity, row_def: &PhotoRow) -> Entity {
    commands
        .spawn((
            row_node(),
            Name::new(format!("phototools:row:{}", row_def.setting)),
            ChildOf(parent),
        ))
        .id()
}

/// Close a row: a restart-scoped row gets the shared note after its control.
fn finish_row(commands: &mut Commands, row_entity: Entity, row_def: &PhotoRow, font_size: f32) {
    if row_def.restart {
        crate::preferences::spawn_restart_note(commands, row_entity, row_def.setting, font_size);
    }
}

/// The row node and its leading label, shared by the slider and combo rows.
fn spawn_row_shell(
    commands: &mut Commands,
    parent: Entity,
    row_def: &PhotoRow,
    font_size: f32,
) -> Entity {
    let row_entity = spawn_row_node(commands, parent, row_def);
    let label = spawn_label(commands, row_entity, row_def.label, font_size);
    // The slider or combo draws no caption of its own: the row's names it.
    commands.entity(row_entity).insert(LabelledBy(label));
    row_entity
}

/// Spawn a bordered button with a translated label, returning the button.
fn spawn_photo_button(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    slug: &str,
    font_size: f32,
) -> Entity {
    let button = commands
        .spawn((
            Button,
            TabIndex(0),
            Node {
                padding: UiRect::axes(Val::Px(9.0), Val::Px(4.0)),
                border: UiRect::all(Val::Px(1.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BorderColor::all(BUTTON_BORDER),
            BackgroundColor(BUTTON_FILL),
            ClassList::new_with_classes([ACTION_BUTTON_CLASS]),
            Name::new(format!("phototools:button:{slug}:{label_key}")),
            ChildOf(parent),
        ))
        .id();
    commands.spawn((
        Text::default(),
        Translated::new(label_key),
        UiFont::Sans.at(font_size),
        ClassList::new_with_classes([TEXT_CLASS]),
        Pickable::IGNORE,
        ChildOf(button),
    ));
    button
}

// ---------------------------------------------------------------------------
// The gallery specimen.
// ---------------------------------------------------------------------------

/// The Phototools window's gallery / `ui_test` specimen: the live content,
/// built by the same `spawn_phototools_body` (every tab, every row, the
/// Environment tab active), then what the window's runtime adds once it exists
/// — the preset combos' row lists for an inventory holding no settings assets
/// ([`crate::quick_prefs_environment`]), the environment controls showing a
/// sample pin (Legacy WindLight at midday, so its time button is lit), the
/// sun-and-moon scrubber seeded from that sky, and each setting slider's thumb
/// and readout at a sample value.
///
/// The preset combos open showing a sample *Region default* seed, which the
/// row lists then replace where the host runs the combo widget. Only nodes
/// under the specimen's own slot are composed: a second Phototools specimen in
/// the same world keeps its own state.
pub fn spawn_phototools_specimen(commands: &mut Commands, parent: Entity, cx: ElementCx) -> Entity {
    spawn_phototools_body(
        commands,
        parent,
        None,
        &cx.text("Region default"),
        cx.font_size,
    );
    crate::quick_prefs_environment::compose_preset_rows_specimen(
        commands,
        crate::quick_prefs_environment::PHOTOTOOLS_HOST.scope,
    );
    commands.run_system_cached_with(compose_environment_specimen, parent);
    commands.run_system_cached_with(compose_aim_specimen, parent);
    commands.run_system_cached_with(compose_values_specimen, parent);
    // After the values above have landed: every slider's readout and bounds,
    // which the slider widget's plugin writes in the viewer.
    commands.run_system_cached(crate::ui_slider::label_sliders);
    parent
}

/// The environment the specimen shows: the region's, with a Legacy WindLight
/// midday sky pinned over it — what the World ▸ Environment menu leaves.
fn sample_environment() -> EnvironmentState {
    let mut environment = EnvironmentState::default();
    environment.set_fixed(Some(FixedEnvironment::Legacy(FixedSky::Midday)));
    environment
}

/// The specimen's environment pass: [`show_environment_controls`] over the
/// [`sample_environment`], with no `@setenv` or `@setsphere` restriction.
fn compose_environment_specimen(
    In(slot): In<Entity>,
    mut groups: Query<(Entity, &mut ComboSelection), With<PhotoEnvGroupCombo>>,
    times: Query<(Entity, &PhotoTimeButton, Has<Checked>)>,
    gated: Query<(Entity, Has<InteractionDisabled>), With<PhotoEnvGated>>,
    parents: Query<&ChildOf>,
    mut commands: Commands,
) {
    let under_slot = |entity: Entity| {
        parents
            .iter_ancestors(entity)
            .any(|ancestor| ancestor == slot)
    };
    let group = groups
        .iter_mut()
        .find(|(entity, _selection)| under_slot(*entity))
        .map(|(_entity, selection)| selection);
    show_environment_controls(
        true,
        sample_environment().fixed(),
        group,
        times.iter().filter(|(entity, _, _)| under_slot(*entity)),
        gated.iter().filter(|(entity, _)| under_slot(*entity)),
        &mut commands,
    );
}

/// The specimen's scrubber pass: the sun-and-moon sliders and trackballs under
/// `slot` seeded through [`seed_aim`] from the [`sample_environment`]'s sky, the
/// sky [`capture_photo_aim`] would capture.
fn compose_aim_specimen(
    In(slot): In<Entity>,
    sliders: Query<(Entity, &PhotoAimSliderRow, &SliderRange, &SliderValue)>,
    mut trackballs: Query<(Entity, &AimTrackball, &mut TrackballAim)>,
    parents: Query<&ChildOf>,
    mut commands: Commands,
) {
    let under_slot = |entity: Entity| {
        parents
            .iter_ancestors(entity)
            .any(|ancestor| ancestor == slot)
    };
    let environment = sample_environment();
    let Some(sky) = environment.sky_at(0.0, day_position(&environment)) else {
        return;
    };
    seed_aim(
        &sky,
        sliders.iter().filter(|(entity, ..)| under_slot(*entity)),
        trackballs
            .iter_mut()
            .filter(|(entity, ..)| under_slot(*entity))
            .map(|(_entity, trackball, aim)| (trackball, aim)),
        &mut commands,
    );
}

/// The specimen's values pass: each setting slider under `slot` at a sample
/// value ([`crate::quick_preferences::sample_slider_value`]), where the
/// binding layer's sync would put a stored one (the slider writes its own
/// readout from it), and its spinner as the binding would show it.
fn compose_values_specimen(
    In(slot): In<Entity>,
    sliders: Query<(Entity, &SettingBinding, &SliderRange, &SliderStep), With<Slider>>,
    mut spinners: Query<(Entity, &SettingBinding, &Spinner, &mut EditableText)>,
    parents: Query<&ChildOf>,
    mut commands: Commands,
) {
    let under_slot = |entity: Entity| {
        parents
            .iter_ancestors(entity)
            .any(|ancestor| ancestor == slot)
    };
    let mut values: Vec<(&str, f32)> = Vec::new();
    for (slider, binding, range, step) in &sliders {
        if !under_slot(slider) {
            continue;
        }
        let value = crate::quick_preferences::sample_slider_value(range, step.0);
        commands.entity(slider).insert(SliderValue(value));
        values.push((binding.name(), value));
    }
    for (entity, binding, spinner, mut editor) in &mut spinners {
        if !under_slot(entity) {
            continue;
        }
        if let Some((_name, value)) = values.iter().find(|(name, _value)| *name == binding.name()) {
            let shown = format_spin_value(f64::from(*value), spinner.step().decimals);
            editor.editor_mut().set_text(&shown);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce as _;
    use pretty_assertions::assert_eq;

    /// The error type the tests bubble through `?` (`unwrap` / `expect` are
    /// lint-denied in this workspace).
    type TestError = Box<dyn core::error::Error>;

    /// Every row of every tab, in order — what the table-wide assertions below
    /// walk. The build itself walks the tabs and sections, because it has a
    /// panel and a heading to place per group; only the tests want the flat view.
    fn all_rows() -> impl Iterator<Item = &'static PhotoRow> {
        PHOTO_TABS
            .iter()
            .flat_map(|tab| tab.sections.iter())
            .flat_map(|section| section.rows.iter())
    }

    /// A settings store with every registrar's declarations, as the viewer has.
    fn declared() -> ViewerSettings {
        ViewerSettings::declared_for_test(REGISTRARS)
    }

    /// The registrars whose settings this window's rows name. Not the viewer's
    /// whole list — only what the table reaches — so a new row naming a setting
    /// from a crate nobody registered here fails loudly rather than being
    /// skipped. They are named through their owning crate rather than a
    /// `crate::` alias because the alias resolves to the *key* module in
    /// `sl-viewer-settings`: a row's key is shared, its default is not, and
    /// these tests are the one place that wants both.
    const REGISTRARS: &[fn(&mut ViewerSettings)] = &[
        crate::preferences_graphics::register_settings,
        crate::session::register_settings,
        sl_viewer_world_objects::render_priority::register_settings,
        sl_viewer_world_scene::particles::register_settings,
        sl_viewer_world_scene::glow::register_settings,
        sl_viewer_world_scene::tonemap::register_settings,
        sl_viewer_world_scene::exposure::register_settings,
        // The four that the viewer declares from a `Startup` system rather than
        // the registrar list, because their plugins may run without a store at
        // all. Each exposes its declarations as a plain function so a reader
        // like this one can ask the same store the viewer will have.
        sl_viewer_world_scene::probes::declare_probe_settings,
        sl_viewer_world_scene::probes::declare_mirror_settings,
        sl_viewer_world_avatar::avatar_complexity::declare_complexity_settings,
        sl_viewer_world_avatar::derender::declare_derender_settings,
    ];

    /// Every row binds a setting the viewer actually declares — a row over a
    /// name nobody registered would render a control that silently does nothing.
    #[test]
    fn every_row_names_a_declared_setting() -> Result<(), TestError> {
        let settings = declared();
        let missing: Vec<&str> = all_rows()
            .filter(|row_def| settings.store().declaration(row_def.setting).is_none())
            .map(|row_def| row_def.setting)
            .collect();
        assert_eq!(missing, Vec::<&str>::new());
        Ok(())
    }

    /// Every row's control matches its setting's type: a checkbox over a `Bool`,
    /// a slider over a number, a combo over an integer.
    #[test]
    fn every_row_draws_a_control_its_setting_can_drive() -> Result<(), TestError> {
        let settings = declared();
        let wrong: Vec<&str> = all_rows()
            .filter(|row_def| !bindable(Some(&settings), row_def))
            .map(|row_def| row_def.setting)
            .collect();
        assert_eq!(wrong, Vec::<&str>::new());
        Ok(())
    }

    /// The runtime guard behind those two tests: a mistyped row is skipped, and
    /// the storeless gallery app still admits every row so the specimen draws.
    #[test]
    fn a_row_over_a_mistyped_setting_is_refused() -> Result<(), TestError> {
        let settings = declared();
        // Draw distance is an `F32`: a checkbox over it is the hand-edit
        // mistake the runtime guard exists for.
        let wrong = PhotoRow {
            label: "preferences-row-draw-distance",
            element: "phototools:test",
            setting: crate::session::SETTING_DRAW_DISTANCE,
            scope: Scope::Global,
            restart: false,
            control: PhotoControl::Check,
        };
        assert!(!bindable(Some(&settings), &wrong));
        // And with no store at all (the gallery app) every row is admitted, or
        // the specimen would have nothing to draw.
        assert!(bindable(None, &wrong));
        Ok(())
    }

    /// No two rows report the same element id — the harness addresses controls
    /// by it, and a duplicate makes one of them unreachable.
    #[test]
    fn element_ids_are_unique() -> Result<(), TestError> {
        let mut seen: Vec<&str> = all_rows().map(|row_def| row_def.element).collect();
        let total = seen.len();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), total);
        Ok(())
    }

    /// No setting appears on two rows: two bound controls over one key would
    /// fight each other through the store.
    #[test]
    fn no_setting_is_on_two_rows() -> Result<(), TestError> {
        let mut seen: Vec<&str> = all_rows().map(|row_def| row_def.setting).collect();
        let total = seen.len();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), total);
        Ok(())
    }

    /// Every element id is namespaced to this window, so none collides with the
    /// Preferences tab's row for the same setting.
    #[test]
    fn every_element_id_is_namespaced() -> Result<(), TestError> {
        let stray: Vec<&str> = all_rows()
            .map(|row_def| row_def.element)
            .filter(|element| !element.starts_with("phototools:"))
            .collect();
        assert_eq!(stray, Vec::<&str>::new());
        Ok(())
    }

    /// A combo with one row is a label; every combo here offers a real choice.
    #[test]
    fn a_combo_row_offers_at_least_two_options() -> Result<(), TestError> {
        for row_def in all_rows() {
            let count = match row_def.control {
                PhotoControl::Combo(options) => options().len(),
                PhotoControl::QualityTier => crate::preferences_graphics::quality_options().len(),
                PhotoControl::Check | PhotoControl::Slider { .. } => continue,
            };
            assert!(count >= 2, "{} offers {count} options", row_def.setting);
        }
        Ok(())
    }

    /// A slider's range is non-empty and its step fits inside it — a zero step
    /// or an inverted range is a thumb that cannot be moved.
    #[test]
    fn a_slider_row_has_a_usable_range() -> Result<(), TestError> {
        for row_def in all_rows() {
            let PhotoControl::Slider { min, max, step, .. } = row_def.control else {
                continue;
            };
            assert!(max > min, "{} has an empty range", row_def.setting);
            assert!(step > 0.0, "{} has a zero step", row_def.setting);
            assert!(
                step <= max - min,
                "{} steps past its own range",
                row_def.setting
            );
        }
        Ok(())
    }

    /// No tab is empty: every one has either a prologue or at least one section.
    #[test]
    fn every_tab_has_a_slug_and_content() -> Result<(), TestError> {
        for tab in PHOTO_TABS {
            assert!(!tab.slug.is_empty());
            assert!(
                tab.prologue.is_some() || !tab.sections.is_empty(),
                "tab {} is empty",
                tab.slug
            );
        }
        Ok(())
    }

    /// The preset-library combo's index and the pinned environment agree in both
    /// directions, for all three libraries, without disturbing the time of day.
    #[test]
    fn the_group_combo_round_trips_every_library() -> Result<(), TestError> {
        for index in 0..ENV_GROUP_KEYS.len() {
            let fixed = fixed_for(index, FixedSky::Sunset);
            assert_eq!(group_index_of(fixed), index);
            assert_eq!(time_of(fixed), FixedSky::Sunset);
        }
        Ok(())
    }

    /// An index past the combo's own list pins the region's day cycle rather
    /// than nothing — a fallback, never an accidental un-pin.
    #[test]
    fn an_out_of_range_group_falls_back_to_the_region_day_cycle() -> Result<(), TestError> {
        assert_eq!(
            fixed_for(99, FixedSky::Midday),
            FixedEnvironment::DayCycle(FixedSky::Midday)
        );
        Ok(())
    }

    // -----------------------------------------------------------------------
    // The sun-and-moon scrubber.
    // -----------------------------------------------------------------------

    /// An app with the scrubber's systems, an environment, and a shown panel
    /// carrying the window's floater id — the shape `capture_photo_aim` looks
    /// for.
    fn aim_app() -> Result<App, TestError> {
        let mut app = App::new();
        app.init_resource::<PhotoAimEdit>()
            .insert_resource(EnvironmentState::default());
        let root = app.world_mut().spawn(Node::default()).id();
        app.world_mut()
            .run_system_once(move |mut commands: Commands| {
                let handle = spawn_floater(&mut commands, root, phototools_floater_spec());
                commands.entity(handle.root).insert(UiPanelShown(true));
            })
            .map_err(|error| format!("the floater spawn should run: {error:?}"))?;
        Ok(app)
    }

    /// **Opening the window does not pin a local sky.**
    ///
    /// A photographer opening this to check a slider must not find the region's
    /// environment replaced by a copy of itself — the capture fills the buffer,
    /// and only a drag makes it dirty.
    #[test]
    fn opening_captures_without_installing() -> Result<(), TestError> {
        let mut app = aim_app()?;
        app.add_systems(Update, capture_photo_aim);
        app.update();
        let edit = app.world().resource::<PhotoAimEdit>();
        assert!(!edit.dirty, "a capture is not an edit");
        assert!(edit.reseed, "the widgets are asked to follow it");
        assert!(
            app.world()
                .resource::<EnvironmentState>()
                .local()
                .is_empty(),
            "nothing was installed in the local layer"
        );
        Ok(())
    }

    /// **A drag reaches the local layer, once.**
    ///
    /// And the push sets the latch that stops the next capture from reading its
    /// own write back — the round trip through a rotation loses the azimuth of a
    /// body at a pole, so a recapture mid-drag would move a compass the user is
    /// holding still.
    #[test]
    fn a_dragged_angle_is_pushed_once() -> Result<(), TestError> {
        let mut app = aim_app()?;
        app.add_systems(Update, (push_photo_aim, capture_photo_aim).chain());
        app.update();
        {
            let mut edit = app.world_mut().resource_mut::<PhotoAimEdit>();
            let sky = edit
                .sky
                .as_deref_mut()
                .ok_or("the capture should have run")?;
            SkyKnob::SunAzimuth.write(sky, 123.0);
            edit.dirty = true;
        }
        app.update();
        let edit = app.world().resource::<PhotoAimEdit>();
        assert!(!edit.dirty, "the push consumed the edit");
        assert!(
            !edit.ours,
            "and the capture in the same frame consumed the latch"
        );
        assert!(
            app.world()
                .resource::<EnvironmentState>()
                .local()
                .sky()
                .is_some(),
            "the scrubbed sky is in the local layer"
        );
        Ok(())
    }

    /// **The scrubber's knobs are exactly the two bodies' four angles.**
    ///
    /// It is a scrubber, not a second sky editor: anything beyond the four is
    /// Personal Lighting's, and the button next to it is how you get there.
    #[test]
    fn the_scrubber_carries_only_the_aim_knobs() -> Result<(), TestError> {
        let mut knobs: Vec<SkyKnob> = AimKnobs::ALL
            .iter()
            .flat_map(|pair| [pair.azimuth, pair.elevation])
            .collect();
        assert_eq!(knobs.len(), 4);
        knobs.sort_unstable_by_key(|knob| knob.slug());
        knobs.dedup_by_key(|knob| knob.slug());
        assert_eq!(knobs.len(), 4, "the four angles are four distinct knobs");
        Ok(())
    }

    /// The four time buttons are four distinct skies, so none is unreachable.
    #[test]
    fn the_time_buttons_cover_every_fixed_sky() -> Result<(), TestError> {
        let mut times: Vec<FixedSky> = ENV_TIMES.iter().map(|(sky, _)| *sky).collect();
        times.sort_unstable_by_key(|sky| format!("{sky:?}"));
        times.dedup();
        assert_eq!(times.len(), ENV_TIMES.len());
        Ok(())
    }
}
