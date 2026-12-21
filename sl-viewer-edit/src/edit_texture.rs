//! The build floater's **Texture tab** (`viewer-prim-texture-editing`, the
//! legacy per-face surface half): the per-face colour / transparency / glow /
//! full-bright / bumpiness / shininess / mapping and the texture repeats /
//! offset / rotation, applied to the faces the Select Face tool
//! ([`crate::edit_selection`], `viewer-edit-face-selection`) picked — or to the
//! whole object when no individual face is chosen.
//!
//! # Model
//!
//! - Every widget reads the **primary selection**'s representative face: the
//!   object's decoded [`TextureEntry`]
//!   ([`ObjectState::texture_entry_of`]) indexed by the lowest selected face (or
//!   face 0 for a whole-object selection). Widgets rewrite only when that
//!   snapshot **changes** (`TexShownSnapshot`), so a just-committed edit is
//!   not clobbered back to the pre-echo value while the simulator's confirming
//!   `ObjectUpdate` is in flight.
//! - A **commit** touches exactly one texture-entry attribute (the reference's
//!   `sendColor` / `sendGlow` / `sendBump` … split — never a whole-face
//!   rewrite, so faces with differing other params keep them): it decodes each
//!   selected object's current entry, applies the one changed attribute to the
//!   selected faces (or every face), and sends the whole modified
//!   [`TextureEntry`] as an `ObjectImage` ([`Command::SetObjectImage`]),
//!   preserving the object's media URL. The visible faces re-texture when the
//!   simulator echoes the change (a texture change re-tessellates in
//!   [`crate::objects::update_objects`]) — the same round-trip the shape editors
//!   ([`crate::edit_params`]) rely on.
//! - Deliberate deviations, pending their own tasks: the colour is three numeric
//!   sRGB-byte fields ([[viewer-ui-color-picker]], as the light colour already
//!   is), the diffuse texture image is read-only ([[viewer-ui-texture-picker]],
//!   as the sculpt / projector textures already are), and the normal / specular
//!   (`LLMaterial`) and GLTF / PBR channels are their own material-editor tasks.
//!
//! Reference (Firestorm, read-only): `llpanelface`, `lltoolface`; message
//! `ObjectImage`.

use crate::world_api::{MatChannel, MatMedia, MatModeState, PbrChannel};
use bevy::input_focus::InputFocus;
use bevy::prelude::*;
use bevy::ui::Checked;
use bevy::ui_widgets::ValueChange;

use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use bevy::text::{EditableText, FontCx, LayoutCx};
use bevy_flair::style::components::ClassList;
use sl_client_bevy::{
    CAP_MODIFY_MATERIAL_PARAMS, Command, PrimFaceId, ScopedObjectId, SlCapabilities, SlCommand,
    TextureEntry, TextureFace, TextureKey, Uuid, decode_texture_entry,
};

use crate::edit_params::set_disabled_class;
use crate::edit_tool::{
    BuildTabPages, LABEL_CLASS, TOOL_FONT_SIZE, VALUE_CLASS, name_part, spawn_row_label,
};
use crate::face_material::FaceMaterial;
use crate::i18n::{TransArgs, Translator};
use crate::intents::TexturePicked;
use crate::objects::{
    FaceTextureDebug, ForcedFaceTexture, PrimFaceEntity, TEXTURE_EDIT_LOG_TARGET, drawn_face,
};
use crate::ui::row;
use crate::ui_color_picker::{ColorPicked, ColorSwatchValue, spawn_color_swatch};
use crate::ui_combo::{ComboChanged, ComboSelection, ComboSpec, spawn_combo};
use crate::ui_font::UiFont;
use crate::ui_radio::{RadioLayout, RadioSelection, RadioSpec, spawn_radio_group};
use crate::ui_spawn::{self, ButtonKind, ButtonSpec, UiLabel};
use crate::ui_spinner::{FieldCommits, SpinStep, SpinnerSpec, spawn_spinner};
use crate::ui_tab::{
    DEFAULT_ELLIPSIS, TabButton, TabPlacement, TabSpec, TabStrip, spawn_tab_strip,
};
use crate::ui_text::set_editor_text;
use crate::ui_text_input::{TextInputKind, TextInputSpec, TextInputValue};
use crate::ui_texture_picker::{TextureSwatchValue, spawn_texture_swatch};
use crate::world_api::AVATAR_BOOST_PRIORITY;
use crate::world_api::EditToolState;
use crate::world_api::ObjectState;
use crate::world_api::SelectionSet;
use sl_viewer_ui_core::semantic::LabelledBy;
use sl_viewer_ui_core::skin_palette::SkinPalette;

/// The tab index the Texture-tab widgets start their focus order at (well past
/// the Object / Features tabs' fields).
const TEX_TAB_INDEX: i32 = 400;

/// The width, in `"0"`-glyph advances, of a Texture-tab numeric field.
const TEX_FIELD_GLYPHS: f32 = 7.0;

// ---------------------------------------------------------------------------
// Material mode / channel selection (the reference's `combobox matmedia` +
// `radio_material_type` + `radio_pbr_type`, `llpanelface.cpp`).
// ---------------------------------------------------------------------------

/// When a mode-dependent Texture-tab control is shown: a single visibility system
/// ([`apply_material_mode_visibility`]) sets each tagged control's `Node.display`
/// from the current [`MatModeState`], mirroring the reference
/// `LLPanelFace::updateVisibility`.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShowWhen {
    /// Material mode, diffuse (Texture) channel: the diffuse swatch, colour,
    /// transparency, alpha mode / mask cutoff and the diffuse transforms.
    MaterialDiffuse,
    /// Material mode, normal (Bumpiness) channel: the normal swatch, bumpiness
    /// combo and the normal-map transforms.
    MaterialNormal,
    /// Material mode, specular (Shininess) channel: the specular swatch,
    /// shininess combo, glossiness / environment / specular colour and the
    /// specular-map transforms.
    MaterialSpecular,
    /// Material mode, any channel: the material-type radio itself.
    MaterialAny,
    /// Material mode's diffuse channel **or** Media mode: the tint,
    /// transparency and the texture transforms — the reference's
    /// `show_texture`, which a media face shares with a diffuse texture because
    /// media is drawn in the diffuse slot.
    SurfaceDiffuse,
    /// Material or Media mode, any channel: the glow / full-bright / mapping /
    /// align controls (`TextureEntry`-level, shared across the map channels and
    /// a media face alike).
    SurfaceAny,
    /// Media mode: the face's media summary and its Choose / Remove / Align
    /// actions ([`crate::edit_media`]).
    Media,
    /// PBR mode, any channel: the per-channel PBR transforms.
    PbrAny,
    /// PBR mode, the Complete-material channel: the render-material swatch, the
    /// New / Save buttons, and the material-level alpha mode / cutoff /
    /// double-sided controls.
    PbrMaterialId,
    /// PBR mode, the Base-colour channel: its texture swatch + tint.
    PbrBaseColor,
    /// PBR mode, the Metallic-roughness channel: its texture swatch + the
    /// metallic / roughness factors.
    PbrMetallic,
    /// PBR mode, the Emissive channel: its texture swatch + tint.
    PbrEmissive,
    /// PBR mode, the Normal channel: its texture swatch.
    PbrNormal,
}

impl ShowWhen {
    /// Whether a control tagged with this rule is shown in `state`.
    pub(crate) const fn matches(self, state: MatModeState) -> bool {
        match self {
            Self::MaterialDiffuse => {
                state.is_material() && matches!(state.mat_type, MatChannel::Diffuse)
            }
            Self::MaterialNormal => {
                state.is_material() && matches!(state.mat_type, MatChannel::Normal)
            }
            Self::MaterialSpecular => {
                state.is_material() && matches!(state.mat_type, MatChannel::Specular)
            }
            Self::MaterialAny => state.is_material(),
            Self::SurfaceDiffuse => {
                state.is_media()
                    || (state.is_material() && matches!(state.mat_type, MatChannel::Diffuse))
            }
            Self::SurfaceAny => state.is_material() || state.is_media(),
            Self::Media => state.is_media(),
            Self::PbrAny => state.is_pbr(),
            Self::PbrMaterialId => state.is_pbr() && matches!(state.pbr_type, PbrChannel::Material),
            Self::PbrBaseColor => state.is_pbr() && matches!(state.pbr_type, PbrChannel::BaseColor),
            Self::PbrMetallic => {
                state.is_pbr() && matches!(state.pbr_type, PbrChannel::MetallicRoughness)
            }
            Self::PbrEmissive => state.is_pbr() && matches!(state.pbr_type, PbrChannel::Emissive),
            Self::PbrNormal => state.is_pbr() && matches!(state.pbr_type, PbrChannel::Normal),
        }
    }
}

// ---------------------------------------------------------------------------
// The editable per-face attributes.
// ---------------------------------------------------------------------------

/// One numeric Texture-tab field and the texture-entry attribute it edits.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum TexField {
    /// Transparency percent, 0..100 (`alpha = (100 - value) / 100`).
    Transparency,
    /// Glow, 0..1.
    Glow,
    /// Horizontal texture repeats (`scale_s`).
    RepeatU,
    /// Vertical texture repeats (`scale_t`).
    RepeatV,
    /// Horizontal texture offset, −1..1 (`offset_s`).
    OffsetU,
    /// Vertical texture offset, −1..1 (`offset_t`).
    OffsetV,
    /// Texture rotation, in degrees (the wire is radians).
    Rotation,
}

impl TexField {
    /// The widget element id, for the skin / harness.
    const fn element(self) -> &'static str {
        match self {
            Self::Transparency => "build-tex-transparency",
            Self::Glow => "build-tex-glow",
            Self::RepeatU => "build-tex-repeat-u",
            Self::RepeatV => "build-tex-repeat-v",
            Self::OffsetU => "build-tex-offset-u",
            Self::OffsetV => "build-tex-offset-v",
            Self::Rotation => "build-tex-rotation",
        }
    }

    /// The field's input kind (colour / transparency are integers, the rest
    /// floats).
    const fn input_kind(self) -> TextInputKind {
        match self {
            Self::Transparency => TextInputKind::Integer,
            _float => TextInputKind::Float,
        }
    }

    /// What one arrow step of this field does — the reference
    /// `panel_tools_texture.xml` spinners (`ColorTrans`, `glow`, `TexScaleU/V`,
    /// `TexOffsetU/V`, `TexRot`), at the decimals [`format_tex_value`] shows.
    const fn spin_step(self) -> SpinStep {
        match self {
            Self::Transparency => SpinStep::new(2.0, 0.0, 100.0, 0),
            Self::Glow => SpinStep::new(0.1, 0.0, 1.0, 3),
            Self::RepeatU | Self::RepeatV => SpinStep::new(0.1, -10000.0, 10000.0, 3),
            Self::OffsetU | Self::OffsetV => SpinStep::new(0.1, -1.0, 1.0, 3),
            Self::Rotation => SpinStep::new(1.0, -360.0, 360.0, 3),
        }
    }

    /// Read the field's **display** value off a decoded face — the planar-texgen
    /// faces show 2× the stored repeats, the reference's `getScaleS/T` ×2 quirk.
    fn display_value(self, face: &TextureFace) -> f32 {
        let planar = face.is_planar_texgen();
        match self {
            Self::Transparency => {
                let alpha = f32::from(byte_at(face.color, 3));
                ((1.0 - alpha / 255.0) * 100.0).round()
            }
            Self::Glow => face.glow,
            Self::RepeatU => face.scale_s * if planar { 2.0 } else { 1.0 },
            Self::RepeatV => face.scale_t * if planar { 2.0 } else { 1.0 },
            Self::OffsetU => face.offset_s,
            Self::OffsetV => face.offset_t,
            Self::Rotation => face.rotation.to_degrees(),
        }
    }

    /// Apply the field's committed value to a face — the one attribute this field
    /// owns, leaving the rest of the face untouched (the reference's per-attribute
    /// `send*`). Planar-texgen repeats are stored at half the entered value (the
    /// ×2 display quirk's inverse).
    fn apply(self, face: &mut TextureFace, value: f32) {
        let planar = face.is_planar_texgen();
        match self {
            Self::Transparency => {
                let transp = value.clamp(0.0, 100.0);
                set_byte(
                    &mut face.color,
                    3,
                    round_to_byte((1.0 - transp / 100.0) * 255.0),
                );
            }
            Self::Glow => face.glow = value.clamp(0.0, 1.0),
            Self::RepeatU => face.scale_s = value / if planar { 2.0 } else { 1.0 },
            Self::RepeatV => face.scale_t = value / if planar { 2.0 } else { 1.0 },
            Self::OffsetU => face.offset_s = value.clamp(-1.0, 1.0),
            Self::OffsetV => face.offset_t = value.clamp(-1.0, 1.0),
            Self::Rotation => face.rotation = value.to_radians(),
        }
    }
}

/// The diffuse field rows, in the order they appear in the tab; each tuple is a
/// label key, the fields on its row, and the material mode the row shows in.
/// Transparency and the diffuse transforms belong to the diffuse (Texture)
/// channel; glow is a `TextureEntry`-level attribute shown across the Material
/// channels.
const TEX_FIELD_ROWS: &[(&str, &[TexField], ShowWhen)] = &[
    (
        "build-tex-transparency-label",
        &[TexField::Transparency],
        ShowWhen::SurfaceDiffuse,
    ),
    (
        "build-tex-glow-label",
        &[TexField::Glow],
        ShowWhen::SurfaceAny,
    ),
    (
        "build-tex-repeats-label",
        &[TexField::RepeatU, TexField::RepeatV],
        ShowWhen::SurfaceDiffuse,
    ),
    (
        "build-tex-offset-label",
        &[TexField::OffsetU, TexField::OffsetV],
        ShowWhen::SurfaceDiffuse,
    ),
    (
        "build-tex-rotation-label",
        &[TexField::Rotation],
        ShowWhen::SurfaceDiffuse,
    ),
];

/// A Texture-tab boolean toggle and the packed bit it flips.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum TexToggle {
    /// Full-bright (unlit) — bit 5 of the bump/shiny/fullbright byte.
    Fullbright,
}

impl TexToggle {
    /// Whether the toggle is on for a face.
    const fn get(self, face: &TextureFace) -> bool {
        match self {
            Self::Fullbright => face.fullbright(),
        }
    }

    /// Set the toggle on a face.
    const fn set(self, face: &mut TextureFace, on: bool) {
        match self {
            Self::Fullbright => {
                let bit = 1_u8 << 5;
                if on {
                    face.bump_shiny_fullbright |= bit;
                } else {
                    face.bump_shiny_fullbright &= !bit;
                }
            }
        }
    }
}

/// A Texture-tab cycle button (a combo stand-in, [[viewer-ui-combo-widget]]) and
/// the packed enum it advances.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum TexCycle {
    /// Bumpiness — the low 5 bits, legacy values 0..=17 (the reference's
    /// `combobox bumpiness`, its `Use texture` entry needs a normal map and is
    /// its own material-editor task).
    Bump,
    /// Shininess — the top 2 bits, 0..=3 (None / Low / Medium / High).
    Shininess,
    /// Mapping — texgen Default (0) or Planar (1).
    TexGen,
}

impl TexCycle {
    /// The current value index for a face.
    fn index(self, face: &TextureFace) -> usize {
        match self {
            Self::Bump => usize::from(face.bumpmap()),
            Self::Shininess => usize::from(face.shininess()),
            Self::TexGen => usize::from(face.is_planar_texgen()),
        }
    }

    /// How many values the cycle steps through.
    const fn count(self) -> usize {
        match self {
            Self::Bump => 18,
            Self::Shininess => 4,
            Self::TexGen => 2,
        }
    }

    /// The combo element id, for the widget name / harness.
    const fn element(self) -> &'static str {
        match self {
            Self::Bump => "build-tex-bump",
            Self::Shininess => "build-tex-shiny",
            Self::TexGen => "build-tex-texgen",
        }
    }

    /// The Fluent label key for value `index`.
    fn label_key(self, index: usize) -> &'static str {
        match self {
            Self::Bump => BUMP_LABELS.get(index).copied().unwrap_or("build-bump-none"),
            Self::Shininess => SHINY_LABELS
                .get(index)
                .copied()
                .unwrap_or("build-shiny-none"),
            Self::TexGen => {
                if index == 0 {
                    "build-texgen-default"
                } else {
                    "build-texgen-planar"
                }
            }
        }
    }

    /// Set value `index` on a face, preserving the bits the cycle does not own.
    fn set(self, face: &mut TextureFace, index: usize) {
        let byte = u8::try_from(index).unwrap_or(0);
        match self {
            Self::Bump => {
                let value = byte & 0x1f;
                face.bump_shiny_fullbright = (face.bump_shiny_fullbright & !0x1f) | value;
            }
            Self::Shininess => {
                let value = (byte & 0x03) << 6;
                face.bump_shiny_fullbright = (face.bump_shiny_fullbright & !0xc0) | value;
            }
            Self::TexGen => {
                // Clear the texgen bits (0x06), set planar (0x02) for index 1.
                let planar = if index == 1 { 0x02 } else { 0x00 };
                face.media_flags = (face.media_flags & !0x06) | planar;
            }
        }
    }
}

/// The 18 legacy bumpiness value labels, indexed by wire value.
const BUMP_LABELS: [&str; 18] = [
    "build-bump-none",
    "build-bump-bright",
    "build-bump-dark",
    "build-bump-woodgrain",
    "build-bump-bark",
    "build-bump-bricks",
    "build-bump-checker",
    "build-bump-concrete",
    "build-bump-crustytile",
    "build-bump-cutstone",
    "build-bump-discs",
    "build-bump-gravel",
    "build-bump-petridish",
    "build-bump-siding",
    "build-bump-stonetile",
    "build-bump-stucco",
    "build-bump-suction",
    "build-bump-weave",
];

/// The four shininess value labels, indexed by wire value.
const SHINY_LABELS: [&str; 4] = [
    "build-shiny-none",
    "build-shiny-low",
    "build-shiny-medium",
    "build-shiny-high",
];

/// A read-only info line the sync pass rewrites.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum TexInfo {
    /// Which faces the edits will hit (the selected-face count, or "all faces").
    Faces,
}

/// Tags a Texture-tab combo with the packed enum it drives, so the combo sync
/// and the [`ComboChanged`] handler map the combo back to its attribute.
#[derive(Component, Debug, Clone, Copy)]
struct TexCombo(TexCycle);

/// The Align-planar-faces action button.
#[derive(Component, Debug, Clone, Copy)]
struct TexAlignButton;

/// Marks an interactive Texture-tab control (a numeric field, the full-bright
/// toggle, a combo anchor, a swatch, the align button) so the sync pass can
/// **gate** it — the reference greys and disables the whole panel while nothing is
/// selected. A gated-off control ignores the pointer (no focus, no popover, no
/// press) and its label / value text greys via [`crate::edit_params::DISABLED_CLASS`].
#[derive(Component, Debug, Clone, Copy)]
struct TexControl;

/// The last-shown Texture-tab snapshot, so widgets rewrite only on a real change.
#[derive(Resource, Debug, Default)]
struct TexShownSnapshot {
    /// The last displayed `(object, representative face, selected-face signature)`,
    /// or `None` when nothing valid is shown.
    shown: Option<(ScopedObjectId, TextureFace, u64)>,
    /// The last applied enabled state, so the panel gates its controls only on a
    /// selected/deselected transition rather than every frame.
    enabled: Option<bool>,
}

/// The plugin wiring the Texture tab into the viewer.
#[derive(Debug, Clone, Copy, Default)]
pub struct EditTexturePlugin;

impl Plugin for EditTexturePlugin {
    /// Spawn the Texture-tab widgets (after the build floater's tab pages exist)
    /// and run the sync + commit systems.
    fn build(&self, app: &mut App) {
        // The Media mode's actions and the Media Settings window it opens.
        if !app.is_plugin_added::<crate::edit_media::EditMediaPlugin>() {
            app.add_plugins(crate::edit_media::EditMediaPlugin);
        }
        crate::ui_spinner::ensure_spinner_widget(app);
        app.init_resource::<TexShownSnapshot>()
            .init_resource::<TexturePreview>()
            .init_resource::<MatModeState>()
            .init_resource::<MatModeSelected>()
            .init_resource::<PbrSupport>()
            .add_message::<SlCapabilities>()
            // Not gated on build mode: the capability map comes at login and
            // on every region change, whether or not the floater is open.
            .add_systems(Update, ingest_pbr_capability)
            // Fills the Build floater's Texture page once its lazily-built
            // content publishes the pages (`BuildTabPages` appears on first
            // open); ordered after the general parameter tabs, as before.
            .add_systems(
                Update,
                spawn_texture_tab
                    .run_if(resource_added::<crate::edit_tool::BuildTabPages>)
                    .after(crate::edit_params::spawn_param_tabs),
            )
            // Gated on build mode: the widget sync / commit systems already
            // bailed on `!active`, and the live-preview systems only ever have a
            // preview to drive or revert while (or just after) building. The
            // settling window lets `revert_texture_preview_on_deselect` restore
            // the previewed faces on the close edge, after the selection clears.
            .add_systems(
                Update,
                (
                    auto_select_material_mode,
                    gate_pbr_mode,
                    read_material_mode,
                    apply_material_mode_visibility,
                    sync_texture_widgets,
                    commit_texture_fields,
                    apply_tex_combo_changes,
                    apply_color_picked,
                    apply_texture_picked,
                    drive_texture_preview,
                    revert_texture_preview_on_deselect,
                )
                    .chain()
                    .run_if(crate::edit_tool::edit_tool_active_or_settling),
            );
    }
}

/// Spawn the Texture-tab editors into the build floater's Texture page once
/// its pages appear, and publish their handles.
fn spawn_texture_tab(mut commands: Commands, pages: Option<Res<BuildTabPages>>) {
    let Some(pages) = pages else {
        return;
    };
    let parts = spawn_texture_tab_into(&mut commands, pages.texture, TOOL_FONT_SIZE);
    commands.insert_resource(parts.texture);
    commands.insert_resource(parts.material);
    commands.insert_resource(parts.media);
}

/// The Texture tab's handles, what [`spawn_texture_tab_into`] hands back.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TextureTabParts {
    /// The texture half's widgets.
    pub(crate) texture: BuildTextureUi,
    /// The material channels' widgets ([`crate::edit_material`]).
    pub(crate) material: crate::edit_material::BuildMaterialUi,
    /// The Media mode's widgets ([`crate::edit_media`]).
    pub(crate) media: crate::edit_media::MediaSectionUi,
}

/// Spawn the Texture-tab editors into `page` at `font_size`: the face summary,
/// the mode selectors, the diffuse swatches and rows, the full-bright toggle,
/// the bump / shiny / mapping combos, the align button and the material
/// channels. Shared by the live floater and its gallery specimen.
pub(crate) fn spawn_texture_tab_into(
    commands: &mut Commands,
    page: Entity,
    font_size: f32,
) -> TextureTabParts {
    let mut tab_index = TEX_TAB_INDEX;

    // The selected-face summary.
    spawn_info_row(
        commands,
        page,
        TexInfo::Faces,
        "build-tex-faces-all",
        font_size,
    );

    // The material-mode / channel selectors (the reference's `combobox matmedia`
    // + `radio_material_type` + `radio_pbr_type`): which of the legacy diffuse /
    // normal / specular maps or the PBR render material the tab edits.
    let selectors = spawn_mode_selectors(commands, page, &mut tab_index, font_size);

    // The Media mode's line and its Choose… / Remove / Align buttons.
    let media = crate::edit_media::spawn_media_section(commands, page, &mut tab_index, font_size);

    // The diffuse texture swatch (opens the texture picker) and the colour swatch
    // (opens the colour picker) — the Material / Texture channel.
    let texture_row = spawn_row(commands, page, "build-tex-texture-id-label", font_size);
    commands
        .entity(texture_row)
        .insert(ShowWhen::MaterialDiffuse);
    let texture_swatch = spawn_texture_swatch(
        commands,
        texture_row,
        "build-tex-texture",
        tab_index,
        TextureKey::from(Uuid::nil()),
    );
    commands.entity(texture_swatch).insert(TexControl);
    tab_index = tab_index.saturating_add(1);

    let color_row = spawn_row(commands, page, "build-tex-color-label", font_size);
    commands.entity(color_row).insert(ShowWhen::SurfaceDiffuse);
    let color_swatch = spawn_color_swatch(
        commands,
        color_row,
        "build-tex-color",
        tab_index,
        Color::WHITE,
    );
    commands.entity(color_swatch).insert(TexControl);
    tab_index = tab_index.saturating_add(1);

    // Transparency / glow / repeats / offset / rotation numeric rows.
    for (label_key, fields, show_when) in TEX_FIELD_ROWS {
        spawn_tex_field_row(
            commands,
            page,
            label_key,
            fields,
            *show_when,
            &mut tab_index,
            font_size,
        );
    }

    // Full-bright toggle (a `TextureEntry`-level attribute, shown across the
    // Material channels).
    let fullbright = spawn_tex_toggle(
        commands,
        page,
        TexToggle::Fullbright,
        "build-tex-fullbright",
        &mut tab_index,
        font_size,
    );
    commands.entity(fullbright).insert(ShowWhen::SurfaceAny);

    // Bumpiness / shininess / mapping combo boxes (the reference's `combobox
    // bumpiness` (normal channel) / `combobox shininess` (specular channel) /
    // `combobox texgen` (shared)).
    for (cycle, label_key, show_when) in [
        (
            TexCycle::Bump,
            "build-tex-bump-label",
            ShowWhen::MaterialNormal,
        ),
        (
            TexCycle::Shininess,
            "build-tex-shiny-label",
            ShowWhen::MaterialSpecular,
        ),
        (
            TexCycle::TexGen,
            "build-tex-mapping-label",
            ShowWhen::SurfaceAny,
        ),
    ] {
        let row_entity = spawn_row(commands, page, label_key, font_size);
        commands.entity(row_entity).insert(show_when);
        spawn_tex_combo(commands, row_entity, cycle, &mut tab_index, font_size);
    }

    // Align planar faces (the reference's `checkbox planar align`, offered as a
    // one-shot action button that aligns the selected faces to the primary face).
    let align = spawn_align_button(commands, page, &mut tab_index, font_size);
    commands.entity(align).insert(ShowWhen::SurfaceAny);

    // The Blinn-Phong normal / specular channels and the PBR channels
    // ([`crate::edit_material`]) share this page and the mode selectors.
    let material =
        crate::edit_material::spawn_material_channels(commands, page, &mut tab_index, font_size);

    TextureTabParts {
        texture: BuildTextureUi {
            page,
            color_swatch,
            texture_swatch,
            matmedia_strip: selectors.matmedia_strip,
            mat_type_radio: selectors.mat_type_radio,
            pbr_type_radio: selectors.pbr_type_radio,
        },
        material,
        media,
    }
}

/// The three material-mode selector entities the mode systems read / write.
struct ModeSelectors {
    /// The `matmedia` tab strip (Material / PBR / Media).
    matmedia_strip: Entity,
    /// The `radio_material_type` group (Texture / Bumpiness / Shininess).
    mat_type_radio: Entity,
    /// The `radio_pbr_type` group (Material / Base / Metallic / Emissive /
    /// Normal).
    pbr_type_radio: Entity,
}

/// Spawn the matmedia tab strip, the material-type radio and the pbr-type radio,
/// returning their entities. The radios each carry their own `ShowWhen` so the
/// material-type radio hides in PBR mode and the pbr-type radio hides in Material
/// mode, mirroring the reference `updateVisibility`.
fn spawn_mode_selectors(
    commands: &mut Commands,
    page: Entity,
    tab_index: &mut i32,
    font_size: f32,
) -> ModeSelectors {
    // matmedia mode switch (Material / PBR / Media). The reference presents the material
    // type as a select box, but here it reads as a tab strip
    // ([`crate::ui_tab`]) so it matches the build floater's tabbed shell; the
    // strip's [`TabStrip::active`] replaces the combo's selection index the mode
    // systems read. Unlike the per-channel editors it carries no [`TexControl`]:
    // switching mode to *view* an object's Blinn-Phong vs PBR values is
    // navigation (like the aspect tabs above it), so it stays usable even on a
    // non-modifiable object whose editors are greyed.
    let matmedia_labels = [
        "build-tex-matmedia-material".to_owned(),
        "build-tex-matmedia-pbr".to_owned(),
        "build-tex-matmedia-media".to_owned(),
    ];
    let matmedia_strip = spawn_tab_strip(
        commands,
        page,
        &TabSpec {
            element: "build-tex-matmedia",
            placement: TabPlacement::BlockStart,
            labels: &matmedia_labels,
            active: MatMedia::Material.radio_index(),
            tab_index: *tab_index,
            font_size,
            strip_width: None,
            ellipsis: DEFAULT_ELLIPSIS,
            translate_labels: true,
            names: &[],
        },
    );
    *tab_index = tab_index.saturating_add(1);

    // material-type radio (Texture / Bumpiness / Shininess).
    let mat_type_row = spawn_row(commands, page, "build-tex-mattype-label", font_size);
    commands.entity(mat_type_row).insert(ShowWhen::MaterialAny);
    let mat_type_labels = [
        "build-tex-mattype-diffuse".to_owned(),
        "build-tex-mattype-normal".to_owned(),
        "build-tex-mattype-specular".to_owned(),
    ];
    let mat_type_radio = spawn_radio_group(
        commands,
        mat_type_row,
        &RadioSpec {
            element: "build-tex-mattype",
            labels: &mat_type_labels,
            active: MatChannel::Diffuse.radio_index(),
            tab_index: *tab_index,
            font_size,
            layout: RadioLayout::Row,
            translate_labels: true,
        },
    );
    commands.entity(mat_type_radio).insert(TexControl);
    *tab_index = tab_index.saturating_add(1);

    // pbr-type radio (Material / Base / Metallic / Emissive / Normal).
    let pbr_type_row = spawn_row(commands, page, "build-tex-pbrtype-label", font_size);
    commands.entity(pbr_type_row).insert(ShowWhen::PbrAny);
    let pbr_type_labels = [
        "build-tex-pbrtype-material".to_owned(),
        "build-tex-pbrtype-base".to_owned(),
        "build-tex-pbrtype-metallic".to_owned(),
        "build-tex-pbrtype-emissive".to_owned(),
        "build-tex-pbrtype-normal".to_owned(),
    ];
    let pbr_type_radio = spawn_radio_group(
        commands,
        pbr_type_row,
        &RadioSpec {
            element: "build-tex-pbrtype",
            labels: &pbr_type_labels,
            active: PbrChannel::Material.radio_index(),
            tab_index: *tab_index,
            font_size,
            layout: RadioLayout::Row,
            translate_labels: true,
        },
    );
    commands.entity(pbr_type_radio).insert(TexControl);
    *tab_index = tab_index.saturating_add(1);

    ModeSelectors {
        matmedia_strip,
        mat_type_radio,
        pbr_type_radio,
    }
}

/// Spawn a labelled numeric-field row tagged with the mode it shows in.
fn spawn_tex_field_row(
    commands: &mut Commands,
    page: Entity,
    label_key: &'static str,
    fields: &[TexField],
    show_when: ShowWhen,
    tab_index: &mut i32,
    font_size: f32,
) {
    let row_entity = spawn_row(commands, page, label_key, font_size);
    commands.entity(row_entity).insert(show_when);
    for &field in fields {
        spawn_tex_field(commands, row_entity, field, tab_index, font_size);
    }
}

/// Whether the agent's region takes a PBR material edit: whether it grants
/// `ModifyMaterialParams`, which every such edit goes to. Second Life grants
/// it and a stock OpenSim does not (`book/src/gridspec/materials.md`), and a
/// region that does not has no PBR material on any face either.
///
/// The reference asks `LLMaterialEditor::capabilitiesAvailable`, which reads
/// the two capabilities a material is *saved* through; the three come and go
/// together on both grids, and this is the one an edit needs.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
struct PbrSupport {
    /// Whether the last capability map carried the cap.
    supported: bool,
}

/// Fold each capability map into [`PbrSupport`].
fn ingest_pbr_capability(
    mut capabilities: MessageReader<SlCapabilities>,
    mut support: ResMut<PbrSupport>,
) {
    for SlCapabilities(map) in capabilities.read() {
        let supported = map.contains_key(CAP_MODIFY_MATERIAL_PARAMS);
        if supported != support.supported {
            info!(
                "this region {} PBR material edits",
                if supported { "takes" } else { "takes no" }
            );
        }
        support.set_if_neq(PbrSupport { supported });
    }
}

/// The matmedia mode the strip may show: `current`, or Material in place of
/// PBR on a region that takes no PBR edit.
const fn mode_the_region_allows(current: MatMedia, pbr_supported: bool) -> MatMedia {
    if matches!(current, MatMedia::Pbr) && !pbr_supported {
        MatMedia::Material
    } else {
        current
    }
}

/// Grey the PBR tab on a region that takes no PBR edit, and leave it for
/// Material where the strip was showing it — the reference's
/// `enableTabButton(…, has_pbr_capabilities)` (`fspanelface.cpp`). The strip
/// itself refuses a switch to a tab so marked.
fn gate_pbr_mode(
    support: Res<PbrSupport>,
    ui: Option<Res<BuildTextureUi>>,
    buttons: Query<(Entity, &TabButton, Has<bevy::ui::InteractionDisabled>)>,
    mut strips: Query<&mut TabStrip>,
    mut commands: Commands,
) {
    let Some(ui) = ui else {
        return;
    };
    let pbr_tab = MatMedia::Pbr.radio_index();
    for (entity, button, disabled) in &buttons {
        if button.strip != ui.matmedia_strip || button.index != pbr_tab {
            continue;
        }
        if support.supported && disabled {
            commands
                .entity(entity)
                .remove::<bevy::ui::InteractionDisabled>();
        } else if !support.supported && !disabled {
            commands
                .entity(entity)
                .insert(bevy::ui::InteractionDisabled);
        }
    }
    if let Ok(mut strip) = strips.get_mut(ui.matmedia_strip) {
        let shown = MatMedia::from_radio_index(strip.active);
        let allowed = mode_the_region_allows(shown, support.supported);
        if allowed != shown {
            strip.active = allowed.radio_index();
        }
    }
}

/// Tracks the object the material-mode auto-select last applied to, so the mode
/// is re-derived only when the selected object changes (the reference's
/// `prev_obj_id` guard) — never every frame, which would fight the user's manual
/// matmedia / channel picks.
#[derive(Resource, Debug, Default)]
struct MatModeSelected {
    /// The primary object the auto-select last ran for.
    last_object: Option<ScopedObjectId>,
}

/// Auto-select the material mode when the primary selection changes: choose the
/// PBR matmedia entry for a face that carries a GLTF render material, the Media
/// entry for a face that carries media, otherwise the Material (Blinn-Phong)
/// entry — the reference `LLPanelFace::updateUI` behaviour where a PBR'd object
/// opens in PBR mode, a media face in Media mode and everything else in Material
/// mode. Only runs on an object change, so the user's later manual matmedia pick
/// stands.
fn auto_select_material_mode(
    tool: Res<EditToolState>,
    selection: Res<SelectionSet>,
    ui: Option<Res<BuildTextureUi>>,
    mut selected: ResMut<MatModeSelected>,
    faces: crate::edit_material::RenderFaceLookup,
    prim_faces: PrimFaceLookup,
    mut strips: Query<&mut TabStrip>,
) {
    if !tool.active {
        selected.last_object = None;
        return;
    }
    let Some(ui) = ui else {
        return;
    };
    let Some(primary) = selection.primary() else {
        selected.last_object = None;
        return;
    };
    if selected.last_object == Some(primary.scoped) {
        return;
    }
    selected.last_object = Some(primary.scoped);
    let face_id = primary_face_index(&selection);
    let has_pbr = faces.material_id(primary.entity, face_id).is_some();
    let has_media = prim_faces
        .current_faces(primary.entity)
        .get(usize::from(face_id))
        .is_some_and(|face| face.media_enabled());
    let current = strips
        .get(ui.matmedia_strip)
        .map_or(MatMedia::Material, |strip| {
            MatMedia::from_radio_index(strip.active)
        });
    let want = auto_mode_for_face(has_pbr, has_media, current);
    // Write the strip's active index directly; the tab widget's
    // `apply_programmatic_tab_selection` reconciles its highlight (`crate::ui_tab`
    // owns the click / arrow path, this is the programmatic one).
    if let Ok(mut strip) = strips.get_mut(ui.matmedia_strip) {
        strip.active = want.radio_index();
    }
}

/// The matmedia mode a newly selected face opens in — the reference's
/// `updateUI` rule: a PBR face opens in PBR mode unless it also carries media
/// and the tab is already showing Media; otherwise a media face opens in Media
/// mode and everything else in Material mode.
pub(crate) const fn auto_mode_for_face(
    has_pbr: bool,
    has_media: bool,
    current: MatMedia,
) -> MatMedia {
    if has_pbr && !(matches!(current, MatMedia::Media) && has_media) {
        MatMedia::Pbr
    } else if has_media {
        MatMedia::Media
    } else {
        MatMedia::Material
    }
}

/// The lowest selected face index of the primary selection (face 0 for a
/// whole-object selection) — the face the tab represents.
pub(crate) fn primary_face_index(selection: &SelectionSet) -> u8 {
    let index = selection
        .primary_faces()
        .and_then(|set| set.iter().map(|face| face.get()).min())
        .unwrap_or(0);
    u8::try_from(index).unwrap_or(0)
}

/// Mirror the three selector widgets' current values into [`MatModeState`] each
/// frame, writing only on a real change so the visibility system reacts once per
/// mode switch.
fn read_material_mode(
    ui: Option<Res<BuildTextureUi>>,
    strips: Query<&TabStrip>,
    radios: Query<&RadioSelection>,
    mut mode: ResMut<MatModeState>,
) {
    let Some(ui) = ui else {
        return;
    };
    let matmedia = strips
        .get(ui.matmedia_strip)
        .map_or(MatMedia::Material, |strip| {
            MatMedia::from_radio_index(strip.active)
        });
    let mat_type = radios
        .get(ui.mat_type_radio)
        .map_or(MatChannel::Diffuse, |radio| {
            MatChannel::from_radio_index(radio.active)
        });
    let pbr_type = radios
        .get(ui.pbr_type_radio)
        .map_or(PbrChannel::Material, |radio| {
            PbrChannel::from_radio_index(radio.active)
        });
    mode.set_if_neq(MatModeState {
        matmedia,
        mat_type,
        pbr_type,
    });
}

/// Show or hide each mode-tagged Texture-tab control by setting its `Node.display`
/// from the current [`MatModeState`] — the reference `updateVisibility`. Runs only
/// when the mode changes.
fn apply_material_mode_visibility(
    mode: Res<MatModeState>,
    mut controls: Query<(&ShowWhen, &mut Node)>,
) {
    if !mode.is_changed() {
        return;
    }
    show_material_mode(*mode, &mut controls);
}

/// Show each mode-tagged control that `mode` shows and hide the rest — the
/// body of [`apply_material_mode_visibility`], which the gallery specimen runs
/// for the mode a fresh window opens in.
fn show_material_mode(mode: MatModeState, controls: &mut Query<(&ShowWhen, &mut Node)>) {
    for (show_when, mut node) in controls {
        let display = if show_when.matches(mode) {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
    }
}

/// The Texture-tab widget handles the sync / reply systems address.
#[derive(Resource, Debug, Clone, Copy)]
pub(crate) struct BuildTextureUi {
    /// The Texture page container, walked to grey every label / value when the
    /// panel gates off.
    page: Entity,
    /// The tint-colour swatch (the colour picker's requester).
    color_swatch: Entity,
    /// The diffuse-texture swatch (the texture picker's requester).
    texture_swatch: Entity,
    /// The `matmedia` tab strip (Material / PBR / Media) — its [`TabStrip::active`] is
    /// read for the mode and written by the per-object auto-select.
    pub(crate) matmedia_strip: Entity,
    /// The `radio_material_type` group (Texture / Bumpiness / Shininess).
    pub(crate) mat_type_radio: Entity,
    /// The `radio_pbr_type` group.
    pub(crate) pbr_type_radio: Entity,
}

/// Spawn a labelled row container, its label at `font_size`, and return it.
pub(crate) fn spawn_row(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    font_size: f32,
) -> Entity {
    let row_entity = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                flex_wrap: FlexWrap::Wrap,
                row_gap: Val::Px(4.0),
                ..row(Val::Px(4.0))
            },
            ChildOf(parent),
        ))
        .id();
    let label = spawn_row_label(commands, row_entity, label_key, font_size);
    // The caption names the controls in the row that name nothing themselves.
    commands.entity(row_entity).insert(LabelledBy(label));
    row_entity
}

/// Spawn one numeric Texture-tab field.
fn spawn_tex_field(
    commands: &mut Commands,
    parent: Entity,
    field: TexField,
    tab_index: &mut i32,
    font_size: f32,
) {
    let index = *tab_index;
    *tab_index = tab_index.saturating_add(1);
    let entity = spawn_spinner(
        commands,
        parent,
        &SpinnerSpec {
            input: TextInputSpec {
                font_size,
                width_glyphs: TEX_FIELD_GLYPHS,
                tab_index: index,
                ..TextInputSpec::new(field.element(), field.input_kind())
            },
            step: field.spin_step(),
        },
    )
    .field;
    commands.entity(entity).insert((field, TexControl));
    // One of a row's fields: named by the caption and its part.
    if let Some(part) = name_part(field.element()) {
        commands.entity(entity).insert(part);
    }
}

/// Spawn one Texture-tab toggle — the shared checkbox widget; returns it so the
/// caller can tag it (e.g. with a `ShowWhen`).
fn spawn_tex_toggle(
    commands: &mut Commands,
    parent: Entity,
    toggle: TexToggle,
    label_key: &'static str,
    tab_index: &mut i32,
    font_size: f32,
) -> Entity {
    let index = *tab_index;
    *tab_index = tab_index.saturating_add(1);
    let checkbox = spawn_checkbox(
        commands,
        parent,
        &CheckboxSpec {
            element: label_key,
            label: label_key.to_owned(),
            tab_index: index,
            font_size,
            translate_label: true,
        },
    );
    commands
        .entity(checkbox.checkbox)
        .insert((toggle, TexControl))
        .observe(handle_tex_toggle_press);
    checkbox.checkbox
}

/// Spawn one Texture-tab combo box for `cycle`, its options the cycle's value
/// labels, tagged [`TexCombo`] so the sync and change handler map it back.
fn spawn_tex_combo(
    commands: &mut Commands,
    parent: Entity,
    cycle: TexCycle,
    tab_index: &mut i32,
    font_size: f32,
) {
    let index = *tab_index;
    *tab_index = tab_index.saturating_add(1);
    let labels: Vec<String> = (0..cycle.count())
        .map(|value| cycle.label_key(value).to_owned())
        .collect();
    let combo = spawn_combo(
        commands,
        parent,
        &ComboSpec {
            element: cycle.element(),
            labels: &labels,
            active: 0,
            tab_index: index,
            font_size,
            translate_labels: true,
        },
    );
    commands.entity(combo).insert((TexCombo(cycle), TexControl));
}

/// Spawn the Align-planar-faces action button; returns the button entity so the
/// caller can tag it (e.g. with a `ShowWhen`).
fn spawn_align_button(
    commands: &mut Commands,
    parent: Entity,
    tab_index: &mut i32,
    font_size: f32,
) -> Entity {
    let button = ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(UiLabel::key("build-tex-align"), "build-tex:align")
            .kind(ButtonKind::Headless)
            .tab_from(tab_index)
            .padding(10.0, 2.0)
            .colors(
                Color::srgba(0.18, 0.18, 0.2, 1.0),
                Color::srgba(0.4, 0.4, 0.45, 1.0),
            )
            // The colour `.sk-build-value` paints — see [`VALUE_CLASS`].
            .label_color(SkinPalette::FALLBACK.text_primary)
            .label_class(VALUE_CLASS)
            .font_size(font_size),
    )
    .button;
    commands
        .entity(button)
        .insert((TexAlignButton, TexControl))
        .observe(handle_tex_align_press);
    button
}

/// Spawn one read-only info row.
fn spawn_info_row(
    commands: &mut Commands,
    parent: Entity,
    info: TexInfo,
    label_key: &'static str,
    font_size: f32,
) {
    let info_row = spawn_row(commands, parent, label_key, font_size);
    commands.spawn((
        Text::default(),
        UiFont::Sans.at(font_size),
        // The colour `.sk-build-value` paints — see [`VALUE_CLASS`].
        TextColor(SkinPalette::FALLBACK.text_primary),
        ClassList::new_with_classes([VALUE_CLASS]),
        info,
        // Named, like every other value node worth pointing at: this line is
        // what tells the user which faces an edit will hit, so a test asking
        // whether the tab followed a face selection has to be able to read it.
        Name::new(format!("build-tex-info:{info:?}")),
        ChildOf(info_row),
    ));
}

/// The representative face the tab displays for the primary selection: the
/// object's decoded entry indexed by its lowest selected face (or face 0 for a
/// whole-object selection), plus a signature of the selected-face set so the
/// snapshot changes when the selection does.
pub(crate) fn representative_face(
    selection: &SelectionSet,
    objects: &ObjectState,
) -> Option<(ScopedObjectId, TextureFace, u64)> {
    let primary = selection.primary()?;
    let scoped = primary.scoped;
    let bytes = objects.texture_entry_of(&scoped)?;
    // The lowest selected face id (face 0 when the whole object is selected).
    let face_id = selection
        .primary_faces()
        .and_then(|set| set.iter().map(|face| face.get()).min())
        .unwrap_or(0);
    let entry = decode_texture_entry(bytes, usize::from(face_id).saturating_add(1));
    let face = *entry.face(usize::from(face_id))?;
    let signature = face_set_signature(selection.primary_faces());
    Some((scoped, face, signature))
}

/// A cheap signature of the selected-face set, so the snapshot changes when the
/// face selection does (order-independent — a sum / count of face ids).
fn face_set_signature(faces: Option<&std::collections::HashSet<PrimFaceId>>) -> u64 {
    match faces {
        None => u64::MAX,
        Some(set) => set
            .iter()
            .map(|face| u64::from(face.get()).wrapping_add(1))
            .fold(0_u64, |acc, value| {
                acc.wrapping_add(value.wrapping_mul(value))
            }),
    }
}

/// The widget queries the sync pass rewrites, bundled to stay inside Bevy's
/// system-parameter limit.
#[derive(bevy::ecs::system::SystemParam)]
struct TexWidgets<'w, 's> {
    /// The numeric fields.
    fields: Query<'w, 's, (Entity, &'static TexField, &'static mut EditableText)>,
    /// The toggle checkboxes, with the marker their tick follows.
    toggles: Query<'w, 's, (Entity, &'static TexToggle, Has<Checked>)>,
    /// The bump / shiny / mapping combos, whose selection index the sync sets from
    /// the representative face (the combo widget reconciles the visible value).
    combos: Query<'w, 's, (&'static TexCombo, &'static mut ComboSelection)>,
    /// The info-line texts.
    infos: Query<'w, 's, (&'static TexInfo, &'static mut Text)>,
    /// The tint-colour swatch value (set from the representative face).
    color_swatch: Query<'w, 's, &'static mut ColorSwatchValue>,
    /// The diffuse-texture swatch value (set from the representative face).
    texture_swatch: Query<'w, 's, &'static mut TextureSwatchValue>,
    /// Every interactive control, gated (pointer-disabled) while nothing is
    /// selected.
    controls: Query<'w, 's, Entity, With<TexControl>>,
    /// The child links, walked from the page to grey every label / value.
    children: Query<'w, 's, &'static Children>,
    /// The subtrees that grey themselves, which the page walk skips.
    own_gates: Query<'w, 's, (), With<OwnGate>>,
    /// The skin class lists on the tab's texts, greyed while nothing is selected.
    class_lists: Query<'w, 's, &'static mut ClassList>,
    /// Commands, to toggle the controls' `InteractionDisabled` / `Pickable`.
    commands: Commands<'w, 's>,
    /// The focused field, which a programmatic rewrite must leave alone.
    focus: Res<'w, InputFocus>,
    /// The font context a programmatic [`EditableText`] rewrite relays through.
    font_cx: ResMut<'w, FontCx>,
    /// The layout context the same rewrite relays through.
    layout_cx: ResMut<'w, LayoutCx>,
}

/// The selection-wide texture-entry edit path: apply an edit to every selected
/// face and send each object's modified entry ([`apply_to_selection`]).
#[derive(bevy::ecs::system::SystemParam)]
struct TexFaceEdit<'w, 's> {
    /// The faces the edit applies to.
    selection: Res<'w, SelectionSet>,
    /// Object properties, for the modify-permission check.
    objects: Res<'w, ObjectState>,
    /// The rendered per-face values the sent entry is rebuilt from.
    prim_faces: PrimFaceLookup<'w, 's>,
    /// Where the `ObjectImage` goes.
    commands: MessageWriter<'w, SlCommand>,
}

impl TexFaceEdit<'_, '_> {
    /// Apply `edit` to every selected face and send each object's entry.
    fn apply(&mut self, edit: impl Fn(&mut TextureFace)) {
        apply_to_selection(
            &self.selection,
            &self.objects,
            &self.prim_faces,
            &mut self.commands,
            edit,
        );
    }
}

/// The per-face walk a live preview paints through, and what it paints — the
/// picker previews and the revert that ends them.
#[derive(bevy::ecs::system::SystemParam)]
struct PreviewPaint<'w, 's> {
    /// Parent → children, to walk a selected object's own faces.
    children: Query<'w, 's, &'static Children>,
    /// Scene identities, to stop that walk at a linkset child object.
    scene: Query<'w, 's, (), With<crate::objects::SceneObject>>,
    /// Each face's Linden index and its material handle — what a preview paints.
    face_materials: Query<
        'w,
        's,
        (
            &'static PrimFaceEntity,
            &'static MeshMaterial3d<FaceMaterial>,
        ),
    >,
    /// Each face's *real* decoded value, the texture `@setcam_textures` draws it
    /// with instead, if any, and its material handle — what a revert repaints
    /// from.
    face_textures: Query<
        'w,
        's,
        (
            &'static FaceTextureDebug,
            Option<&'static ForcedFaceTexture>,
            &'static MeshMaterial3d<FaceMaterial>,
        ),
    >,
    /// The face materials painted.
    materials: ResMut<'w, Assets<FaceMaterial>>,
}

/// Marks a Texture-tab subtree that gates (and greys) its own controls, so the
/// panel-wide greying of [`grey_texture_tab`] leaves it alone.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct OwnGate;

/// Grey (or un-grey) every label / value text under the Texture page by toggling
/// [`crate::edit_params::DISABLED_CLASS`] on each descendant that carries a build
/// label / value class.
/// The reference greys the whole panel while nothing is selected; a single walk
/// from the page covers every control's text without a marker on each.
fn grey_texture_tab(
    page: Entity,
    disabled: bool,
    children: &Query<&Children>,
    own_gates: &Query<(), With<OwnGate>>,
    class_lists: &mut Query<&mut ClassList>,
) {
    let mut stack = vec![page];
    while let Some(entity) = stack.pop() {
        // A subtree with its own enable rule (the Media mode's buttons, live
        // on a face without media) greys itself; the panel gate must not.
        if own_gates.contains(entity) {
            continue;
        }
        if let Ok(kids) = children.get(entity) {
            stack.extend(kids.iter());
        }
        if let Ok(mut class_list) = class_lists.get_mut(entity)
            && (class_list.contains(LABEL_CLASS) || class_list.contains(VALUE_CLASS))
        {
            set_disabled_class(&mut class_list, disabled);
        }
    }
}

/// Populate the Texture-tab widgets from the primary selection's representative
/// face — skipping whichever field the user is editing, and only when the shown
/// snapshot changes (so a just-committed edit is not clobbered before the
/// simulator's confirming update lands).
fn sync_texture_widgets(
    (tool, mode): (Res<EditToolState>, Res<MatModeState>),
    selection: Res<SelectionSet>,
    objects: Res<ObjectState>,
    ui: Option<Res<BuildTextureUi>>,
    mut snapshot: ResMut<TexShownSnapshot>,
    mut widgets: TexWidgets,
    translator: Translator,
) {
    if !tool.active {
        return;
    }
    let current = representative_face(&selection, &objects);
    // Gate the whole panel on selection **and** modify permission — a texture /
    // colour edit is a modify, so the reference greys and disables every control
    // while nothing is selected or the primary is not modifiable (values still
    // show). Applied only on the transition so a stable state does not re-touch
    // every control each frame.
    let modify_ok = selection
        .primary()
        .is_some_and(|node| objects.agent_can_modify(&node.scoped));
    // In Media mode the texture-entry controls shown there (tint, glow, the
    // transforms) place the *media*, so they are refused until the face carries
    // some — Choose… (not a `TexControl`) is how it gets it, and the mode strip
    // stays live to switch back to the material.
    let media_placeable = !mode.is_media()
        || current
            .as_ref()
            .is_some_and(|(_scoped, face, _signature)| face.media_enabled());
    let enabled = current.is_some() && modify_ok && media_placeable;
    if snapshot.enabled != Some(enabled) {
        snapshot.enabled = Some(enabled);
        for control in &widgets.controls {
            if enabled {
                widgets
                    .commands
                    .entity(control)
                    .remove::<bevy::ui::InteractionDisabled>()
                    .insert(Pickable::default());
            } else {
                widgets
                    .commands
                    .entity(control)
                    .insert((bevy::ui::InteractionDisabled, Pickable::IGNORE));
            }
        }
        if let Some(ui) = ui.as_ref() {
            grey_texture_tab(
                ui.page,
                !enabled,
                &widgets.children,
                &widgets.own_gates,
                &mut widgets.class_lists,
            );
        }
    }
    // Only rewrite when the snapshot changes; the focused field is always skipped.
    if snapshot.shown == current {
        return;
    }
    snapshot.shown = current;
    let Some((_scoped, face, _signature)) = current else {
        // Deselected: clear the Texture tab to its neutral state so it never
        // shows a stale prim's details.
        for (entity, _field, mut editor) in &mut widgets.fields {
            if widgets.focus.get() == Some(entity) {
                continue;
            }
            if !editor.value().to_string().is_empty() {
                set_editor_text(
                    &mut editor,
                    "",
                    &mut widgets.font_cx,
                    &mut widgets.layout_cx,
                );
            }
        }
        // Nothing selected: every toggle reads as off.
        let cleared: Vec<Entity> = widgets
            .toggles
            .iter()
            .filter_map(|(entity, _toggle, ticked)| ticked.then_some(entity))
            .collect();
        for entity in cleared {
            widgets.commands.entity(entity).remove::<Checked>();
        }
        for (_combo, mut combo_selection) in &mut widgets.combos {
            if combo_selection.active != 0 {
                combo_selection.active = 0;
            }
        }
        let none = translator.get("build-tex-selection-none");
        for (_info, mut text) in &mut widgets.infos {
            if text.0 != none {
                text.0.clone_from(&none);
            }
        }
        if let Some(ui) = ui {
            if let Ok(mut swatch) = widgets.color_swatch.get_mut(ui.color_swatch)
                && swatch.0 != Color::WHITE
            {
                swatch.0 = Color::WHITE;
            }
            let nil = TextureKey::from(Uuid::nil());
            if let Ok(mut swatch) = widgets.texture_swatch.get_mut(ui.texture_swatch)
                && swatch.0 != nil
            {
                swatch.0 = nil;
            }
        }
        return;
    };

    show_texture_face(
        &face,
        &faces_summary(&selection, &translator),
        ui.as_deref(),
        &mut widgets,
    );
}

/// Draw one representative `face` into the Texture tab: the numeric fields
/// (skipping the focused one), the toggle ticks, the combos, the face-summary
/// line (`faces_line`) and the colour / texture swatches. The drawing half of
/// [`sync_texture_widgets`], which the gallery specimen calls with a sample
/// face.
fn show_texture_face(
    face: &TextureFace,
    faces_line: &str,
    ui: Option<&BuildTextureUi>,
    widgets: &mut TexWidgets<'_, '_>,
) {
    for (entity, field, mut editor) in &mut widgets.fields {
        if widgets.focus.get() == Some(entity) {
            continue;
        }
        let want = format_tex_value(*field, field.display_value(face));
        if editor.value().to_string() != want {
            set_editor_text(
                &mut editor,
                &want,
                &mut widgets.font_cx,
                &mut widgets.layout_cx,
            );
        }
    }
    let ticks: Vec<(Entity, bool, bool)> = widgets
        .toggles
        .iter()
        .map(|(entity, toggle, ticked)| (entity, toggle.get(face), ticked))
        .collect();
    for (entity, on, ticked) in ticks {
        if on && !ticked {
            widgets.commands.entity(entity).insert(Checked);
        } else if !on && ticked {
            widgets.commands.entity(entity).remove::<Checked>();
        }
    }
    for (combo, mut selection) in &mut widgets.combos {
        let want = combo.0.index(face);
        if selection.active != want {
            selection.active = want;
        }
    }
    for (info, mut text) in &mut widgets.infos {
        let want = match info {
            TexInfo::Faces => faces_line,
        };
        if text.0 != want {
            want.clone_into(&mut text.0);
        }
    }
    // The colour / texture swatches follow the representative face.
    if let Some(ui) = ui {
        if let Ok(mut swatch) = widgets.color_swatch.get_mut(ui.color_swatch) {
            let want = Color::srgb_u8(
                byte_at(face.color, 0),
                byte_at(face.color, 1),
                byte_at(face.color, 2),
            );
            if swatch.0 != want {
                swatch.0 = want;
            }
        }
        if let Ok(mut swatch) = widgets.texture_swatch.get_mut(ui.texture_swatch)
            && swatch.0 != face.texture_id
        {
            swatch.0 = face.texture_id;
        }
    }
}

/// The texture a new prim is rezzed with (the reference's default plywood),
/// which the gallery specimen's sample face shows.
const PLYWOOD_TEXTURE: u128 = 0x8955_6747_24cb_43ed_920b_47ca_ed15_465f;

/// Fill the Texture tab of a Build Tools specimen with a sample face — the
/// plywood texture under a warm tint with a little glow, repeated twice across
/// — and open it on the mode a fresh window shows, both drawn by the same
/// [`show_material_mode`] and [`show_texture_face`] the live systems use.
/// Queued, so it runs once the widgets [`spawn_texture_tab_into`] spawned
/// exist.
pub(crate) fn fill_texture_tab_specimen(commands: &mut Commands, parts: TextureTabParts) {
    commands.queue(move |world: &mut World| {
        if let Err(error) = world.run_system_cached_with(show_texture_specimen, parts.texture) {
            warn!("build tools specimen: the sample face was not drawn: {error}");
        }
    });
}

/// The specimen's one-shot: show the default mode's controls and draw the
/// sample face into them.
fn show_texture_specimen(
    In(ui): In<BuildTextureUi>,
    translator: Translator,
    mut widgets: TexWidgets,
    mut controls: Query<(&ShowWhen, &mut Node)>,
) {
    show_material_mode(MatModeState::default(), &mut controls);
    let face = TextureFace {
        color: [255, 232, 200, 255],
        scale_s: 2.0,
        scale_t: 2.0,
        glow: 0.05,
        ..TextureFace::new(TextureKey::from(Uuid::from_u128(PLYWOOD_TEXTURE)))
    };
    show_texture_face(
        &face,
        &translator.get("build-tex-faces-all"),
        Some(&ui),
        &mut widgets,
    );
}

/// The selected-face summary line: "all faces" for a whole-object selection, else
/// the chosen-face count.
fn faces_summary(selection: &SelectionSet, translator: &Translator) -> String {
    match selection.primary_faces() {
        None => translator.get("build-tex-faces-all"),
        Some(set) => {
            let count = i64::try_from(set.len()).unwrap_or(i64::MAX);
            translator.format(
                "build-tex-faces-count",
                &TransArgs::new().int("count", count),
            )
        }
    }
}

/// Format one field's value the way the tab displays it (integers for
/// colour / transparency, three decimals otherwise).
fn format_tex_value(field: TexField, value: f32) -> String {
    match field.input_kind() {
        TextInputKind::Integer => round_to_i64(value).to_string(),
        _float => format!("{value:.3}"),
    }
}

/// Commit numeric Texture-tab edits: on `Enter` in a focused field, when focus
/// leaves one, or when its spinner steps it ([`FieldCommits`]), apply the one
/// attribute to the selected faces and send the modified entry.
fn commit_texture_fields(
    tool: Res<EditToolState>,
    mut commits: FieldCommits,
    fields: Query<(Entity, &TexField, &EditableText)>,
    mut tex: TexFaceEdit,
) {
    if !tool.active {
        commits.reset();
        return;
    }
    for commit in commits.take(|entity| fields.contains(entity)) {
        let Ok((_entity, &field, editor)) = fields.get(commit.field) else {
            continue;
        };
        let Some(value) = parse_tex_value(field.input_kind(), &commit.text(editor)) else {
            continue;
        };
        tex.apply(|face| {
            field.apply(face, value);
        });
    }
}

/// Flip a Texture-tab toggle on the selected faces.
fn handle_tex_toggle_press(
    change: On<ValueChange<bool>>,
    toggles: Query<&TexToggle>,
    tex: Option<TexFaceEdit>,
) {
    // Absent only in the gallery / `ui_test` hosts, whose specimen has no
    // session behind it.
    let Some(mut tex) = tex else {
        return;
    };
    // The faces decide, not the box: the widget has moved its own tick already
    // and the sync pass puts it back where the selection says.
    let Ok(&toggle) = toggles.get(change.source) else {
        return;
    };
    // Read the current value off the primary's representative face, then flip it
    // for every selected face.
    let current = representative_face(&tex.selection, &tex.objects)
        .is_some_and(|(_scoped, face, _sig)| toggle.get(&face));
    tex.apply(|face| {
        toggle.set(face, !current);
    });
}

/// Apply a Texture-tab combo's user pick to the selected faces: map the changed
/// combo back to its packed attribute ([`TexCombo`]) and set the chosen value on
/// every selected face. Reads [`ComboChanged`] (a **user** pick only), so the
/// display sync setting a combo's index never loops back into a send.
fn apply_tex_combo_changes(
    mut changes: MessageReader<ComboChanged>,
    combos: Query<&TexCombo>,
    mut tex: TexFaceEdit,
) {
    for change in changes.read() {
        let Ok(combo) = combos.get(change.combo) else {
            continue;
        };
        let cycle = combo.0;
        let value = change.active;
        tex.apply(|face| {
            cycle.set(face, value);
        });
    }
}

/// Apply a colour from the colour picker to the selected faces' tint (RGB only,
/// the reference's `sendColor` — transparency is its own field). A **live**
/// (non-final) update previews the colour on the faces' materials in place — no
/// wire send, so a drag does not flood the simulator — and only the **committed**
/// (OK) colour is sent as an `ObjectImage`; a Cancel's revert preview restores
/// the opened-on colour. Ignores a reply for any other requester.
fn apply_color_picked(
    mut picks: MessageReader<ColorPicked>,
    ui: Option<Res<BuildTextureUi>>,
    mut tex: TexFaceEdit,
    mut paint: PreviewPaint,
) {
    let Some(ui) = ui else {
        return;
    };
    for pick in picks.read() {
        if pick.requester != ui.color_swatch {
            continue;
        }
        if pick.final_pick {
            // Commit: send the whole modified entry; the sim echo re-tessellates
            // the faces with the final colour.
            let srgba = pick.color.to_srgba();
            let rgb = [
                round_to_byte(srgba.red * 255.0),
                round_to_byte(srgba.green * 255.0),
                round_to_byte(srgba.blue * 255.0),
            ];
            tex.apply(|face| {
                for (index, byte) in rgb.iter().enumerate() {
                    set_byte(&mut face.color, index, *byte);
                }
            });
        } else {
            // Live preview: tint the selected faces' materials in place, keeping
            // each face's current alpha (transparency).
            preview_face_tint(
                &tex.selection,
                pick.color,
                &paint.children,
                &paint.scene,
                &paint.face_materials,
                &mut paint.materials,
            );
        }
    }
}

/// Tint the selected faces' materials to `color` in place (keeping each face's
/// current alpha) — the colour picker's live preview, with no wire send. Walks
/// each selected object's own faces (stopping at linkset-child objects) and, for
/// a per-face selection, only the chosen faces.
fn preview_face_tint(
    selection: &SelectionSet,
    color: Color,
    children: &Query<&Children>,
    scene: &Query<(), With<crate::objects::SceneObject>>,
    face_materials: &Query<(&PrimFaceEntity, &MeshMaterial3d<FaceMaterial>)>,
    materials: &mut Assets<FaceMaterial>,
) {
    for node in selection.iter() {
        let wanted = node.faces.as_ref();
        let mut stack = vec![node.entity];
        while let Some(entity) = stack.pop() {
            if entity != node.entity && scene.get(entity).is_ok() {
                continue;
            }
            if let Ok((marker, material)) = face_materials.get(entity)
                && wanted.is_none_or(|set| set.contains(&marker.face_id))
                && let Some(mut standard) = materials.get_mut(&material.0)
            {
                let alpha = standard.base.base_color.alpha();
                standard.base.base_color = color.with_alpha(alpha);
            }
            if let Ok(list) = children.get(entity) {
                for child in list.iter() {
                    stack.push(child);
                }
            }
        }
    }
}

/// The live texture-preview target: the texture the picker last previewed on the
/// selected faces (and whether it has been painted onto their materials yet). A
/// non-final [`TexturePicked`] sets it; the [`drive_texture_preview`] driver
/// paints it once the image decodes; a commit clears it (the sim echo rebuilds).
#[derive(Resource, Debug, Default)]
struct TexturePreview {
    /// The texture to show live, or `None` when not previewing.
    texture: Option<TextureKey>,
    /// Whether the current [`texture`](Self::texture) has been painted on.
    applied: bool,
    /// The object entity being previewed, so the preview can be reverted if the
    /// selection moves off it (a deselect while the picker is open).
    object: Option<Entity>,
}

/// Apply a texture chosen in the texture picker to the selected faces' diffuse.
/// A **live** (non-final) pick previews the texture on the faces' materials in
/// place — no wire send — and only the **committed** (OK) texture is sent as an
/// `ObjectImage` (the reference's `sendTexture` / `selectionSetImage`); a
/// Cancel's revert preview restores the opened-on texture. Ignores a reply for
/// any other requester.
fn apply_texture_picked(
    mut picks: MessageReader<TexturePicked>,
    ui: Option<Res<BuildTextureUi>>,
    mut preview: ResMut<TexturePreview>,
    mut textures: ResMut<crate::textures::TextureManager>,
    mut tex: TexFaceEdit,
) {
    let Some(ui) = ui else {
        return;
    };
    for pick in picks.read() {
        if pick.requester != ui.texture_swatch {
            continue;
        }
        if pick.final_pick {
            // Commit: send the whole modified entry; the sim echo re-tessellates
            // the faces with the final texture, so stop previewing.
            let texture = pick.texture;
            tex.apply(|face| {
                face.texture_id = texture;
            });
            preview.texture = None;
            preview.object = None;
        } else {
            // Live preview: paint the texture on the selected faces once it
            // decodes ([`drive_texture_preview`]); request the decode now.
            textures.request_boosted(pick.texture, AVATAR_BOOST_PRIORITY);
            preview.texture = Some(pick.texture);
            preview.object = tex.selection.primary().map(|node| node.entity);
        }
        preview.applied = false;
    }
}

/// Paint the live texture preview onto the selected faces' materials once its
/// image decodes: an absent texture clears the material's texture (flat tint), a
/// decoded one swaps it in, and a not-yet-decoded one waits. Runs only while a
/// preview is active and unpainted, so it is a no-op once settled.
fn drive_texture_preview(
    mut preview: ResMut<TexturePreview>,
    selection: Res<SelectionSet>,
    store: Res<crate::world_api::DecodedTextures>,
    mut images: ResMut<Assets<Image>>,
    mut paint: PreviewPaint,
) {
    let Some(texture) = preview.texture else {
        return;
    };
    if preview.applied {
        return;
    }
    let image = match store.diffuse_image(texture, &mut images) {
        crate::textures::DiffuseImage::Absent => None,
        crate::textures::DiffuseImage::Ready(handle) => Some(handle),
        // Not decoded yet; try again next frame (the request was already sent).
        crate::textures::DiffuseImage::Pending => return,
    };
    preview_face_texture(
        &selection,
        image,
        &paint.children,
        &paint.scene,
        &paint.face_materials,
        &mut paint.materials,
    );
    preview.applied = true;
}

/// Revert a live texture preview when the selection moves off the previewed
/// object (a deselect, or selecting a different object, while the picker is still
/// open): restore that object's faces' `base_color_texture` to the texture they
/// are drawn with — their real (`FaceTextureDebug`) one, or the one
/// `@setcam_textures` forces — since the entry was never committed. A no-op
/// while the previewed object is still primary, or when nothing is previewing.
fn revert_texture_preview_on_deselect(
    mut preview: ResMut<TexturePreview>,
    selection: Res<SelectionSet>,
    store: Res<crate::world_api::DecodedTextures>,
    mut images: ResMut<Assets<Image>>,
    mut paint: PreviewPaint,
) {
    let Some(object) = preview.object else {
        return;
    };
    if preview.texture.is_none() {
        return;
    }
    if selection.primary().map(|node| node.entity) == Some(object) {
        // Still editing this object — keep previewing.
        return;
    }
    let mut stack = vec![object];
    while let Some(entity) = stack.pop() {
        if entity != object && paint.scene.get(entity).is_ok() {
            continue;
        }
        if let Ok((FaceTextureDebug(face), forced, material)) = paint.face_textures.get(entity) {
            let drawn = drawn_face(face, forced);
            let image = match store.diffuse_image(drawn.texture_id, &mut images) {
                crate::textures::DiffuseImage::Absent => None,
                crate::textures::DiffuseImage::Ready(handle) => Some(handle),
                // The real texture is not decoded (unusual — it was rendering);
                // leave it, a later re-tessellation restores it.
                crate::textures::DiffuseImage::Pending => continue,
            };
            if let Some(mut standard) = paint.materials.get_mut(&material.0) {
                standard.base.base_color_texture = image;
            }
        }
        if let Ok(list) = paint.children.get(entity) {
            for child in list.iter() {
                stack.push(child);
            }
        }
    }
    preview.texture = None;
    preview.object = None;
    preview.applied = false;
}

/// Swap the selected faces' materials' `base_color_texture` to `image` (or clear
/// it when `None`) in place — the texture picker's live preview, keeping each
/// face's tint. Walks each selected object's own faces (stopping at linkset-child
/// objects) and, for a per-face selection, only the chosen faces.
fn preview_face_texture(
    selection: &SelectionSet,
    image: Option<Handle<Image>>,
    children: &Query<&Children>,
    scene: &Query<(), With<crate::objects::SceneObject>>,
    face_materials: &Query<(&PrimFaceEntity, &MeshMaterial3d<FaceMaterial>)>,
    materials: &mut Assets<FaceMaterial>,
) {
    for node in selection.iter() {
        let wanted = node.faces.as_ref();
        let mut stack = vec![node.entity];
        while let Some(entity) = stack.pop() {
            if entity != node.entity && scene.get(entity).is_ok() {
                continue;
            }
            if let Ok((marker, material)) = face_materials.get(entity)
                && wanted.is_none_or(|set| set.contains(&marker.face_id))
                && let Some(mut standard) = materials.get_mut(&material.0)
            {
                standard.base.base_color_texture.clone_from(&image);
            }
            if let Ok(list) = children.get(entity) {
                for child in list.iter() {
                    stack.push(child);
                }
            }
        }
    }
}

/// The per-face lookup a commit uses to rebuild an object's texture entry from
/// its **rendered** faces.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct PrimFaceLookup<'w, 's> {
    /// Parent → children, to walk an object's own face entities.
    children: Query<'w, 's, &'static Children>,
    /// Each face's Linden index and its current decoded [`TextureFace`] — the
    /// ground truth of what the face renders (correct texture id, tint, repeats,
    /// …), so an edit preserves every attribute it does not touch and every
    /// unedited face keeps its value.
    faces: Query<'w, 's, (&'static PrimFaceEntity, &'static FaceTextureDebug)>,
    /// Scene identities, to stop the walk at a linkset child object.
    scene: Query<'w, 's, (), With<crate::objects::SceneObject>>,
}

impl PrimFaceLookup<'_, '_> {
    /// The object's current per-face [`TextureFace`]s, indexed by Linden face id
    /// (`0..=max`), read from what each face actually renders
    /// ([`FaceTextureDebug`]) rather than by re-decoding the stored blob — so a
    /// re-sent entry carries every face's real value, not a face-count-dependent
    /// approximation. A gap (a face with no rendered geometry) is filled with the
    /// neutral default. Empty when the object has no rendered faces. Stops at any
    /// descendant that is its own scene object (a linkset child).
    pub(crate) fn current_faces(&self, root: Entity) -> Vec<TextureFace> {
        let mut by_id: Vec<(u16, TextureFace)> = Vec::new();
        let mut stack = vec![root];
        while let Some(entity) = stack.pop() {
            if entity != root && self.scene.get(entity).is_ok() {
                continue;
            }
            if let Ok((marker, FaceTextureDebug(face))) = self.faces.get(entity) {
                by_id.push((marker.face_id.get(), *face));
            }
            if let Ok(list) = self.children.get(entity) {
                for child in list.iter() {
                    stack.push(child);
                }
            }
        }
        let Some(max) = by_id.iter().map(|(id, _)| *id).max() else {
            return Vec::new();
        };
        let count = usize::from(max).saturating_add(1);
        let default = TextureFace::new(TextureKey::from(Uuid::nil()));
        let mut faces = vec![default; count];
        for (id, face) in by_id {
            if let Some(slot) = faces.get_mut(usize::from(id)) {
                *slot = face;
            }
        }
        faces
    }
}

/// Apply `edit` to every selected face of every selected object and send each
/// object's modified `TextureEntry` as an `ObjectImage` — the shared spine of
/// the field / toggle / cycle / colour / texture commits. The entry is rebuilt
/// from the object's **rendered** per-face values ([`PrimFaceLookup::current_faces`]),
/// so `edit` — which mutates one attribute of a face — leaves every other
/// attribute and every unedited face exactly as it was (a colour edit keeps the
/// face's texture, an unedited face keeps its tint).
fn apply_to_selection(
    selection: &SelectionSet,
    objects: &ObjectState,
    prim_faces: &PrimFaceLookup,
    commands: &mut MessageWriter<SlCommand>,
    edit: impl Fn(&mut TextureFace),
) {
    for node in selection.iter() {
        let scoped = node.scoped();
        let faces = prim_faces.current_faces(node.entity);
        if faces.is_empty() {
            continue;
        }
        let mut entry = TextureEntry { faces };
        let face_count = entry.faces.len();
        let indices = node_face_indices(node, face_count);
        log_face_edit(scoped, &indices, &entry, "before");
        let touched = apply_edit_to_faces(&mut entry, indices, &edit);
        if !touched {
            continue;
        }
        log_face_edit(scoped, &[], &entry, "sent");
        commands.write(SlCommand(Command::SetObjectImage {
            local_id: scoped,
            media_url: objects.media_url_of(&scoped),
            texture_entry: entry,
        }));
    }
}

/// Log one commit's entry at [`TEXTURE_EDIT_LOG_TARGET`]: the faces the lookup
/// found, the indices the edit hits (`stage = "before"`) and the per-face tint /
/// texture the commit puts on the wire (`stage = "sent"`).
fn log_face_edit(
    scoped: ScopedObjectId,
    indices: &[usize],
    entry: &TextureEntry,
    stage: &'static str,
) {
    if !bevy::log::tracing::enabled!(target: TEXTURE_EDIT_LOG_TARGET, bevy::log::Level::DEBUG) {
        return;
    }
    let faces: Vec<String> = entry
        .faces
        .iter()
        .enumerate()
        .map(|(index, face)| {
            format!(
                "{index}:rgba{:?} tex={} glow={:.2} mat={}",
                face.color,
                face.texture_id.uuid().simple(),
                face.glow,
                face.material_id.is_some_and(|id| !id.is_nil()),
            )
        })
        .collect();
    debug!(
        target: TEXTURE_EDIT_LOG_TARGET,
        "{stage} object {scoped}: {} rendered faces, editing {indices:?} — {}",
        entry.faces.len(),
        faces.join(" | "),
    );
}

/// The Linden face indices a selection node's edit hits: its chosen faces, or
/// every face (0..`face_count`) when the whole object is selected.
pub(crate) fn node_face_indices(
    node: &crate::world_api::SelectedNode,
    face_count: usize,
) -> Vec<usize> {
    match &node.faces {
        Some(set) => set
            .iter()
            .map(|face| usize::from(face.get()))
            .filter(|index| *index < face_count)
            .collect(),
        None => (0..face_count).collect(),
    }
}

/// Apply `edit` to each of `indices` in `entry`; returns whether any face was
/// touched.
fn apply_edit_to_faces(
    entry: &mut TextureEntry,
    indices: Vec<usize>,
    edit: &impl Fn(&mut TextureFace),
) -> bool {
    let mut touched = false;
    for index in indices {
        if let Some(face) = entry.faces.get_mut(index) {
            edit(face);
            touched = true;
        }
    }
    touched
}

/// The Align-planar-faces action (implemented in [`crate::edit_texture_align`]).
fn handle_tex_align_press(
    press: On<PointerPress>,
    _buttons: Query<&TexAlignButton>,
    globals: Query<&GlobalTransform>,
    session: Option<(
        Res<crate::legacy_materials::LegacyMaterialManager>,
        TexFaceEdit,
    )>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    // Absent only in the gallery / `ui_test` hosts.
    let Some((legacy, mut tex)) = session else {
        return;
    };
    crate::edit_texture_align::align_planar_faces(
        &tex.selection,
        &tex.objects,
        &tex.prim_faces,
        &legacy,
        &globals,
        &mut tex.commands,
    );
}

// ---------------------------------------------------------------------------
// Small numeric helpers (kept free of the disallowed `as` / indexing lints).
// ---------------------------------------------------------------------------

/// The byte at `index` of an RGBA quad (0 outside 0..4).
fn byte_at(color: [u8; 4], index: usize) -> u8 {
    color.get(index).copied().unwrap_or(0)
}

/// Set the byte at `index` of an RGBA quad (a no-op outside 0..4).
fn set_byte(color: &mut [u8; 4], index: usize, value: u8) {
    if let Some(slot) = color.get_mut(index) {
        *slot = value;
    }
}

/// Round a display value to a colour byte, clamped to 0..=255.
const fn round_to_byte(value: f32) -> u8 {
    let clamped = value.clamp(0.0, 255.0).round();
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..=255 and rounded, so the f32 → u8 narrowing is exact"
    )]
    let byte = clamped as u8;
    byte
}

/// Round a display value to the integer a colour / transparency field shows.
const fn round_to_i64(value: f32) -> i64 {
    let rounded = value.round();
    if rounded.is_finite() {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "a bounded colour / transparency entry, finite and small"
        )]
        let int = rounded as i64;
        int
    } else {
        0
    }
}

/// Parse one committed field value.
pub(crate) fn parse_tex_value(kind: TextInputKind, text: &str) -> Option<f32> {
    match kind.parse(text.trim())? {
        TextInputValue::Float(value) => {
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                reason = "f64 → f32 at the field boundary; the value is a bounded surface entry"
            )]
            let value = value as f32;
            value.is_finite().then_some(value)
        }
        TextInputValue::Integer(value) => {
            #[expect(
                clippy::as_conversions,
                clippy::cast_precision_loss,
                reason = "a small bounded colour / transparency integer widens exactly to f32"
            )]
            let value = value as f32;
            Some(value)
        }
        _other => None,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{TextureFace, TextureKey, Uuid};

    use super::{
        PbrSupport, TexCycle, TexField, TexToggle, ingest_pbr_capability, mode_the_region_allows,
        round_to_byte,
    };
    use crate::world_api::MatMedia;
    use bevy::prelude::*;
    use sl_client_bevy::{CAP_MODIFY_MATERIAL_PARAMS, SlCapabilities};
    use std::collections::HashMap;

    /// A region that takes no PBR edit shows Material where the strip would
    /// show PBR, and leaves the other modes alone; one that does shows what
    /// was picked.
    #[test]
    fn pbr_mode_needs_a_region_that_takes_the_edit() {
        assert_eq!(
            mode_the_region_allows(MatMedia::Pbr, false),
            MatMedia::Material
        );
        assert_eq!(mode_the_region_allows(MatMedia::Pbr, true), MatMedia::Pbr);
        for mode in [MatMedia::Material, MatMedia::Media] {
            assert_eq!(mode_the_region_allows(mode, false), mode);
            assert_eq!(mode_the_region_allows(mode, true), mode);
        }
    }

    /// PBR support follows the capability map: granted with
    /// `ModifyMaterialParams` in it, gone again with a map that has none (a
    /// teleport to a region that grants none).
    #[test]
    fn pbr_support_follows_the_capability_map() {
        let mut app = App::new();
        app.add_message::<SlCapabilities>()
            .init_resource::<PbrSupport>()
            .add_systems(Update, ingest_pbr_capability);
        app.update();
        assert!(!app.world().resource::<PbrSupport>().supported);

        let granted = HashMap::from([(
            CAP_MODIFY_MATERIAL_PARAMS.to_owned(),
            "http://127.0.0.1/cap".to_owned(),
        )]);
        app.world_mut().write_message(SlCapabilities(granted));
        app.update();
        assert!(app.world().resource::<PbrSupport>().supported);

        app.world_mut()
            .write_message(SlCapabilities(HashMap::new()));
        app.update();
        assert!(!app.world().resource::<PbrSupport>().supported);
    }

    /// A neutral face for tests.
    fn face() -> TextureFace {
        TextureFace::new(TextureKey::from(Uuid::nil()))
    }

    /// Transparency round-trips through the alpha byte (0 % ⇒ opaque, 100 % ⇒
    /// clear).
    #[test]
    fn transparency_applies() {
        let mut f = face();
        TexField::Transparency.apply(&mut f, 25.0);
        // 25 % transparent ⇒ alpha 75 % ⇒ round(0.75 * 255) = 191.
        assert_eq!(f.color.get(3).copied(), Some(191));
        assert!((TexField::Transparency.display_value(&f) - 25.0).abs() < 1.0);
    }

    /// Rotation is entered in degrees and stored in radians.
    #[test]
    fn rotation_is_degrees_over_radians() {
        let mut f = face();
        TexField::Rotation.apply(&mut f, 90.0);
        assert!((f.rotation - core::f32::consts::FRAC_PI_2).abs() < 1.0e-4);
        assert!((TexField::Rotation.display_value(&f) - 90.0).abs() < 1.0e-3);
    }

    /// The planar-texgen ×2 display quirk: a planar face shows twice its stored
    /// repeats, and an entered value is halved back on the way in.
    #[test]
    fn planar_repeats_double_on_display() {
        let mut f = face();
        TexCycle::TexGen.set(&mut f, 1);
        assert!(f.is_planar_texgen());
        TexField::RepeatU.apply(&mut f, 4.0);
        assert!((f.scale_s - 2.0).abs() < 1.0e-6);
        assert!((TexField::RepeatU.display_value(&f) - 4.0).abs() < 1.0e-6);
    }

    /// Bump / shiny / full-bright pack into the one byte without disturbing one
    /// another.
    #[test]
    fn packed_byte_fields_are_independent() {
        let mut f = face();
        TexCycle::Bump.set(&mut f, 5);
        TexCycle::Shininess.set(&mut f, 2);
        TexToggle::Fullbright.set(&mut f, true);
        assert_eq!(f.bumpmap(), 5);
        assert_eq!(f.shininess(), 2);
        assert!(f.fullbright());
        // Clearing full-bright leaves bump / shiny intact.
        TexToggle::Fullbright.set(&mut f, false);
        assert!(!f.fullbright());
        assert_eq!(f.bumpmap(), 5);
        assert_eq!(f.shininess(), 2);
    }

    /// The colour byte rounder clamps and rounds.
    #[test]
    fn byte_rounder_clamps() {
        assert_eq!(round_to_byte(-5.0), 0);
        assert_eq!(round_to_byte(300.0), 255);
        assert_eq!(round_to_byte(127.6), 128);
    }

    /// The whole commit path for a whole-object edit, over a box's six rendered
    /// faces: the per-face lookup, the face-index expansion, the edit, and the
    /// wire round-trip.
    ///
    /// The guard is [[viewer-transparency-all-faces-skips-top]] — a report that a
    /// Transparency edit with **no** individual face selected leaves a cube's
    /// **top** face alone. A box's top cap is Linden face **0** (the profile
    /// emits `add_cap(PATH_BEGIN)` first, `sl-prim/src/profile.rs`), which is
    /// exactly the index a range-end off-by-one cannot miss but a
    /// `saturating_sub` / "skip the first" slip can — so it is pinned here.
    #[test]
    fn a_whole_object_edit_reaches_every_face_including_the_top_cap() {
        use bevy::app::App;
        use bevy::ecs::message::Messages;
        use bevy::prelude::{ChildOf, MessageWriter, Res, Update};
        use sl_client_bevy::{
            Command, PrimFaceId, SlCommand, TextureEntry, decode_texture_entry,
            encode_texture_entry,
        };

        use crate::objects::{FaceTextureDebug, PrimFaceEntity};
        use crate::world_api::{ObjectState, SelectionSet};

        use super::{PrimFaceLookup, apply_to_selection};

        /// A box's six faces: the top cap (0), the four sides (1..=4) and the
        /// bottom cap (5) — all opaque, as a freshly rezzed prim's are.
        const FACE_COUNT: u16 = 6;

        /// The commit under test: the Transparency field's whole-object apply.
        fn commit(
            selection: Res<SelectionSet>,
            objects: Res<ObjectState>,
            prim_faces: PrimFaceLookup,
            mut commands: MessageWriter<SlCommand>,
        ) {
            apply_to_selection(&selection, &objects, &prim_faces, &mut commands, |face| {
                TexField::Transparency.apply(face, 50.0);
            });
        }

        let mut app = App::new();
        app.add_message::<SlCommand>()
            .init_resource::<ObjectState>()
            .add_systems(Update, commit);

        // The scene shape the world layer builds: the object entity, its
        // geometry holder child, and one face entity per rendered face.
        let object = app.world_mut().spawn_empty().id();
        let geometry = app.world_mut().spawn(ChildOf(object)).id();
        for face_id in 0..FACE_COUNT {
            let _face = app.world_mut().spawn((
                PrimFaceEntity {
                    face_id: PrimFaceId::new(face_id),
                },
                FaceTextureDebug(face()),
                ChildOf(geometry),
            ));
        }
        let mut selection = SelectionSet::default();
        selection.insert(scoped(), full(), object);
        assert!(
            selection.primary().is_some_and(|node| node.faces.is_none()),
            "an ordinary object selection means every face"
        );
        app.insert_resource(selection);

        app.update();

        let sent: Vec<TextureEntry> = {
            let messages = app.world().resource::<Messages<SlCommand>>();
            let mut cursor = messages.get_cursor();
            cursor
                .read(messages)
                .filter_map(|command| match &command.0 {
                    Command::SetObjectImage { texture_entry, .. } => Some(texture_entry.clone()),
                    _other => None,
                })
                .collect()
        };
        assert_eq!(sent.len(), 1, "one ObjectImage for the one selected object");
        for entry in &sent {
            assert_eq!(
                entry.faces.len(),
                usize::from(FACE_COUNT),
                "the entry covers every rendered face"
            );
            // 50 % transparent ⇒ alpha round(0.5 * 255) = 128, on every face —
            // the top cap (0) and the bottom cap (5) as much as the sides.
            for (index, face) in entry.faces.iter().enumerate() {
                assert_eq!(
                    face.color.get(3).copied(),
                    Some(128),
                    "face {index} took the transparency edit"
                );
            }
            // …and survives the wire packing the simulator decodes: the
            // run-length form writes the *last* face as the field default, so a
            // face silently dropped from the packing would decode as opaque.
            let decoded =
                decode_texture_entry(&encode_texture_entry(entry), usize::from(FACE_COUNT));
            for (index, face) in decoded.faces.iter().enumerate() {
                assert_eq!(
                    face.color.get(3).copied(),
                    Some(128),
                    "face {index} kept its transparency across the wire"
                );
            }
        }
    }

    /// A scoped id for the selection tests.
    fn scoped() -> sl_client_bevy::ScopedObjectId {
        sl_client_bevy::ScopedObjectId {
            circuit: sl_client_bevy::CircuitId::new(1),
            id: sl_client_bevy::RegionLocalObjectId(1),
        }
    }

    /// A full object key for the selection tests.
    fn full() -> sl_client_bevy::ObjectKey {
        sl_client_bevy::ObjectKey::from(Uuid::from_u128(1))
    }
}
