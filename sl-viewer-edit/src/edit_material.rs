//! The Texture tab's **material channels** (`viewer-face-materials-pbr`): the
//! Blinn-Phong legacy `LLMaterial` (normal / specular maps + glossiness /
//! environment / specular colour + the diffuse alpha mode / mask cutoff) and the
//! PBR (GLTF) render-material channels, alongside the diffuse channel that
//! [`crate::edit_texture`] owns.
//!
//! # Model
//!
//! - The three selector widgets (matmedia combo, material-type radio, pbr-type
//!   radio) and the shared [`MatModeState`] / `ShowWhen` visibility live in
//!   [`crate::edit_texture`]; this module spawns and drives the per-channel
//!   editors that appear under them.
//! - **Blinn-Phong (`LLMaterial`)**: the normal / specular map swatches, their
//!   repeats / offset / rotation, glossiness, environment intensity, specular
//!   colour and the diffuse alpha mode / mask cutoff all edit the face's
//!   *legacy material* (not its `TextureEntry`). A commit resolves each selected
//!   face's current material (from [`crate::legacy_materials::LegacyMaterialManager`],
//!   or a default when the face has none), applies the one changed attribute, and
//!   sends the whole material for every selected face over the `RenderMaterials`
//!   capability **PUT** ([`Command::SetRenderMaterials`]); the simulator assigns
//!   the material id and echoes it on the faces, exactly like the reference's
//!   `LLMaterialMgr::put`.
//! - **PBR (GLTF)**: the render-material swatch assigns (or clears) a stored
//!   material asset on the selected faces via the `ModifyMaterialParams`
//!   capability ([`Command::ModifyMaterialParams`]) — the reference's
//!   "assign a saved material to faces". The per-channel base-colour /
//!   metallic-roughness / emissive / normal repeats / offset / rotation are
//!   displayed from the face's effective (base + override) material and **edited**
//!   as a per-face GLTF override: the edit amends the face's current override,
//!   serialises it to the GLTF-JSON the cap carries
//!   ([`encode_override_gltf_json`]), and sends it with `ModifyMaterialParams`
//!   (the reference's `updateGLTFTextureTransform` → `LLGLTFMaterialList::queueModify`).
//!   The render-material channel applies a transform edit to every channel at
//!   once, as the reference does.
//!
//! Reference (Firestorm, read-only): `llpanelface`, `llmaterialmgr`,
//! `llmaterialeditor`.

use bevy::input_focus::InputFocus;
use bevy::prelude::*;
use bevy::text::{EditableText, FontCx, LayoutCx};
use bevy::ui::Checked;
use bevy::ui_widgets::ValueChange;
use std::collections::{HashSet, VecDeque};

use sl_client_bevy::{
    AssetKey, AssetType, AssetUpdateLocation, Command, FaceMaterialPut, GltfAlphaMode,
    GltfMaterial, GltfTexture, GltfTextureTransform, InventoryFolderKey, InventoryKey,
    InventoryType, LegacyMaterial, MaterialOverride, MaterialOverrideUpdate, NewInventoryItem,
    ObjectKey, Permissions, SlCommand, SlEvent, SlSessionEvent, TextureFace, TextureKey,
    TextureOverride, TextureTransformOverride, UpdatableAssetType, Uuid, WearableType,
    encode_override_gltf_json, upload_decoded,
};

use crate::edit_texture::{
    PrimFaceLookup, ShowWhen, node_face_indices, parse_tex_value, primary_face_index,
    representative_face, spawn_row,
};
use crate::edit_tool::{VALUE_CLASS, name_part};
use crate::face_material::{FaceMaterial, MAP_FLAG_NORMAL, MAP_FLAG_SPEC};
use crate::gizmos::{EditPerm, perm_notice};
use crate::intents::LocalChatNotice;
use crate::intents::TexturePicked;
use crate::legacy_materials::{
    LegacyMaterialManager, NORMAL_MAP_UPLOAD, SPECULAR_MAP_UPLOAD, apply_legacy_scalars,
    preview_legacy_material,
};
use crate::material_preview::MaterialPreview;
use crate::materials::{MaterialManager, ObjectRenderMaterials, PreviewedFace};
use crate::objects::{
    FaceTextureDebug, ForcedFaceTexture, PrimFaceEntity, SceneObject, drawn_face,
};
use crate::textures::{
    FaceStores, PrimTextures, TextureAlpha, TextureManager, compose_face_material,
};
use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use crate::ui_color_picker::{ColorPicked, ColorSwatchValue, spawn_color_swatch};
use crate::ui_combo::{ComboChanged, ComboSelection, ComboSpec, spawn_combo};
use crate::ui_spawn::{self, ButtonKind, ButtonSpec, UiLabel};
use crate::ui_spinner::{FieldCommits, SpinStep, SpinnerSpec, spawn_spinner};
use crate::ui_text::set_editor_text;
use crate::ui_text_input::{TextInputKind, TextInputSpec};
use crate::ui_texture_picker::{
    MaterialSwatchValue, TextureSwatchValue, spawn_material_swatch, spawn_texture_swatch,
};
use crate::world_api::EditToolState;
use crate::world_api::ObjectState;
use crate::world_api::SelectionSet;
use crate::world_api::TERRAIN_BOOST_PRIORITY;
use crate::world_api::{MatModeState, PbrChannel};

/// The width, in `"0"`-glyph advances, of a material-channel numeric field
/// (matching the diffuse fields' width).
const MAT_FIELD_GLYPHS: f32 = 7.0;

/// The `LLMaterial` diffuse-alpha mode: fully opaque, no alpha handling. The
/// blend (`1`) and mask (`2`) modes sit between this and emissive, in the order
/// [`ALPHA_MODE_LABELS`] lists them.
const ALPHA_MODE_NONE: u8 = 0;
/// The `LLMaterial` diffuse-alpha mode: emissive mask (the highest value).
const ALPHA_MODE_EMISSIVE: u8 = 3;

/// The alpha-mode combo option labels, indexed by the wire value.
const ALPHA_MODE_LABELS: [&str; 4] = [
    "build-tex-alpha-none",
    "build-tex-alpha-blend",
    "build-tex-alpha-mask",
    "build-tex-alpha-emissive",
];

/// The GLTF texture slot indices (matching [`MaterialOverride`]'s slot arrays and
/// `sl_material`'s slot order).
const SLOT_BASE_COLOR: usize = 0;
/// The normal texture slot index.
const SLOT_NORMAL: usize = 1;
/// The metallic-roughness texture slot index.
const SLOT_METALLIC_ROUGHNESS: usize = 2;
/// The emissive texture slot index.
const SLOT_EMISSIVE: usize = 3;

/// The reference's blank GLTF material asset (`BLANK_MATERIAL_ASSET_ID`,
/// `indra_constants.cpp`): assigning it to a face gives it a default PBR material
/// to then override — the "New material" action.
const BLANK_MATERIAL_ASSET_ID: Uuid = Uuid::from_u128(0x968c_bad0_4dad_d64e_71b5_72bf_13ad_051a);

/// The reference `LLMaterial`'s default specular exponent
/// (`DEFAULT_SPECULAR_LIGHT_EXPONENT`, `(U8)(0.2 * 255) = 51`).
const DEFAULT_SPECULAR_EXPONENT: u8 = 51;
/// The reference `LLMaterial`'s default alpha-mask cutoff.
const DEFAULT_ALPHA_MASK_CUTOFF: u8 = 128;

/// A neutral [`LLMaterial`](LegacyMaterial) — the reference `LLMaterial()`
/// defaults, used as the base when a face without an existing legacy material
/// first gains one (setting a normal / specular map or a non-default parameter).
fn default_legacy_material() -> LegacyMaterial {
    LegacyMaterial {
        normal_map: TextureKey::from(Uuid::nil()),
        normal_offset: (0.0, 0.0),
        normal_repeat: (1.0, 1.0),
        normal_rotation: 0.0,
        specular_map: TextureKey::from(Uuid::nil()),
        specular_offset: (0.0, 0.0),
        specular_repeat: (1.0, 1.0),
        specular_rotation: 0.0,
        specular_color: [255, 255, 255, 255],
        specular_exponent: DEFAULT_SPECULAR_EXPONENT,
        environment_intensity: 0,
        diffuse_alpha_mode: ALPHA_MODE_NONE,
        alpha_mask_cutoff: DEFAULT_ALPHA_MASK_CUTOFF,
    }
}

// ---------------------------------------------------------------------------
// Legacy (Blinn-Phong) numeric fields.
// ---------------------------------------------------------------------------

/// One numeric field editing a legacy-material attribute (a normal / specular
/// transform component, or a scalar), plus the mode it shows in.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum LegacyField {
    /// Normal-map horizontal repeats.
    NormalRepeatU,
    /// Normal-map vertical repeats.
    NormalRepeatV,
    /// Normal-map horizontal offset.
    NormalOffsetU,
    /// Normal-map vertical offset.
    NormalOffsetV,
    /// Normal-map rotation, in degrees (stored radians).
    NormalRotation,
    /// Specular-map horizontal repeats.
    SpecRepeatU,
    /// Specular-map vertical repeats.
    SpecRepeatV,
    /// Specular-map horizontal offset.
    SpecOffsetU,
    /// Specular-map vertical offset.
    SpecOffsetV,
    /// Specular-map rotation, in degrees (stored radians).
    SpecRotation,
    /// Glossiness (the specular exponent), 0..=255.
    Glossiness,
    /// Environment-reflection intensity, 0..=255.
    Environment,
    /// Alpha-mask cutoff, 0..=255.
    MaskCutoff,
}

impl LegacyField {
    /// The widget element id, for the skin / harness.
    const fn element(self) -> &'static str {
        match self {
            Self::NormalRepeatU => "build-mat-normal-repeat-u",
            Self::NormalRepeatV => "build-mat-normal-repeat-v",
            Self::NormalOffsetU => "build-mat-normal-offset-u",
            Self::NormalOffsetV => "build-mat-normal-offset-v",
            Self::NormalRotation => "build-mat-normal-rotation",
            Self::SpecRepeatU => "build-mat-spec-repeat-u",
            Self::SpecRepeatV => "build-mat-spec-repeat-v",
            Self::SpecOffsetU => "build-mat-spec-offset-u",
            Self::SpecOffsetV => "build-mat-spec-offset-v",
            Self::SpecRotation => "build-mat-spec-rotation",
            Self::Glossiness => "build-mat-glossiness",
            Self::Environment => "build-mat-environment",
            Self::MaskCutoff => "build-mat-mask-cutoff",
        }
    }

    /// The field's input kind (the scalars are integers, transforms floats).
    const fn input_kind(self) -> TextInputKind {
        match self {
            Self::Glossiness | Self::Environment | Self::MaskCutoff => TextInputKind::Integer,
            _float => TextInputKind::Float,
        }
    }

    /// What one arrow step of this field does — the reference
    /// `panel_tools_texture.xml` bumpy / shiny spinners and the
    /// `glossiness` / `environment` / `maskcutoff` ones, at the decimals the
    /// tab shows.
    const fn spin_step(self) -> SpinStep {
        match self {
            Self::NormalRepeatU | Self::NormalRepeatV | Self::SpecRepeatU | Self::SpecRepeatV => {
                SpinStep::new(0.1, -10000.0, 10000.0, 3)
            }
            Self::NormalOffsetU | Self::NormalOffsetV | Self::SpecOffsetU | Self::SpecOffsetV => {
                SpinStep::new(0.1, -1.0, 1.0, 3)
            }
            Self::NormalRotation | Self::SpecRotation => SpinStep::new(1.0, -360.0, 360.0, 3),
            Self::Glossiness | Self::Environment | Self::MaskCutoff => {
                SpinStep::new(1.0, 0.0, 255.0, 0)
            }
        }
    }

    /// Read the field's display value off a resolved legacy material.
    fn display_value(self, material: &LegacyMaterial) -> f32 {
        match self {
            Self::NormalRepeatU => material.normal_repeat.0,
            Self::NormalRepeatV => material.normal_repeat.1,
            Self::NormalOffsetU => material.normal_offset.0,
            Self::NormalOffsetV => material.normal_offset.1,
            Self::NormalRotation => material.normal_rotation.to_degrees(),
            Self::SpecRepeatU => material.specular_repeat.0,
            Self::SpecRepeatV => material.specular_repeat.1,
            Self::SpecOffsetU => material.specular_offset.0,
            Self::SpecOffsetV => material.specular_offset.1,
            Self::SpecRotation => material.specular_rotation.to_degrees(),
            Self::Glossiness => f32::from(material.specular_exponent),
            Self::Environment => f32::from(material.environment_intensity),
            Self::MaskCutoff => f32::from(material.alpha_mask_cutoff),
        }
    }

    /// Apply the field's committed value to a material, touching only its own
    /// attribute (the reference's per-attribute `set*`).
    const fn apply(self, material: &mut LegacyMaterial, value: f32) {
        match self {
            Self::NormalRepeatU => material.normal_repeat.0 = value,
            Self::NormalRepeatV => material.normal_repeat.1 = value,
            Self::NormalOffsetU => material.normal_offset.0 = value.clamp(-1.0, 1.0),
            Self::NormalOffsetV => material.normal_offset.1 = value.clamp(-1.0, 1.0),
            Self::NormalRotation => material.normal_rotation = value.to_radians(),
            Self::SpecRepeatU => material.specular_repeat.0 = value,
            Self::SpecRepeatV => material.specular_repeat.1 = value,
            Self::SpecOffsetU => material.specular_offset.0 = value.clamp(-1.0, 1.0),
            Self::SpecOffsetV => material.specular_offset.1 = value.clamp(-1.0, 1.0),
            Self::SpecRotation => material.specular_rotation = value.to_radians(),
            Self::Glossiness => material.specular_exponent = clamp_to_byte(value),
            Self::Environment => material.environment_intensity = clamp_to_byte(value),
            Self::MaskCutoff => material.alpha_mask_cutoff = clamp_to_byte(value),
        }
    }
}

/// The legacy-material numeric field rows, in tab order: each tuple is a label
/// key, the fields on the row, and the mode the row shows in.
const LEGACY_FIELD_ROWS: &[(&str, &[LegacyField], ShowWhen)] = &[
    (
        "build-tex-repeats-label",
        &[LegacyField::NormalRepeatU, LegacyField::NormalRepeatV],
        ShowWhen::MaterialNormal,
    ),
    (
        "build-tex-offset-label",
        &[LegacyField::NormalOffsetU, LegacyField::NormalOffsetV],
        ShowWhen::MaterialNormal,
    ),
    (
        "build-tex-rotation-label",
        &[LegacyField::NormalRotation],
        ShowWhen::MaterialNormal,
    ),
    (
        "build-tex-glossiness-label",
        &[LegacyField::Glossiness],
        ShowWhen::MaterialSpecular,
    ),
    (
        "build-tex-environment-label",
        &[LegacyField::Environment],
        ShowWhen::MaterialSpecular,
    ),
    (
        "build-tex-repeats-label",
        &[LegacyField::SpecRepeatU, LegacyField::SpecRepeatV],
        ShowWhen::MaterialSpecular,
    ),
    (
        "build-tex-offset-label",
        &[LegacyField::SpecOffsetU, LegacyField::SpecOffsetV],
        ShowWhen::MaterialSpecular,
    ),
    (
        "build-tex-rotation-label",
        &[LegacyField::SpecRotation],
        ShowWhen::MaterialSpecular,
    ),
    (
        "build-tex-mask-cutoff-label",
        &[LegacyField::MaskCutoff],
        ShowWhen::MaterialDiffuse,
    ),
];

// ---------------------------------------------------------------------------
// PBR channel transform display fields.
// ---------------------------------------------------------------------------

/// One numeric field **displaying** a PBR channel's `KHR_texture_transform`
/// component (read-only this pass — authoring PBR overrides is the
/// `viewer-pbr-material-editor` live editor's job).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum PbrField {
    /// Horizontal repeats (`scale[0]`).
    RepeatU,
    /// Vertical repeats (`scale[1]`).
    RepeatV,
    /// Horizontal offset (`offset[0]`).
    OffsetU,
    /// Vertical offset (`offset[1]`).
    OffsetV,
    /// Rotation, in degrees (stored radians).
    Rotation,
}

impl PbrField {
    /// The widget element id, for the skin / harness.
    const fn element(self) -> &'static str {
        match self {
            Self::RepeatU => "build-pbr-repeat-u",
            Self::RepeatV => "build-pbr-repeat-v",
            Self::OffsetU => "build-pbr-offset-u",
            Self::OffsetV => "build-pbr-offset-v",
            Self::Rotation => "build-pbr-rotation",
        }
    }

    /// What one arrow step of this field does — Firestorm's
    /// `panel_fs_tools_texture.xml` `gltfTexture*` spinners, at the decimals
    /// the tab shows.
    const fn spin_step(self) -> SpinStep {
        match self {
            Self::RepeatU | Self::RepeatV => SpinStep::new(0.1, -10000.0, 10000.0, 3),
            Self::OffsetU | Self::OffsetV => SpinStep::new(0.1, -1.0, 1.0, 3),
            Self::Rotation => SpinStep::new(1.0, -360.0, 360.0, 3),
        }
    }

    /// Read the field's display value off a channel transform.
    fn display_value(self, transform: &GltfTextureTransform) -> f32 {
        match self {
            Self::RepeatU => component(transform.scale, 0, 1.0),
            Self::RepeatV => component(transform.scale, 1, 1.0),
            Self::OffsetU => component(transform.offset, 0, 0.0),
            Self::OffsetV => component(transform.offset, 1, 0.0),
            Self::Rotation => transform.rotation.to_degrees(),
        }
    }

    /// Apply the field's committed value to a transform, touching only its own
    /// component (the reference's per-component `mTextureTransform` overwrite; the
    /// rotation field is entered in degrees, stored radians).
    fn apply(self, transform: &mut GltfTextureTransform, value: f32) {
        match self {
            Self::RepeatU => set_component(&mut transform.scale, 0, value),
            Self::RepeatV => set_component(&mut transform.scale, 1, value),
            Self::OffsetU => set_component(&mut transform.offset, 0, value),
            Self::OffsetV => set_component(&mut transform.offset, 1, value),
            Self::Rotation => transform.rotation = value.to_radians(),
        }
    }
}

/// The PBR transform display rows, in tab order.
const PBR_FIELD_ROWS: &[(&str, &[PbrField])] = &[
    (
        "build-tex-repeats-label",
        &[PbrField::RepeatU, PbrField::RepeatV],
    ),
    (
        "build-tex-offset-label",
        &[PbrField::OffsetU, PbrField::OffsetV],
    ),
    ("build-tex-rotation-label", &[PbrField::Rotation]),
];

/// The element of a two-component array, or `fallback` if out of range (kept off
/// the disallowed indexing lint).
fn component(pair: [f32; 2], index: usize, fallback: f32) -> f32 {
    pair.get(index).copied().unwrap_or(fallback)
}

/// Set the element of a two-component array (a no-op out of range).
fn set_component(pair: &mut [f32; 2], index: usize, value: f32) {
    if let Some(slot) = pair.get_mut(index) {
        *slot = value;
    }
}

/// The GLTF texture slots a PBR channel edits: a single slot for a specific
/// channel, or all four for the whole-material channel (the reference applies a
/// render-material transform edit to every channel).
const fn pbr_channel_slots(channel: PbrChannel) -> &'static [usize] {
    match channel {
        PbrChannel::Material => &[0, 1, 2, 3],
        PbrChannel::BaseColor => &[0],
        PbrChannel::Normal => &[1],
        PbrChannel::MetallicRoughness => &[2],
        PbrChannel::Emissive => &[3],
    }
}

// ---------------------------------------------------------------------------
// PBR scalar (factor) fields.
// ---------------------------------------------------------------------------

/// A numeric field editing a PBR material scalar factor.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum PbrScalarField {
    /// The metallic factor, 0..=1.
    Metallic,
    /// The roughness factor, 0..=1.
    Roughness,
    /// The alpha-mask cutoff, 0..=1.
    AlphaCutoff,
}

impl PbrScalarField {
    /// The widget element id.
    const fn element(self) -> &'static str {
        match self {
            Self::Metallic => "build-pbr-metallic-factor",
            Self::Roughness => "build-pbr-roughness-factor",
            Self::AlphaCutoff => "build-pbr-alpha-cutoff",
        }
    }

    /// What one arrow step of any factor field does — the reference
    /// `panel_gltf_material.xml` factor spinners: a hundredth within 0–1.
    const SPIN_STEP: SpinStep = SpinStep::new(0.01, 0.0, 1.0, 3);

    /// Read the field's display value off an effective material.
    const fn display_value(self, material: &GltfMaterial) -> f32 {
        match self {
            Self::Metallic => material.metallic_factor,
            Self::Roughness => material.roughness_factor,
            Self::AlphaCutoff => material.alpha_cutoff,
        }
    }

    /// Set the field's committed value on a material override (clamped 0..=1).
    const fn apply(self, over: &mut MaterialOverride, value: f32) {
        let value = value.clamp(0.0, 1.0);
        match self {
            Self::Metallic => over.metallic_factor = Some(value),
            Self::Roughness => over.roughness_factor = Some(value),
            Self::AlphaCutoff => over.alpha_cutoff = Some(value),
        }
    }
}

/// The PBR alpha-mode combo option labels, indexed by [`GltfAlphaMode`] order
/// (Opaque / Mask / Blend — the reference `LLGLTFMaterial` order).
const PBR_ALPHA_LABELS: [&str; 3] = [
    "build-pbr-alpha-opaque",
    "build-pbr-alpha-mask",
    "build-pbr-alpha-blend",
];

/// The combo index for a PBR alpha mode.
const fn pbr_alpha_index(mode: GltfAlphaMode) -> usize {
    match mode {
        GltfAlphaMode::Opaque => 0,
        GltfAlphaMode::Mask => 1,
        GltfAlphaMode::Blend => 2,
    }
}

/// The PBR alpha mode for a combo index.
const fn pbr_alpha_mode(index: usize) -> GltfAlphaMode {
    match index {
        1 => GltfAlphaMode::Mask,
        2 => GltfAlphaMode::Blend,
        _opaque => GltfAlphaMode::Opaque,
    }
}

// ---------------------------------------------------------------------------
// Marker components + UI handle resource.
// ---------------------------------------------------------------------------

/// Tags the diffuse (legacy) alpha-mode combo so the sync and change handler
/// find it.
#[derive(Component, Debug, Clone, Copy)]
struct AlphaModeCombo;

/// Tags the PBR alpha-mode combo.
#[derive(Component, Debug, Clone, Copy)]
struct PbrAlphaCombo;

/// The double-sided toggle button (a PBR material-level flag).
#[derive(Component, Debug, Clone, Copy)]
struct DoubleSidedButton;

/// The "New material" (apply a blank GLTF material) button.
#[derive(Component, Debug, Clone, Copy)]
struct PbrNewButton;

/// The "Save material to inventory" button.
#[derive(Component, Debug, Clone, Copy)]
struct PbrSaveButton;

/// Tags every interactive material-channel control (the swatches, combos, numeric
/// fields, toggles and action buttons) so [`gate_material_controls`] can
/// pointer-disable them — and grey a disabled text field's font — when the primary
/// selection is not modifiable, the material-tab counterpart of the Texture tab's
/// `TexControl`. The row **labels / values** grey through the shared page walk
/// (`grey_texture_tab`), so this marker drives only the interaction-disable.
#[derive(Component, Debug, Clone, Copy)]
struct MatControl;

/// The material-channel widget handles the sync / reply systems address.
#[derive(Resource, Debug, Clone, Copy)]
pub(crate) struct BuildMaterialUi {
    /// The normal-map texture swatch (the texture picker's requester).
    normal_swatch: Entity,
    /// The specular-map texture swatch.
    specular_swatch: Entity,
    /// The specular-highlight colour swatch (the colour picker's requester).
    spec_color_swatch: Entity,
    /// The PBR render-material swatch (assigns a material asset to the faces).
    pbr_swatch: Entity,
    /// The diffuse (legacy) alpha-mode combo.
    alpha_combo: Entity,
    /// The PBR base-colour texture swatch.
    pbr_base_swatch: Entity,
    /// The PBR base-colour tint swatch.
    pbr_base_tint: Entity,
    /// The PBR metallic-roughness texture swatch.
    pbr_metallic_swatch: Entity,
    /// The PBR emissive texture swatch.
    pbr_emissive_swatch: Entity,
    /// The PBR emissive tint swatch.
    pbr_emissive_tint: Entity,
    /// The PBR normal texture swatch.
    pbr_normal_swatch: Entity,
    /// The PBR alpha-mode combo.
    pbr_alpha_combo: Entity,
    /// The double-sided toggle's checkbox (the sync moves its `Checked`).
    double_sided_check: Entity,
}

/// The last-shown material-channel snapshot, so the widgets rewrite only on a
/// real change (the resolved legacy material, the PBR material id / channel
/// transform, and the mode all feed it) — a just-committed edit is not clobbered
/// before the simulator's confirming update lands.
#[derive(Resource, Debug, Default, PartialEq)]
struct MatShownSnapshot {
    /// The last shown `(selected-face signature, mode, resolved legacy material,
    /// PBR material id, PBR channel transform)`, or `None` when nothing valid.
    shown: Option<MatShown>,
}

/// The resolved material state the tab last displayed — the comparison the sync
/// snapshot keys on.
#[derive(Debug, Clone, PartialEq)]
struct MatShown {
    /// A signature of the selected-face set, so a selection change re-syncs.
    signature: u64,
    /// The active mode / channel, so a channel switch re-syncs.
    mode: MatModeState,
    /// The resolved legacy material of the representative face (its own, or the
    /// neutral default when it has none).
    legacy: LegacyMaterial,
    /// The representative face's PBR render-material asset id, if any.
    pbr_material: Option<Uuid>,
    /// The representative face's decoded base PBR material (default until it
    /// decodes / when the face has none).
    pbr_base: GltfMaterial,
    /// The representative face's PBR override, if any.
    pbr_override: Option<MaterialOverride>,
}

/// The plugin wiring the material channels into the viewer.
#[derive(Debug, Clone, Copy, Default)]
pub struct EditMaterialPlugin;

impl Plugin for EditMaterialPlugin {
    /// Run the material-channel sync + commit systems (the widgets are spawned by
    /// `spawn_material_channels`, called from the Texture-tab spawn).
    fn build(&self, app: &mut App) {
        crate::ui_spinner::ensure_spinner_widget(app);
        // This crate's material commits report a refusal as a local-chat
        // notice, so the channel is registered by the crate that writes it.
        app.add_message::<LocalChatNotice>()
            .init_resource::<MatShownSnapshot>()
            .init_resource::<LegacyPreview>()
            .init_resource::<PendingMaterialCreations>()
            .add_systems(
                Update,
                (finish_material_creations, report_refused_material_edits),
            )
            .add_systems(
                Update,
                (
                    // Enable / disable every material control on the modify gate
                    // before this frame's sync / edits read them.
                    gate_material_controls,
                    sync_material_widgets,
                    // End a legacy-material live preview (revert to the real appearance)
                    // when its object is deselected or the Material mode / tool is left,
                    // before this frame's edits start a new one.
                    revert_legacy_preview,
                    commit_legacy_fields,
                    apply_alpha_mode_change,
                    apply_normal_specular_picked,
                    apply_spec_color_picked,
                    // Paint the live legacy-material preview onto the selected faces
                    // (after the edit handlers set it this frame).
                    drive_legacy_preview,
                    // Live-preview a browsed material on the prim (non-final picks),
                    // before the OK that `apply_pbr_material_picked` sends for real.
                    preview_pbr_material_picked,
                    apply_pbr_material_picked,
                    commit_pbr_fields,
                    commit_pbr_scalars,
                    apply_pbr_texture_picked,
                    apply_pbr_tint_picked,
                    apply_pbr_alpha_change,
                )
                    .chain(),
            );
    }
}

/// Report a `ModifyMaterialParams` call the grid refused (its answer's
/// `success` false) in the log and as a local-chat notice, rather than letting
/// the edit, which the faces already show, look taken. The reference only
/// logs it (`LLGLTFMaterialList::modifyMaterialCoro`, "Failed to modify
/// material").
fn report_refused_material_edits(
    mut events: MessageReader<SlEvent>,
    mut notices: MessageWriter<LocalChatNotice>,
) {
    for SlEvent(event) in events.read() {
        let SlSessionEvent::MaterialParamsResult {
            success: false,
            message,
        } = event
        else {
            continue;
        };
        warn!(message, "the grid refused a material edit");
        notices.write(LocalChatNotice::new(refused_material_notice(message)));
    }
}

/// The local-chat line for a material edit the grid refused with `message`.
fn refused_material_notice(message: &str) -> String {
    if message.is_empty() {
        "Build Tools: the region refused the material change.".to_owned()
    } else {
        format!("Build Tools: the region refused the material change ({message}).")
    }
}

/// Spawn the material-channel editors under the Texture page at `font_size`
/// (called from [`crate::edit_texture`]'s tab spawn so they share the page and
/// the mode selectors), returning the [`BuildMaterialUi`] the live floater
/// publishes. Advances `tab_index` past the widgets it spawns.
pub(crate) fn spawn_material_channels(
    commands: &mut Commands,
    page: Entity,
    tab_index: &mut i32,
    font_size: f32,
) -> BuildMaterialUi {
    // Diffuse alpha mode (a legacy-material attribute shown in the Texture
    // channel, the reference's `combobox alphamode`).
    let alpha_row = spawn_row(commands, page, "build-tex-alpha-mode-label", font_size);
    commands.entity(alpha_row).insert(ShowWhen::MaterialDiffuse);
    let alpha_labels: Vec<String> = ALPHA_MODE_LABELS
        .iter()
        .map(|key| (*key).to_owned())
        .collect();
    let alpha_combo = spawn_combo(
        commands,
        alpha_row,
        &ComboSpec {
            element: "build-tex-alpha-mode",
            labels: &alpha_labels,
            active: usize::from(ALPHA_MODE_NONE),
            tab_index: *tab_index,
            font_size,
            translate_labels: true,
        },
    );
    commands
        .entity(alpha_combo)
        .insert((AlphaModeCombo, MatControl));
    *tab_index = tab_index.saturating_add(1);

    // Normal-map swatch (the reference's `bumpytexture`).
    let normal_row = spawn_row(commands, page, "build-tex-normal-label", font_size);
    commands.entity(normal_row).insert(ShowWhen::MaterialNormal);
    let normal_swatch = spawn_texture_swatch(
        commands,
        normal_row,
        "build-tex-normal",
        *tab_index,
        TextureKey::from(Uuid::nil()),
    );
    commands.entity(normal_swatch).insert(MatControl);
    *tab_index = tab_index.saturating_add(1);

    // Specular-map swatch (the reference's `shinytexture`).
    let specular_row = spawn_row(commands, page, "build-tex-specular-label", font_size);
    commands
        .entity(specular_row)
        .insert(ShowWhen::MaterialSpecular);
    let specular_swatch = spawn_texture_swatch(
        commands,
        specular_row,
        "build-tex-specular",
        *tab_index,
        TextureKey::from(Uuid::nil()),
    );
    commands.entity(specular_swatch).insert(MatControl);
    *tab_index = tab_index.saturating_add(1);

    // Specular-highlight colour (the reference's `shinycolorswatch`).
    let spec_color_row = spawn_row(commands, page, "build-tex-shiny-color-label", font_size);
    commands
        .entity(spec_color_row)
        .insert(ShowWhen::MaterialSpecular);
    let spec_color_swatch = spawn_color_swatch(
        commands,
        spec_color_row,
        "build-tex-shiny-color",
        *tab_index,
        Color::WHITE,
    );
    commands.entity(spec_color_swatch).insert(MatControl);
    *tab_index = tab_index.saturating_add(1);

    // The legacy normal / specular transform + scalar rows.
    for (label_key, fields, show_when) in LEGACY_FIELD_ROWS {
        spawn_legacy_field_row(
            commands, page, label_key, fields, *show_when, tab_index, font_size,
        );
    }

    // --- PBR (render-material) channel controls ---

    // The render-material swatch (assign / clear a stored material asset) + the
    // New / Save buttons (the reference's material picker + Edit/Save).
    let pbr_row = spawn_row(commands, page, "build-tex-pbr-material-label", font_size);
    commands.entity(pbr_row).insert(ShowWhen::PbrMaterialId);
    // A material swatch: it opens the *material* picker (not the texture picker)
    // seeded with the current render-material id, while still painting the
    // material's base-colour texture as its thumbnail stand-in.
    let pbr_swatch = spawn_material_swatch(
        commands,
        pbr_row,
        "build-tex-pbr-material",
        *tab_index,
        TextureKey::from(Uuid::nil()),
        Uuid::nil(),
    );
    // The render-material swatch previews the material on a lit sphere
    // ([`crate::material_preview`]) rather than painting a flat texture thumbnail;
    // it starts empty until a face with a render material is selected.
    commands
        .entity(pbr_swatch)
        .insert((MaterialPreview::Empty, MatControl));
    *tab_index = tab_index.saturating_add(1);
    let new_button = spawn_action_button(commands, pbr_row, "build-pbr-new", *tab_index, font_size);
    commands.entity(new_button).insert(PbrNewButton);
    commands.entity(new_button).observe(handle_pbr_new_press);
    *tab_index = tab_index.saturating_add(1);
    let save_button =
        spawn_action_button(commands, pbr_row, "build-pbr-save", *tab_index, font_size);
    commands.entity(save_button).insert(PbrSaveButton);
    commands.entity(save_button).observe(handle_pbr_save_press);
    *tab_index = tab_index.saturating_add(1);

    // Material-level alpha mode + cutoff + double-sided (render-material channel).
    let pbr_alpha_row = spawn_row(commands, page, "build-tex-alpha-mode-label", font_size);
    commands
        .entity(pbr_alpha_row)
        .insert(ShowWhen::PbrMaterialId);
    let pbr_alpha_labels: Vec<String> = PBR_ALPHA_LABELS
        .iter()
        .map(|key| (*key).to_owned())
        .collect();
    let pbr_alpha_combo = spawn_combo(
        commands,
        pbr_alpha_row,
        &ComboSpec {
            element: "build-pbr-alpha-mode",
            labels: &pbr_alpha_labels,
            active: 0,
            tab_index: *tab_index,
            font_size,
            translate_labels: true,
        },
    );
    commands
        .entity(pbr_alpha_combo)
        .insert((PbrAlphaCombo, MatControl));
    *tab_index = tab_index.saturating_add(1);
    spawn_pbr_scalar_row(
        commands,
        page,
        "build-tex-mask-cutoff-label",
        PbrScalarField::AlphaCutoff,
        ShowWhen::PbrMaterialId,
        tab_index,
        font_size,
    );
    let double_sided_check = spawn_double_sided_toggle(
        commands,
        page,
        "build-pbr-double-sided",
        tab_index,
        font_size,
    );

    // --- PBR base-colour channel ---
    let pbr_base_swatch = spawn_pbr_swatch_row(
        commands,
        page,
        "build-pbr-base-texture-label",
        "build-pbr-base-texture",
        ShowWhen::PbrBaseColor,
        tab_index,
        font_size,
    );
    let pbr_base_tint = spawn_pbr_tint_row(
        commands,
        page,
        "build-pbr-base-tint-label",
        "build-pbr-base-tint",
        ShowWhen::PbrBaseColor,
        tab_index,
        font_size,
    );

    // --- PBR metallic-roughness channel ---
    let pbr_metallic_swatch = spawn_pbr_swatch_row(
        commands,
        page,
        "build-pbr-metallic-texture-label",
        "build-pbr-metallic-texture",
        ShowWhen::PbrMetallic,
        tab_index,
        font_size,
    );
    spawn_pbr_scalar_row(
        commands,
        page,
        "build-pbr-metallic-factor-label",
        PbrScalarField::Metallic,
        ShowWhen::PbrMetallic,
        tab_index,
        font_size,
    );
    spawn_pbr_scalar_row(
        commands,
        page,
        "build-pbr-roughness-factor-label",
        PbrScalarField::Roughness,
        ShowWhen::PbrMetallic,
        tab_index,
        font_size,
    );

    // --- PBR emissive channel ---
    let pbr_emissive_swatch = spawn_pbr_swatch_row(
        commands,
        page,
        "build-pbr-emissive-texture-label",
        "build-pbr-emissive-texture",
        ShowWhen::PbrEmissive,
        tab_index,
        font_size,
    );
    let pbr_emissive_tint = spawn_pbr_tint_row(
        commands,
        page,
        "build-pbr-emissive-tint-label",
        "build-pbr-emissive-tint",
        ShowWhen::PbrEmissive,
        tab_index,
        font_size,
    );

    // --- PBR normal channel ---
    let pbr_normal_swatch = spawn_pbr_swatch_row(
        commands,
        page,
        "build-pbr-normal-texture-label",
        "build-pbr-normal-texture",
        ShowWhen::PbrNormal,
        tab_index,
        font_size,
    );

    // The PBR per-channel transform display / edit rows (shown in every PBR
    // channel).
    for (label_key, fields) in PBR_FIELD_ROWS {
        spawn_pbr_field_row(commands, page, label_key, fields, tab_index, font_size);
    }

    BuildMaterialUi {
        normal_swatch,
        specular_swatch,
        spec_color_swatch,
        pbr_swatch,
        alpha_combo,
        pbr_base_swatch,
        pbr_base_tint,
        pbr_metallic_swatch,
        pbr_emissive_swatch,
        pbr_emissive_tint,
        pbr_normal_swatch,
        pbr_alpha_combo,
        double_sided_check,
    }
}

/// Spawn a PBR channel texture-swatch row, returning the swatch entity.
fn spawn_pbr_swatch_row(
    commands: &mut Commands,
    page: Entity,
    label_key: &'static str,
    element: &'static str,
    show_when: ShowWhen,
    tab_index: &mut i32,
    font_size: f32,
) -> Entity {
    let row = spawn_row(commands, page, label_key, font_size);
    commands.entity(row).insert(show_when);
    let swatch = spawn_texture_swatch(
        commands,
        row,
        element,
        *tab_index,
        TextureKey::from(Uuid::nil()),
    );
    commands.entity(swatch).insert(MatControl);
    *tab_index = tab_index.saturating_add(1);
    swatch
}

/// Spawn a PBR channel colour-tint row, returning the swatch entity.
fn spawn_pbr_tint_row(
    commands: &mut Commands,
    page: Entity,
    label_key: &'static str,
    element: &'static str,
    show_when: ShowWhen,
    tab_index: &mut i32,
    font_size: f32,
) -> Entity {
    let row = spawn_row(commands, page, label_key, font_size);
    commands.entity(row).insert(show_when);
    let swatch = spawn_color_swatch(commands, row, element, *tab_index, Color::WHITE);
    commands.entity(swatch).insert(MatControl);
    *tab_index = tab_index.saturating_add(1);
    swatch
}

/// Spawn a labelled PBR scalar-factor field row.
fn spawn_pbr_scalar_row(
    commands: &mut Commands,
    page: Entity,
    label_key: &'static str,
    field: PbrScalarField,
    show_when: ShowWhen,
    tab_index: &mut i32,
    font_size: f32,
) {
    let row = spawn_row(commands, page, label_key, font_size);
    commands.entity(row).insert(show_when);
    let index = *tab_index;
    *tab_index = tab_index.saturating_add(1);
    let entity = spawn_spinner(
        commands,
        row,
        &SpinnerSpec {
            input: TextInputSpec {
                font_size,
                width_glyphs: MAT_FIELD_GLYPHS,
                tab_index: index,
                ..TextInputSpec::new(field.element(), TextInputKind::Float)
            },
            step: PbrScalarField::SPIN_STEP,
        },
    )
    .field;
    commands.entity(entity).insert((field, MatControl));
}

/// Spawn the double-sided toggle row, returning its checkbox.
///
/// The shared widget: the tick is `.sk-checkbox:checked`'s, so the sync moves a
/// marker rather than rewriting a glyph.
fn spawn_double_sided_toggle(
    commands: &mut Commands,
    page: Entity,
    label_key: &'static str,
    tab_index: &mut i32,
    font_size: f32,
) -> Entity {
    let index = *tab_index;
    *tab_index = tab_index.saturating_add(1);
    let checkbox = spawn_checkbox(
        commands,
        page,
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
        .insert((
            DoubleSidedButton,
            MatControl,
            ShowWhen::PbrMaterialId,
            ChildOf(page),
        ))
        .observe(handle_double_sided_press);
    checkbox.checkbox
}

/// Spawn a small labelled action button (New / Save), returning its entity.
fn spawn_action_button(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    tab_index: i32,
    font_size: f32,
) -> Entity {
    let button = ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(UiLabel::key(label_key), format!("build-pbr:{label_key}"))
            .kind(ButtonKind::Headless)
            .tab_index(tab_index)
            .padding(8.0, 2.0)
            .colors(
                Color::srgba(0.18, 0.18, 0.2, 1.0),
                Color::srgba(0.4, 0.4, 0.45, 1.0),
            )
            // A skinless fallback; the skin recolours via the class token.
            .label_color(Color::WHITE)
            .font_size(font_size)
            .label_class(VALUE_CLASS),
    )
    .button;
    commands.entity(button).insert(MatControl);
    button
}

/// Spawn a labelled legacy-material numeric-field row tagged with its mode.
fn spawn_legacy_field_row(
    commands: &mut Commands,
    page: Entity,
    label_key: &'static str,
    fields: &[LegacyField],
    show_when: ShowWhen,
    tab_index: &mut i32,
    font_size: f32,
) {
    let row_entity = spawn_row(commands, page, label_key, font_size);
    commands.entity(row_entity).insert(show_when);
    for &field in fields {
        let index = *tab_index;
        *tab_index = tab_index.saturating_add(1);
        let entity = spawn_spinner(
            commands,
            row_entity,
            &SpinnerSpec {
                input: TextInputSpec {
                    font_size,
                    width_glyphs: MAT_FIELD_GLYPHS,
                    tab_index: index,
                    ..TextInputSpec::new(field.element(), field.input_kind())
                },
                step: field.spin_step(),
            },
        )
        .field;
        commands.entity(entity).insert((field, MatControl));
        // One of a row's fields: named by the caption and its part.
        if let Some(part) = name_part(field.element()) {
            commands.entity(entity).insert(part);
        }
    }
}

/// Spawn a labelled PBR channel-transform row.
fn spawn_pbr_field_row(
    commands: &mut Commands,
    page: Entity,
    label_key: &'static str,
    fields: &[PbrField],
    tab_index: &mut i32,
    font_size: f32,
) {
    let row_entity = spawn_row(commands, page, label_key, font_size);
    commands.entity(row_entity).insert(ShowWhen::PbrAny);
    for &field in fields {
        let index = *tab_index;
        *tab_index = tab_index.saturating_add(1);
        let entity = spawn_spinner(
            commands,
            row_entity,
            &SpinnerSpec {
                input: TextInputSpec {
                    font_size,
                    width_glyphs: MAT_FIELD_GLYPHS,
                    tab_index: index,
                    ..TextInputSpec::new(field.element(), TextInputKind::Float)
                },
                step: field.spin_step(),
            },
        )
        .field;
        commands.entity(entity).insert((field, MatControl));
        // One of a row's fields: named by the caption and its part.
        if let Some(part) = name_part(field.element()) {
            commands.entity(entity).insert(part);
        }
    }
}

// ---------------------------------------------------------------------------
// The four worlds a material edit reaches for, bundled.
// ---------------------------------------------------------------------------
//
// Every system below is one of four shapes — read the shown material, write a
// legacy (Blinn-Phong) edit, write a PBR override, or repaint the faces — and
// each shape wants the *same* half-dozen resources and queries every time. As
// bundles, each system's own signature is what is actually specific to it (which
// picker, which combo, which field), and the shared verb (`allowed`, `commit`,
// `apply_override`) is a method rather than a free function taking the world
// apart again at every call site.

/// The per-face render-material lookup: which faces of a selected object carry a
/// GLTF material, and which material.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct RenderFaceLookup<'w, 's> {
    /// Each object's render-material holder (`face → asset id`).
    render_materials: Query<'w, 's, &'static ObjectRenderMaterials>,
    /// Parent → children, to walk an object's own faces.
    children: Query<'w, 's, &'static Children>,
    /// Scene identities, to stop that walk at a linkset child object.
    scene: Query<'w, 's, (), With<crate::objects::SceneObject>>,
}

/// What the sync pass reads to decide what the widgets should show: the primary
/// selection, and the two material managers its representative face resolves
/// through.
#[derive(bevy::ecs::system::SystemParam)]
struct MatShownFacts<'w, 's> {
    /// The selection whose primary face is shown.
    selection: Res<'w, SelectionSet>,
    /// Object properties, for the permission and representative-face reads.
    objects: Res<'w, ObjectState>,
    /// The Blinn-Phong materials behind the legacy fields.
    legacy_manager: Res<'w, LegacyMaterialManager>,
    /// The GLTF materials and overrides behind the PBR fields.
    material_manager: Res<'w, MaterialManager>,
    /// Which faces carry a render material.
    faces: RenderFaceLookup<'w, 's>,
}

/// The selection-wide **legacy** (Blinn-Phong) material edit path: preview it on
/// the faces, and send it over the `RenderMaterials` PUT.
#[derive(bevy::ecs::system::SystemParam)]
struct LegacyFaceEdit<'w, 's> {
    /// The faces the edit applies to.
    selection: Res<'w, SelectionSet>,
    /// Object properties, for the modify-permission check.
    objects: Res<'w, ObjectState>,
    /// The materials the edit starts from.
    manager: Res<'w, LegacyMaterialManager>,
    /// The rendered per-face values a PUT is rebuilt from.
    prim_faces: PrimFaceLookup<'w, 's>,
    /// The live in-place preview shown before (and during) the commit.
    preview: ResMut<'w, LegacyPreview>,
    /// Where the reference's no-modify notice goes.
    notices: MessageWriter<'w, LocalChatNotice>,
    /// Where the PUT goes.
    commands: MessageWriter<'w, SlCommand>,
}

/// The selection-wide **PBR** override edit path: amend each selected face's
/// [`MaterialOverride`] and send it over `ModifyMaterialParams`.
#[derive(bevy::ecs::system::SystemParam)]
struct PbrFaceEdit<'w, 's> {
    /// The faces the edit applies to.
    selection: Res<'w, SelectionSet>,
    /// Object properties, for the modify-permission check.
    objects: Res<'w, ObjectState>,
    /// The overrides amended, and applied locally for instant feedback.
    manager: ResMut<'w, MaterialManager>,
    /// Which faces carry a render material an override can sit on.
    faces: RenderFaceLookup<'w, 's>,
    /// Where the reference's no-modify notice goes.
    notices: MessageWriter<'w, LocalChatNotice>,
    /// Where `ModifyMaterialParams` goes.
    commands: MessageWriter<'w, SlCommand>,
}

/// The stores a face **repaint** composes through — the live previews and the
/// revert that ends them.
#[derive(bevy::ecs::system::SystemParam)]
struct FacePaint<'w, 's> {
    /// Fetch and priority for the maps a repaint needs.
    textures: ResMut<'w, TextureManager>,
    /// The decoded textures those maps come from.
    store: Res<'w, crate::world_api::DecodedTextures>,
    /// The per-prim texture bookkeeping a recompose updates.
    prim_textures: ResMut<'w, PrimTextures>,
    /// Where an uploaded (linear / sRGB) map image lands.
    images: ResMut<'w, Assets<Image>>,
    /// The face materials painted.
    materials: ResMut<'w, Assets<FaceMaterial>>,
    /// Parent → children, to walk an object's own faces.
    children: Query<'w, 's, &'static Children>,
    /// Scene identities, to stop that walk at a linkset child object.
    scene: Query<'w, 's, (), With<SceneObject>>,
}

impl RenderFaceLookup<'_, '_> {
    /// The GLTF render-material asset id of face `face_id` on the object rooted
    /// at `root`, walked from its [`ObjectRenderMaterials`] holder(s).
    pub(crate) fn material_id(&self, root: Entity, face_id: u8) -> Option<Uuid> {
        let mut stack = vec![root];
        while let Some(entity) = stack.pop() {
            if entity != root && self.scene.get(entity).is_ok() {
                continue;
            }
            if let Ok(holder) = self.render_materials.get(entity)
                && let Some((_face, id)) = holder.faces.iter().find(|(face, _id)| *face == face_id)
            {
                return Some(*id);
            }
            if let Ok(list) = self.children.get(entity) {
                for child in list.iter() {
                    stack.push(child);
                }
            }
        }
        None
    }

    /// The selected face indices of a node that carry a GLTF render material (the
    /// faces a PBR transform edit can touch): the chosen faces filtered to those
    /// in the object's [`ObjectRenderMaterials`] holder, or every render-material
    /// face for a whole-object selection.
    fn pbr_faces_of(&self, node: &crate::world_api::SelectedNode) -> Vec<u8> {
        let mut material_faces: Vec<u8> = Vec::new();
        let mut stack = vec![node.entity];
        while let Some(entity) = stack.pop() {
            if entity != node.entity && self.scene.get(entity).is_ok() {
                continue;
            }
            if let Ok(holder) = self.render_materials.get(entity) {
                for (face, _id) in &holder.faces {
                    material_faces.push(*face);
                }
            }
            if let Ok(list) = self.children.get(entity) {
                for child in list.iter() {
                    stack.push(child);
                }
            }
        }
        match &node.faces {
            None => material_faces,
            Some(set) => {
                let chosen: std::collections::HashSet<u16> =
                    set.iter().map(|face| face.get()).collect();
                material_faces
                    .into_iter()
                    .filter(|face| chosen.contains(&u16::from(*face)))
                    .collect()
            }
        }
    }
}

impl MatShownFacts<'_, '_> {
    /// The representative PBR state of the primary selection
    /// ([`representative_pbr`]).
    fn representative_pbr(&self) -> (Option<Uuid>, GltfMaterial, Option<MaterialOverride>) {
        representative_pbr(&self.selection, &self.material_manager, &self.faces)
    }
}

impl LegacyFaceEdit<'_, '_> {
    /// Whether the primary selection may be modified, writing the reference's
    /// no-modify notice when it may not.
    fn allowed(&mut self) -> bool {
        material_edit_allowed(&self.selection, &self.objects, &mut self.notices)
    }

    /// Show `edit` on the selected faces at once, sending nothing
    /// ([`preview_legacy_edit`]).
    fn preview(&mut self, edit: impl Fn(&mut LegacyMaterial)) {
        preview_legacy_edit(
            &mut self.preview,
            &self.selection,
            &self.objects,
            &self.manager,
            edit,
        );
    }

    /// Send `edit` as each selected face's `RenderMaterials` PUT
    /// ([`apply_legacy_edit`]).
    fn commit(&mut self, edit: impl Fn(&mut LegacyMaterial)) {
        apply_legacy_edit(
            &self.selection,
            &self.manager,
            &self.prim_faces,
            &mut self.commands,
            edit,
        );
    }
}

impl PbrFaceEdit<'_, '_> {
    /// Whether the primary selection may be modified, writing the reference's
    /// no-modify notice when it may not.
    fn allowed(&mut self) -> bool {
        material_edit_allowed(&self.selection, &self.objects, &mut self.notices)
    }

    /// The representative PBR state of the primary selection
    /// ([`representative_pbr`]).
    fn representative(&self) -> (Option<Uuid>, GltfMaterial, Option<MaterialOverride>) {
        representative_pbr(&self.selection, &self.manager, &self.faces)
    }

    /// Amend every selected PBR face's override with `edit` and send them
    /// ([`apply_pbr_override`]).
    fn apply_override(&mut self, edit: impl Fn(&mut MaterialOverride)) {
        apply_pbr_override(
            &self.selection,
            &mut self.manager,
            &self.faces,
            &mut self.commands,
            edit,
        );
    }
}

// ---------------------------------------------------------------------------
// Reading the resolved material of the representative face.
// ---------------------------------------------------------------------------

/// The legacy material a face displays: its own decoded material (from the
/// manager) when it has one, otherwise the neutral default a new material starts
/// from.
fn legacy_material_of(face: &TextureFace, manager: &LegacyMaterialManager) -> LegacyMaterial {
    face.material_id
        .and_then(|id| manager.decoded_material(&id).cloned())
        .unwrap_or_else(default_legacy_material)
}

/// The representative PBR state of the primary selection: the face's render
/// material asset id (from its object's [`ObjectRenderMaterials`] holder), the
/// decoded base material (default until it decodes), and the face's override —
/// enough to derive every displayed PBR field. `None` id when the face carries no
/// render material.
fn representative_pbr(
    selection: &SelectionSet,
    material_manager: &MaterialManager,
    faces: &RenderFaceLookup,
) -> (Option<Uuid>, GltfMaterial, Option<MaterialOverride>) {
    let Some(primary) = selection.primary() else {
        return (None, GltfMaterial::default(), None);
    };
    let face_id = primary_face_index(selection);
    let Some(material_id) = faces.material_id(primary.entity, face_id) else {
        return (None, GltfMaterial::default(), None);
    };
    let base = material_manager
        .decoded_material(AssetKey::from(material_id))
        .copied()
        .unwrap_or_default();
    let over = material_manager.face_override(primary.scoped, face_id);
    (Some(material_id), base, over)
}

/// The effective PBR material a face displays: its base material with the face's
/// override folded on (the reference's render material).
fn effective_pbr_material(base: GltfMaterial, over: Option<&MaterialOverride>) -> GltfMaterial {
    let mut effective = base;
    if let Some(over) = over {
        over.apply_to(&mut effective);
    }
    effective
}

/// The effective transform of `channel` on a face: the base material's channel
/// transform with the face's override (if any) folded on — what the reference's
/// PBR transform fields display (the render-material transform).
fn effective_channel_transform(
    material: &GltfMaterial,
    over: Option<&MaterialOverride>,
    channel: PbrChannel,
) -> Option<GltfTextureTransform> {
    let mut transform = channel_transform(material, channel)?;
    if let Some(over) = over
        && let Some(&slot) = pbr_channel_slots(channel).first()
        && let Some(slot_over) = over.transforms.get(slot)
    {
        if let Some(offset) = slot_over.offset {
            transform.offset = offset;
        }
        if let Some(scale) = slot_over.scale {
            transform.scale = scale;
        }
        if let Some(rotation) = slot_over.rotation {
            transform.rotation = rotation;
        }
    }
    Some(transform)
}

/// The `KHR_texture_transform` of a decoded material's channel, if that channel
/// carries a texture (the whole-material channel has no single transform).
fn channel_transform(material: &GltfMaterial, channel: PbrChannel) -> Option<GltfTextureTransform> {
    let texture = match channel {
        PbrChannel::Material | PbrChannel::BaseColor => material.base_color_texture,
        PbrChannel::MetallicRoughness => material.metallic_roughness_texture,
        PbrChannel::Emissive => material.emissive_texture,
        PbrChannel::Normal => material.normal_texture,
    };
    texture.map(|texture| texture.transform)
}

// ---------------------------------------------------------------------------
// Sync: populate the widgets from the representative face.
// ---------------------------------------------------------------------------

/// The material-channel widget queries the sync pass rewrites.
#[derive(bevy::ecs::system::SystemParam)]
struct MatWidgets<'w, 's> {
    /// The legacy numeric fields.
    legacy_fields: Query<'w, 's, (Entity, &'static LegacyField, &'static mut EditableText)>,
    /// The PBR transform display fields.
    pbr_fields:
        Query<'w, 's, (Entity, &'static PbrField, &'static mut EditableText), Without<LegacyField>>,
    /// The PBR scalar fields (metallic / roughness / alpha cutoff).
    #[expect(
        clippy::type_complexity,
        reason = "a Bevy query's type is its filter: the scalar fields, disjoint from the legacy \
                  and transform fields so the three field queries don't alias"
    )]
    pbr_scalars: Query<
        'w,
        's,
        (Entity, &'static PbrScalarField, &'static mut EditableText),
        (Without<LegacyField>, Without<PbrField>),
    >,
    /// The alpha-mode combo selections (legacy + PBR).
    combos: Query<'w, 's, &'static mut ComboSelection>,
    /// The texture-swatch values (normal / specular / PBR channels).
    texture_swatches: Query<'w, 's, &'static mut TextureSwatchValue>,
    /// The render-material swatch's material id (what its picker opens on).
    material_swatches: Query<'w, 's, &'static mut MaterialSwatchValue>,
    /// The render-material swatch's sphere preview (the effective material shown).
    material_previews: Query<'w, 's, &'static mut MaterialPreview>,
    /// The colour swatch values (specular / PBR tints).
    color_swatches: Query<'w, 's, &'static mut ColorSwatchValue>,
    /// The double-sided toggle glyph text.
    double_sided_check: Query<'w, 's, Has<Checked>, With<DoubleSidedButton>>,
    /// The queue the tick is moved through — part of the bundle so the system
    /// that writes every material widget stays inside Bevy's parameter count.
    commands: Commands<'w, 's>,
    /// The font context a programmatic [`EditableText`] rewrite relays through.
    font_cx: ResMut<'w, FontCx>,
    /// The layout context the same rewrite relays through.
    layout_cx: ResMut<'w, LayoutCx>,
}

/// Enable or disable every [`MatControl`] material-channel control on the same
/// gate the Texture tab uses — a modifiable primary selection — pointer-disabling
/// them (and greying a disabled text field's face and font, through the skin's
/// `.sk-field:disabled` / `.sk-text-field:disabled` rules) when the primary is
/// not modifiable. The row **labels / values** grey through the shared page walk
/// (`grey_texture_tab`, driven by the Texture tab's own gate on the same
/// condition), so this system owns only the interaction-disable. Applied on the
/// enabled/disabled transition, so a stable state does not re-touch every control
/// each frame; reset when the build tool closes so a reopen re-applies.
fn gate_material_controls(
    tool: Res<EditToolState>,
    selection: Res<SelectionSet>,
    objects: Res<ObjectState>,
    mut last_enabled: Local<Option<bool>>,
    controls: Query<Entity, With<MatControl>>,
    mut commands: Commands,
) {
    if !tool.active {
        *last_enabled = None;
        return;
    }
    // The same gate as [`sync_material_widgets`] / the Texture tab: a texture /
    // colour / material edit is a modify, so every control greys and disables
    // while nothing is selected or the primary is not modifiable (values still
    // show).
    let modify_ok = selection
        .primary()
        .is_some_and(|node| objects.agent_can_modify(&node.scoped));
    let enabled = representative_face(&selection, &objects).is_some() && modify_ok;
    if *last_enabled == Some(enabled) {
        return;
    }
    *last_enabled = Some(enabled);
    for control in &controls {
        if enabled {
            commands
                .entity(control)
                .remove::<bevy::ui::InteractionDisabled>()
                .insert(Pickable::default());
        } else {
            commands
                .entity(control)
                .insert((bevy::ui::InteractionDisabled, Pickable::IGNORE));
        }
    }
}

/// Whether a Material commit may proceed on the current selection, posting the
/// shared no-modify notice (and returning `false`) when the primary selection is
/// present but not modifiable — the belt-and-braces backstop behind
/// [`gate_material_controls`]'s greying, mirroring the transform-field / gizmo
/// gate ([`EditPerm::Modify`] on the agent-relative `update_flags`, the reference's
/// greyed-panel notice). Returns `true` when there is no primary — nothing to
/// commit — so callers still no-op naturally.
fn material_edit_allowed(
    selection: &SelectionSet,
    objects: &ObjectState,
    notices: &mut MessageWriter<LocalChatNotice>,
) -> bool {
    let Some(primary) = selection.primary() else {
        return true;
    };
    if EditPerm::Modify.granted(objects, &primary.scoped) {
        return true;
    }
    let name = primary
        .properties
        .as_ref()
        .map_or_else(String::new, |properties| properties.name.clone());
    notices.write(LocalChatNotice::new(perm_notice(EditPerm::Modify, &name)));
    false
}

/// Populate the material-channel widgets from the primary selection's
/// representative face — skipping the field the user is editing, and only when
/// the shown snapshot changes.
fn sync_material_widgets(
    tool: Res<EditToolState>,
    mode: Res<MatModeState>,
    ui: Option<Res<BuildMaterialUi>>,
    mut snapshot: ResMut<MatShownSnapshot>,
    focus: Res<InputFocus>,
    mut widgets: MatWidgets,
    facts: MatShownFacts,
) {
    if !tool.active {
        return;
    }
    let Some(ui) = ui else {
        return;
    };
    let current =
        representative_face(&facts.selection, &facts.objects).map(|(_scoped, face, signature)| {
            let legacy = legacy_material_of(&face, &facts.legacy_manager);
            let (pbr_material, pbr_base, pbr_override) = facts.representative_pbr();
            MatShown {
                signature,
                mode: *mode,
                legacy,
                pbr_material,
                pbr_base,
                pbr_override,
            }
        });
    if snapshot.shown == current {
        return;
    }
    snapshot.shown.clone_from(&current);
    let Some(shown) = current else {
        return;
    };
    let effective = effective_pbr_material(shown.pbr_base, shown.pbr_override.as_ref());

    // Legacy numeric fields.
    for (entity, field, mut editor) in &mut widgets.legacy_fields {
        if focus.get() == Some(entity) {
            continue;
        }
        let want = format_field(field.input_kind(), field.display_value(&shown.legacy));
        if editor.value().to_string() != want {
            set_editor_text(
                &mut editor,
                &want,
                &mut widgets.font_cx,
                &mut widgets.layout_cx,
            );
        }
    }
    // PBR transform fields: the active channel's effective transform (base +
    // override), or defaults for a textureless channel.
    let transform =
        effective_channel_transform(&shown.pbr_base, shown.pbr_override.as_ref(), mode.pbr_type)
            .unwrap_or_default();
    for (entity, field, mut editor) in &mut widgets.pbr_fields {
        if focus.get() == Some(entity) {
            continue;
        }
        let want = format_field(TextInputKind::Float, field.display_value(&transform));
        if editor.value().to_string() != want {
            set_editor_text(
                &mut editor,
                &want,
                &mut widgets.font_cx,
                &mut widgets.layout_cx,
            );
        }
    }
    // PBR scalar fields (metallic / roughness / alpha cutoff).
    for (entity, field, mut editor) in &mut widgets.pbr_scalars {
        if focus.get() == Some(entity) {
            continue;
        }
        let want = format!("{:.3}", field.display_value(&effective));
        if editor.value().to_string() != want {
            set_editor_text(
                &mut editor,
                &want,
                &mut widgets.font_cx,
                &mut widgets.layout_cx,
            );
        }
    }
    // Legacy alpha-mode combo.
    if let Ok(mut combo) = widgets.combos.get_mut(ui.alpha_combo) {
        let want = usize::from(shown.legacy.diffuse_alpha_mode.min(ALPHA_MODE_EMISSIVE));
        if combo.active != want {
            combo.active = want;
        }
    }
    // PBR alpha-mode combo.
    if let Ok(mut combo) = widgets.combos.get_mut(ui.pbr_alpha_combo) {
        let want = pbr_alpha_index(effective.alpha_mode);
        if combo.active != want {
            combo.active = want;
        }
    }
    // The double-sided toggle's tick: a marker, which `.sk-checkbox:checked`
    // draws.
    if let Ok(ticked) = widgets.double_sided_check.get(ui.double_sided_check) {
        if effective.double_sided && !ticked {
            widgets
                .commands
                .entity(ui.double_sided_check)
                .insert(Checked);
        } else if !effective.double_sided && ticked {
            widgets
                .commands
                .entity(ui.double_sided_check)
                .remove::<Checked>();
        }
    }
    // Legacy swatches.
    set_texture_swatch(
        &mut widgets.texture_swatches,
        ui.normal_swatch,
        shown.legacy.normal_map,
    );
    set_texture_swatch(
        &mut widgets.texture_swatches,
        ui.specular_swatch,
        shown.legacy.specular_map,
    );
    set_color_swatch(
        &mut widgets.color_swatches,
        ui.spec_color_swatch,
        Color::srgb_u8(
            byte_at(shown.legacy.specular_color, 0),
            byte_at(shown.legacy.specular_color, 1),
            byte_at(shown.legacy.specular_color, 2),
        ),
    );
    // PBR swatches. The render-material swatch previews the assigned material on a
    // lit sphere ([`crate::material_preview`], the reference's `LLTextureCtrl`
    // material preview): the effective material (base + override) when the face
    // carries one, else an empty swatch.
    let preview = match shown.pbr_material {
        Some(_) => MaterialPreview::Material(Box::new(effective)),
        None => MaterialPreview::Empty,
    };
    set_material_preview(&mut widgets.material_previews, ui.pbr_swatch, preview);
    // The render-material swatch's picker opens on the current material id.
    set_material_swatch(
        &mut widgets.material_swatches,
        ui.pbr_swatch,
        shown.pbr_material.unwrap_or_else(Uuid::nil),
    );
    set_texture_swatch(
        &mut widgets.texture_swatches,
        ui.pbr_base_swatch,
        texture_id_of(effective.base_color_texture),
    );
    set_texture_swatch(
        &mut widgets.texture_swatches,
        ui.pbr_metallic_swatch,
        texture_id_of(effective.metallic_roughness_texture),
    );
    set_texture_swatch(
        &mut widgets.texture_swatches,
        ui.pbr_emissive_swatch,
        texture_id_of(effective.emissive_texture),
    );
    set_texture_swatch(
        &mut widgets.texture_swatches,
        ui.pbr_normal_swatch,
        texture_id_of(effective.normal_texture),
    );
    set_color_swatch(
        &mut widgets.color_swatches,
        ui.pbr_base_tint,
        color_from_linear_rgba(effective.base_color),
    );
    set_color_swatch(
        &mut widgets.color_swatches,
        ui.pbr_emissive_tint,
        color_from_linear_rgb(effective.emissive_factor),
    );
}

/// Set a colour swatch's value if it differs.
fn set_color_swatch(swatches: &mut Query<&mut ColorSwatchValue>, entity: Entity, value: Color) {
    if let Ok(mut swatch) = swatches.get_mut(entity)
        && swatch.0 != value
    {
        swatch.0 = value;
    }
}

/// The texture id of an optional GLTF texture slot (nil when empty).
fn texture_id_of(texture: Option<GltfTexture>) -> TextureKey {
    texture.map_or_else(|| TextureKey::from(Uuid::nil()), |texture| texture.id)
}

/// A Bevy colour from a linear-RGBA GLTF factor (dropping alpha into the swatch).
const fn color_from_linear_rgba(rgba: [f32; 4]) -> Color {
    let [red, green, blue, alpha] = rgba;
    Color::linear_rgba(red, green, blue, alpha)
}

/// A Bevy colour from a linear-RGB GLTF emissive factor.
const fn color_from_linear_rgb(rgb: [f32; 3]) -> Color {
    let [red, green, blue] = rgb;
    Color::linear_rgb(red, green, blue)
}

/// The linear-RGBA a picked colour sends as a GLTF base-colour factor (keeping
/// full alpha — transparency is the alpha channel, edited elsewhere).
fn linear_rgba_of(color: Color) -> [f32; 4] {
    let linear = color.to_linear();
    [linear.red, linear.green, linear.blue, 1.0]
}

/// The linear-RGB a picked colour sends as a GLTF emissive factor.
fn linear_rgb_of(color: Color) -> [f32; 3] {
    let linear = color.to_linear();
    [linear.red, linear.green, linear.blue]
}

/// Set a texture swatch's value if it differs.
fn set_texture_swatch(
    swatches: &mut Query<&mut TextureSwatchValue>,
    entity: Entity,
    value: TextureKey,
) {
    if let Ok(mut swatch) = swatches.get_mut(entity)
        && swatch.0 != value
    {
        swatch.0 = value;
    }
}

/// Set a material swatch's material id if it differs (what its picker opens on).
fn set_material_swatch(
    swatches: &mut Query<&mut MaterialSwatchValue>,
    entity: Entity,
    value: Uuid,
) {
    if let Ok(mut swatch) = swatches.get_mut(entity)
        && swatch.0 != value
    {
        swatch.0 = value;
    }
}

/// Set a swatch's sphere-preview target if it differs (the effective material the
/// render-material swatch previews).
fn set_material_preview(
    previews: &mut Query<&mut MaterialPreview>,
    entity: Entity,
    value: MaterialPreview,
) {
    if let Ok(mut preview) = previews.get_mut(entity)
        && *preview != value
    {
        *preview = value;
    }
}

// ---------------------------------------------------------------------------
// Commit: send edits.
// ---------------------------------------------------------------------------

/// Commit numeric legacy-material edits on `Enter` in a focused field, when
/// focus leaves one, or when its spinner steps it ([`FieldCommits`]): apply
/// the one attribute to each selected face's material and send them over the
/// `RenderMaterials` PUT.
fn commit_legacy_fields(
    tool: Res<EditToolState>,
    mut commits: FieldCommits,
    fields: Query<(Entity, &LegacyField, &EditableText)>,
    mut legacy: LegacyFaceEdit,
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
        if !legacy.allowed() {
            continue;
        }
        let edit = move |material: &mut LegacyMaterial| field.apply(material, value);
        legacy.preview(edit);
        legacy.commit(edit);
    }
}

/// Apply an alpha-mode combo pick to the selected faces' materials (previewed live
/// and sent over the PUT).
fn apply_alpha_mode_change(
    mut changes: MessageReader<ComboChanged>,
    combos: Query<(), With<AlphaModeCombo>>,
    ui: Option<Res<BuildMaterialUi>>,
    mut legacy: LegacyFaceEdit,
) {
    let Some(ui) = ui else {
        return;
    };
    for change in changes.read() {
        if change.combo != ui.alpha_combo || !combos.contains(change.combo) {
            continue;
        }
        if !legacy.allowed() {
            continue;
        }
        let mode = clamp_to_byte(from_usize(change.active)).min(ALPHA_MODE_EMISSIVE);
        let edit = move |material: &mut LegacyMaterial| material.diffuse_alpha_mode = mode;
        legacy.preview(edit);
        legacy.commit(edit);
    }
}

/// The live in-place preview of a legacy (Blinn-Phong) material edit: the edited
/// [`LegacyMaterial`] shown on the selected faces while the user browses a bump /
/// specular map (or edits a legacy field), mirroring the diffuse texture picker's
/// live preview ([`crate::edit_texture`]). Applied locally the way the reference
/// viewer applies a material edit for instant feedback — independent of the
/// `RenderMaterials` PUT round-trip, so the highlight / bump renders at once rather
/// than only after (and if) the simulator echoes a new material id. The commit still
/// sends the PUT; the preview reverts to the face's real appearance when the object
/// is deselected or the Material mode / build tool is left.
#[derive(Resource, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool is one leg of the preview's apply/upload progress (scalars applied, each \
              map requested, all settled); they gate distinct once-only steps of the driver, not a \
              state that would read better as an enum"
)]
struct LegacyPreview {
    /// The edited material to show, or `None` when not previewing.
    material: Option<LegacyMaterial>,
    /// The object being previewed, so the preview reverts if the selection moves
    /// off it.
    object: Option<Entity>,
    /// Whether the matte base + scalar half has been applied — applied once, not
    /// every frame, to avoid a per-frame material re-prepare.
    scalars_done: bool,
    /// The uploaded (linear) normal map, once its texture decodes.
    normal_image: Option<Handle<Image>>,
    /// Whether the normal-map texture has been requested — so it is asked for **once**
    /// (a map that never decodes, e.g. a missing asset, must not be re-fetched every
    /// frame). Reset when a new edit replaces the preview.
    normal_requested: bool,
    /// The uploaded (sRGB) specular map, once its texture decodes.
    spec_image: Option<Handle<Image>>,
    /// Whether the specular-map texture has been requested (see [`normal_requested`](Self::normal_requested)).
    spec_requested: bool,
    /// Whether the scalars and both maps have settled, after which the driver stops
    /// touching the materials.
    settled: bool,
}

impl LegacyPreview {
    /// Start (or replace) the preview with `material` on `object`, resetting the
    /// apply / upload progress so the driver re-applies it.
    fn set(&mut self, material: LegacyMaterial, object: Option<Entity>) {
        self.material = Some(material);
        self.object = object;
        self.scalars_done = false;
        self.normal_image = None;
        self.normal_requested = false;
        self.spec_image = None;
        self.spec_requested = false;
        self.settled = false;
    }

    /// Stop previewing, returning the object that was being previewed (so the caller
    /// can revert its faces).
    fn take_object(&mut self) -> Option<Entity> {
        self.material = None;
        self.scalars_done = false;
        self.normal_image = None;
        self.normal_requested = false;
        self.spec_image = None;
        self.spec_requested = false;
        self.settled = false;
        self.object.take()
    }
}

/// Build the representative face's edited [`LegacyMaterial`] (its current material,
/// or the neutral default, with `edit` applied) and show it live on the selected
/// faces via [`LegacyPreview`] — the same edit the commit sends over the wire, shown
/// at once.
fn preview_legacy_edit(
    preview: &mut LegacyPreview,
    selection: &SelectionSet,
    objects: &ObjectState,
    legacy_manager: &LegacyMaterialManager,
    edit: impl Fn(&mut LegacyMaterial),
) {
    let Some((_scoped, face, _signature)) = representative_face(selection, objects) else {
        return;
    };
    let mut material = legacy_material_of(&face, legacy_manager);
    edit(&mut material);
    preview.set(material, selection.primary().map(|node| node.entity));
}

/// Apply `f` to each selected face's [`FaceMaterial`] handle — the selected faces of
/// each selected object (a per-face selection restricts to its chosen faces),
/// stopping the walk at linkset-child objects. The legacy-preview analog of
/// [`crate::edit_texture`]'s `preview_face_texture` walk.
fn for_selected_face_materials(
    selection: &SelectionSet,
    children: &Query<&Children>,
    scene: &Query<(), With<SceneObject>>,
    face_materials: &Query<(&PrimFaceEntity, &MeshMaterial3d<FaceMaterial>)>,
    mut f: impl FnMut(&Handle<FaceMaterial>),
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
            {
                f(&material.0);
            }
            if let Ok(list) = children.get(entity) {
                for child in list.iter() {
                    stack.push(child);
                }
            }
        }
    }
}

/// Resolve one preview map: `true` once nothing more is needed (a nil id, or the map
/// already uploaded), `false` while its texture is still decoding. Uploads and caches
/// the image on first decode, in the colour space the slot needs (linear normal /
/// sRGB specular). The texture is requested **once** (`requested` gates it): a map
/// that never decodes — a missing asset — otherwise re-issues the fetch every frame
/// for as long as the picker is open.
fn resolve_preview_map(
    cache: &mut Option<Handle<Image>>,
    requested: &mut bool,
    id: TextureKey,
    srgb: bool,
    textures: &mut TextureManager,
    store: &crate::world_api::DecodedTextures,
    images: &mut Assets<Image>,
) -> bool {
    if id.uuid().is_nil() || cache.is_some() {
        return true;
    }
    let Some(decoded) = store.get(id).map(std::sync::Arc::clone) else {
        if !*requested {
            textures.request_boosted(id, TERRAIN_BOOST_PRIORITY);
            *requested = true;
        }
        return false;
    };
    let upload = if srgb {
        SPECULAR_MAP_UPLOAD
    } else {
        NORMAL_MAP_UPLOAD
    };
    let image = upload_decoded(&decoded, upload);
    *cache = Some(images.add(image));
    true
}

/// Paint the live legacy-material preview onto the selected faces: the matte base +
/// scalars (once), then each map as its texture decodes, turning on its re-sample
/// bit. Settles once the scalars and both maps are applied, after which it is a
/// no-op — so a held preview does not re-prepare the material every frame.
fn drive_legacy_preview(
    mut preview: ResMut<LegacyPreview>,
    selection: Res<SelectionSet>,
    face_materials: Query<(&PrimFaceEntity, &MeshMaterial3d<FaceMaterial>)>,
    mut paint: FacePaint,
) {
    // Reborrow to a plain `&mut` so the two map resolves below can each take a
    // disjoint pair of fields (`*_image` + `*_requested`) — a borrow the `ResMut`
    // deref would otherwise widen to the whole resource.
    let preview = preview.as_mut();
    if preview.settled {
        return;
    }
    let Some(material) = preview.material.clone() else {
        return;
    };
    if !preview.scalars_done {
        let materials = &mut paint.materials;
        for_selected_face_materials(
            &selection,
            &paint.children,
            &paint.scene,
            &face_materials,
            |handle| {
                if let Some(mut face) = materials.get_mut(handle) {
                    let _override = apply_legacy_scalars(&mut face, &material);
                }
            },
        );
        preview.scalars_done = true;
    }
    let normal_ready = resolve_preview_map(
        &mut preview.normal_image,
        &mut preview.normal_requested,
        material.normal_map,
        false,
        &mut paint.textures,
        &paint.store,
        &mut paint.images,
    );
    let spec_ready = resolve_preview_map(
        &mut preview.spec_image,
        &mut preview.spec_requested,
        material.specular_map,
        true,
        &mut paint.textures,
        &paint.store,
        &mut paint.images,
    );
    if let Some(image) = preview.normal_image.clone() {
        let materials = &mut paint.materials;
        for_selected_face_materials(
            &selection,
            &paint.children,
            &paint.scene,
            &face_materials,
            |handle| {
                if let Some(mut face) = materials.get_mut(handle) {
                    face.extension.normal_map = image.clone();
                    face.extension.params.map_flags |= MAP_FLAG_NORMAL;
                }
            },
        );
    }
    if let Some(image) = preview.spec_image.clone() {
        let materials = &mut paint.materials;
        for_selected_face_materials(
            &selection,
            &paint.children,
            &paint.scene,
            &face_materials,
            |handle| {
                if let Some(mut face) = materials.get_mut(handle) {
                    face.extension.specular_map = image.clone();
                    face.extension.params.map_flags |= MAP_FLAG_SPEC;
                }
            },
        );
    }
    preview.settled = normal_ready && spec_ready;
}

/// Revert the legacy-material preview to the faces' real appearance when it should
/// end — the object is no longer the primary selection, or the build tool / Material
/// mode has been left. Recomposes each previewed face from scratch: its diffuse
/// Blinn-Phong look ([`compose_face_material`]) plus its real cached legacy material,
/// exactly as the face was composed before the preview — with the texture
/// `@setcam_textures` draws it with, when one does.
fn revert_legacy_preview(
    mut preview: ResMut<LegacyPreview>,
    tool: Res<EditToolState>,
    mode: Res<MatModeState>,
    selection: Res<SelectionSet>,
    mut legacy_manager: ResMut<LegacyMaterialManager>,
    faces: Query<(
        &FaceTextureDebug,
        Option<&ForcedFaceTexture>,
        &MeshMaterial3d<FaceMaterial>,
    )>,
    mut paint: FacePaint,
) {
    let Some(object) = preview.object else {
        return;
    };
    let previewing = tool.active
        && mode.is_material()
        && selection.primary().map(|node| node.entity) == Some(object);
    if previewing {
        return;
    }
    let _cleared = preview.take_object();
    // Recompose each of the object's own faces (stopping at linkset children) to its
    // real appearance.
    let mut stack = vec![object];
    while let Some(entity) = stack.pop() {
        if entity != object && paint.scene.get(entity).is_ok() {
            continue;
        }
        if let Ok((FaceTextureDebug(texture_face), forced, material)) = faces.get(entity) {
            compose_face_material(
                &material.0,
                &drawn_face(texture_face, forced),
                &mut FaceStores {
                    materials: &mut paint.materials,
                    manager: &mut paint.textures,
                    store: &paint.store,
                    prim_textures: &mut paint.prim_textures,
                },
                TERRAIN_BOOST_PRIORITY,
                TextureAlpha::Mask,
            );
            if let Some(material_id) = texture_face.material_id
                && !material_id.is_nil()
            {
                preview_legacy_material(
                    &mut legacy_manager,
                    &mut paint.textures,
                    &mut paint.materials,
                    &material.0,
                    material_id,
                );
            }
        }
        if let Ok(list) = paint.children.get(entity) {
            for child in list.iter() {
                stack.push(child);
            }
        }
    }
}

/// Apply a normal / specular map pick to the selected faces' materials. A **live**
/// (non-final) pick previews the edited material on the faces in place (via
/// [`LegacyPreview`]) so the bump / specular renders at once; the **committed** (OK)
/// pick previews it and also sends the `RenderMaterials` PUT.
fn apply_normal_specular_picked(
    mut picks: MessageReader<TexturePicked>,
    ui: Option<Res<BuildMaterialUi>>,
    mut legacy: LegacyFaceEdit,
) {
    let Some(ui) = ui else {
        return;
    };
    for pick in picks.read() {
        let texture = pick.texture;
        let edit: Box<dyn Fn(&mut LegacyMaterial)> = if pick.requester == ui.normal_swatch {
            Box::new(move |material: &mut LegacyMaterial| material.normal_map = texture)
        } else if pick.requester == ui.specular_swatch {
            Box::new(move |material: &mut LegacyMaterial| material.specular_map = texture)
        } else {
            continue;
        };
        if !legacy.allowed() {
            continue;
        }
        legacy.preview(&edit);
        if pick.final_pick {
            legacy.commit(&edit);
        }
    }
}

/// Apply a specular-colour pick to the selected faces' materials (RGB, keeping full
/// alpha). A live (non-final) pick previews the highlight tint in place; the
/// committed pick previews it and sends the PUT.
fn apply_spec_color_picked(
    mut picks: MessageReader<ColorPicked>,
    ui: Option<Res<BuildMaterialUi>>,
    mut legacy: LegacyFaceEdit,
) {
    let Some(ui) = ui else {
        return;
    };
    for pick in picks.read() {
        if pick.requester != ui.spec_color_swatch {
            continue;
        }
        if !legacy.allowed() {
            continue;
        }
        let srgba = pick.color.to_srgba();
        let color = [
            round_to_byte(srgba.red * 255.0),
            round_to_byte(srgba.green * 255.0),
            round_to_byte(srgba.blue * 255.0),
            255,
        ];
        let edit = move |material: &mut LegacyMaterial| material.specular_color = color;
        legacy.preview(edit);
        if pick.final_pick {
            legacy.commit(edit);
        }
    }
}

/// Assign (or clear) a PBR render material on the selected faces via
/// `ModifyMaterialParams`: a final texture pick's UUID is the material asset to
/// apply (the nil id clears it). The reference's "assign a saved material to
/// faces".
fn apply_pbr_material_picked(
    mut picks: MessageReader<TexturePicked>,
    ui: Option<Res<BuildMaterialUi>>,
    selection: Res<SelectionSet>,
    objects: Res<ObjectState>,
    (material_manager, faces): (Res<MaterialManager>, RenderFaceLookup),
    mut notices: MessageWriter<LocalChatNotice>,
    mut commands: MessageWriter<SlCommand>,
) {
    let Some(ui) = ui else {
        return;
    };
    for pick in picks.read() {
        if pick.requester != ui.pbr_swatch || !pick.final_pick {
            continue;
        }
        if !material_edit_allowed(&selection, &objects, &mut notices) {
            continue;
        }
        let asset_id = pick.texture.uuid();
        let updates: Vec<MaterialOverrideUpdate> = selection
            .iter()
            .flat_map(|node| pbr_updates_for_node(node, asset_id, &material_manager, &faces))
            .collect();
        if !updates.is_empty() {
            commands.write(SlCommand(Command::ModifyMaterialParams { updates }));
        }
    }
}

/// **Live-preview** the material being browsed in the *Pick: Material* picker on
/// the selected faces, before OK — the reference viewer previews the highlighted
/// material on the prim as you scroll the list, and reverts on Cancel. The picker
/// emits a **non-final** [`TexturePicked`] on each selection (and the original id
/// on Cancel), so this applies whatever the pick carries as a no-wire preview
/// ([`MaterialManager::preview_face_material`]); the final OK pick, handled by
/// [`apply_pbr_material_picked`], is what actually sends the assignment. The nil
/// id a Cancel carries for a face that had no material reverts it to Blinn-Phong.
fn preview_pbr_material_picked(
    mut picks: MessageReader<TexturePicked>,
    ui: Option<Res<BuildMaterialUi>>,
    selection: Res<SelectionSet>,
    mut manager: ResMut<MaterialManager>,
    faces: Query<(
        &PrimFaceEntity,
        &MeshMaterial3d<FaceMaterial>,
        &FaceTextureDebug,
    )>,
    forced: Query<&ForcedFaceTexture>,
    mut paint: FacePaint,
) {
    let Some(ui) = ui else {
        return;
    };
    for pick in picks.read() {
        if pick.requester != ui.pbr_swatch {
            continue;
        }
        let id = AssetKey::from(pick.texture.uuid());
        for node in selection.iter() {
            for (face_id, entity) in prim_faces_of_node(node, &paint.scene, &paint.children, &faces)
            {
                let Ok((_face, material, FaceTextureDebug(texture_face))) = faces.get(entity)
                else {
                    continue;
                };
                let handle = material.0.clone();
                let base_uv = paint
                    .materials
                    .get(&handle)
                    .map_or(bevy::math::Affine2::IDENTITY, |standard| {
                        standard.base.uv_transform
                    });
                let texture_face = *texture_face;
                manager.preview_face_material(
                    &PreviewedFace {
                        key: (node.scoped, face_id),
                        id,
                        handle: &handle,
                        base_uv,
                        entity,
                        texture_face: &texture_face,
                        forced: forced.get(entity).ok().map(|ForcedFaceTexture(id)| *id),
                    },
                    &mut FaceStores {
                        materials: &mut paint.materials,
                        manager: &mut paint.textures,
                        store: &paint.store,
                        prim_textures: &mut paint.prim_textures,
                    },
                );
            }
        }
    }
}

/// Every prim face of a selection node's **own** prim (the walk stops at nested
/// linkset-child objects, matching the render-material assignment's per-prim
/// `side` = −1), as `(face index, entity)`, filtered to the node's selected face
/// set when it has one. Unlike [`pbr_faces_of`] this yields **all** faces, not
/// only those already carrying a render material — a material can be assigned to a
/// face that has none, so the live preview must reach those too.
fn prim_faces_of_node(
    node: &crate::world_api::SelectedNode,
    scene: &Query<(), With<crate::objects::SceneObject>>,
    children: &Query<&Children>,
    faces: &Query<(
        &PrimFaceEntity,
        &MeshMaterial3d<FaceMaterial>,
        &FaceTextureDebug,
    )>,
) -> Vec<(u8, Entity)> {
    let mut out: Vec<(u8, Entity)> = Vec::new();
    let mut stack = vec![node.entity];
    while let Some(entity) = stack.pop() {
        if entity != node.entity && scene.get(entity).is_ok() {
            continue;
        }
        if let Ok((face, _material, _debug)) = faces.get(entity)
            && let Ok(face_id) = u8::try_from(face.face_id.as_usize())
        {
            out.push((face_id, entity));
        }
        if let Ok(list) = children.get(entity) {
            for child in list.iter() {
                stack.push(child);
            }
        }
    }
    match &node.faces {
        None => out,
        Some(set) => {
            let chosen: std::collections::HashSet<u16> =
                set.iter().map(|face| face.get()).collect();
            out.into_iter()
                .filter(|(face, _entity)| chosen.contains(&u16::from(*face)))
                .collect()
        }
    }
}

/// Commit a PBR channel transform edit on `Enter` in a focused field, when
/// focus leaves one, or when its spinner steps it ([`FieldCommits`]): amend
/// each selected PBR face's override with the changed transform component and
/// send it over `ModifyMaterialParams`. Only faces that already carry a render
/// material are touched.
fn commit_pbr_fields(
    tool: Res<EditToolState>,
    mode: Res<MatModeState>,
    mut commits: FieldCommits,
    fields: Query<(Entity, &PbrField, &EditableText)>,
    mut pbr: PbrFaceEdit,
) {
    if !tool.active {
        commits.reset();
        return;
    }
    for commit in commits.take(|entity| fields.contains(entity)) {
        let Ok((_entity, &field, editor)) = fields.get(commit.field) else {
            continue;
        };
        let Some(value) = parse_tex_value(TextInputKind::Float, &commit.text(editor)) else {
            continue;
        };
        if pbr.allowed() {
            commit_pbr_transform(field, value, &mode, &mut pbr);
        }
    }
}

/// Amend every selected PBR face's override with `field` set to `value` on
/// the channel `mode` shows, and send them — the body of
/// [`commit_pbr_fields`] for one committed field.
fn commit_pbr_transform(field: PbrField, value: f32, mode: &MatModeState, pbr: &mut PbrFaceEdit) {
    let slots = pbr_channel_slots(mode.pbr_type);
    let mut updates: Vec<MaterialOverrideUpdate> = Vec::new();
    for node in pbr.selection.iter() {
        let object_id: ObjectKey = node.full;
        for face_id in pbr.faces.pbr_faces_of(node) {
            let Some(material_id) = pbr.faces.material_id(node.entity, face_id) else {
                continue;
            };
            let base = pbr.manager.decoded_material(AssetKey::from(material_id));
            let existing = pbr
                .manager
                .face_override(node.scoped, face_id)
                .unwrap_or_default();
            let mut new_override = existing;
            for &slot in slots {
                let mut transform = base
                    .map(|material| slot_base_transform(material, slot))
                    .unwrap_or_default();
                fold_slot_override(&existing, slot, &mut transform);
                field.apply(&mut transform, value);
                if let Some(slot_ref) = new_override.transforms.get_mut(slot) {
                    *slot_ref = full_transform_override(transform);
                }
            }
            updates.push(MaterialOverrideUpdate {
                object_id,
                side: i32::from(face_id),
                gltf_json: Some(encode_override_gltf_json(&new_override)),
                asset_id: None,
            });
            // Show the transform edit at once, before the sim echoes it.
            pbr.manager
                .apply_local_override(node.scoped, face_id, &new_override);
        }
    }
    if !updates.is_empty() {
        pbr.commands
            .write(SlCommand(Command::ModifyMaterialParams { updates }));
    }
}

/// The base material's texture transform for slot `slot` (default when the slot
/// has no texture).
fn slot_base_transform(material: &GltfMaterial, slot: usize) -> GltfTextureTransform {
    let texture = match slot {
        0 => material.base_color_texture,
        1 => material.normal_texture,
        2 => material.metallic_roughness_texture,
        _emissive => material.emissive_texture,
    };
    texture.map_or_else(GltfTextureTransform::default, |texture| texture.transform)
}

/// Fold a face override's slot transform onto `transform`.
fn fold_slot_override(over: &MaterialOverride, slot: usize, transform: &mut GltfTextureTransform) {
    let Some(slot_over) = over.transforms.get(slot) else {
        return;
    };
    if let Some(offset) = slot_over.offset {
        transform.offset = offset;
    }
    if let Some(scale) = slot_over.scale {
        transform.scale = scale;
    }
    if let Some(rotation) = slot_over.rotation {
        transform.rotation = rotation;
    }
}

/// A fully-specified transform override (every component `Some`) from a resolved
/// transform — the shape a PBR transform edit writes so the whole transform is
/// re-sent (the reference writes the entire `mTextureTransform`).
const fn full_transform_override(transform: GltfTextureTransform) -> TextureTransformOverride {
    TextureTransformOverride {
        offset: Some(transform.offset),
        scale: Some(transform.scale),
        rotation: Some(transform.rotation),
    }
}

/// The `gltf_json` that goes with a material assigned over a face whose
/// override is `current`: the override cleared down to its texture transforms,
/// which the reference keeps (`LLGLTFMaterial::setBaseMaterial`), or `""`,
/// which clears every override, when nothing of it is kept.
///
/// Never absent: Second Life keeps a face's override when `gltf_json` is left
/// out, so the new material would be drawn under the old one's tints, factors
/// and textures. The reference always sends one (`LLGLTFMaterialList::
/// flushUpdatesOnce`, "Clear all overrides").
fn override_kept_under_new_material(current: Option<&MaterialOverride>) -> String {
    let kept = MaterialOverride {
        transforms: current.map(|over| over.transforms).unwrap_or_default(),
        ..MaterialOverride::default()
    };
    if kept.is_empty() {
        String::new()
    } else {
        encode_override_gltf_json(&kept)
    }
}

/// The `ModifyMaterialParams` updates that assign material `asset_id` to a
/// selection node's faces, each with what of its override is kept
/// ([`override_kept_under_new_material`]), as the reference's
/// `LLGLTFMaterialList::queueApply` sends them: one per chosen face, or for the
/// whole object `-1` with every override cleared, followed by the faces whose
/// texture transforms are kept.
fn pbr_updates_for_node(
    node: &crate::world_api::SelectedNode,
    asset_id: Uuid,
    material_manager: &MaterialManager,
    faces: &RenderFaceLookup,
) -> Vec<MaterialOverrideUpdate> {
    let object_id: ObjectKey = node.full;
    let update = |side: i32, gltf_json: String| MaterialOverrideUpdate {
        object_id,
        side,
        gltf_json: Some(gltf_json),
        asset_id: Some(asset_id),
    };
    match &node.faces {
        None => {
            let mut updates = vec![update(-1, String::new())];
            for face in faces.pbr_faces_of(node) {
                let kept = override_kept_under_new_material(
                    material_manager.face_override(node.scoped, face).as_ref(),
                );
                if !kept.is_empty() {
                    updates.push(update(i32::from(face), kept));
                }
            }
            updates
        }
        Some(set) => set
            .iter()
            .map(|face| {
                let current = u8::try_from(face.get())
                    .ok()
                    .and_then(|face| material_manager.face_override(node.scoped, face));
                let kept = override_kept_under_new_material(current.as_ref());
                update(i32::from(face.get()), kept)
            })
            .collect(),
    }
}

/// Apply `edit` to every selected PBR face's override and send them over
/// `ModifyMaterialParams` — the shared spine of the PBR channel edits (textures /
/// tints / factors / alpha / double-sided). Each face's current override is read,
/// amended, re-serialised ([`encode_override_gltf_json`]) and sent, matching the
/// reference `updateSelectedGLTFMaterials`.
fn apply_pbr_override(
    selection: &SelectionSet,
    material_manager: &mut MaterialManager,
    faces: &RenderFaceLookup,
    commands: &mut MessageWriter<SlCommand>,
    edit: impl Fn(&mut MaterialOverride),
) {
    let mut updates: Vec<MaterialOverrideUpdate> = Vec::new();
    for node in selection.iter() {
        let object_id: ObjectKey = node.full;
        for face_id in faces.pbr_faces_of(node) {
            let mut over = material_manager
                .face_override(node.scoped, face_id)
                .unwrap_or_default();
            edit(&mut over);
            updates.push(MaterialOverrideUpdate {
                object_id,
                side: i32::from(face_id),
                gltf_json: Some(encode_override_gltf_json(&over)),
                asset_id: None,
            });
            // Show the edit at once (swatch + prim), before the sim echoes it.
            material_manager.apply_local_override(node.scoped, face_id, &over);
        }
    }
    if !updates.is_empty() {
        commands.write(SlCommand(Command::ModifyMaterialParams { updates }));
    }
}

/// Assign a base / metallic-roughness / emissive / normal texture (final pick) to
/// the selected PBR faces via an override — the reference material editor's
/// per-channel texture pickers. A nil pick clears the slot's texture.
fn apply_pbr_texture_picked(
    mut picks: MessageReader<TexturePicked>,
    ui: Option<Res<BuildMaterialUi>>,
    mut pbr: PbrFaceEdit,
) {
    let Some(ui) = ui else {
        return;
    };
    for pick in picks.read() {
        if !pick.final_pick {
            continue;
        }
        let slot = if pick.requester == ui.pbr_base_swatch {
            SLOT_BASE_COLOR
        } else if pick.requester == ui.pbr_metallic_swatch {
            SLOT_METALLIC_ROUGHNESS
        } else if pick.requester == ui.pbr_emissive_swatch {
            SLOT_EMISSIVE
        } else if pick.requester == ui.pbr_normal_swatch {
            SLOT_NORMAL
        } else {
            continue;
        };
        if !pbr.allowed() {
            continue;
        }
        let texture = pick.texture;
        pbr.apply_override(|over| {
            if let Some(slot_ref) = over.textures.get_mut(slot) {
                *slot_ref = Some(if texture.uuid().is_nil() {
                    TextureOverride::Clear
                } else {
                    TextureOverride::Set(texture)
                });
            }
        });
    }
}

/// Assign a base-colour or emissive tint (final pick) to the selected PBR faces
/// via an override — the reference material editor's colour swatches.
fn apply_pbr_tint_picked(
    mut picks: MessageReader<ColorPicked>,
    ui: Option<Res<BuildMaterialUi>>,
    mut pbr: PbrFaceEdit,
) {
    let Some(ui) = ui else {
        return;
    };
    for pick in picks.read() {
        if !pick.final_pick {
            continue;
        }
        if pick.requester != ui.pbr_base_tint && pick.requester != ui.pbr_emissive_tint {
            continue;
        }
        if !pbr.allowed() {
            continue;
        }
        if pick.requester == ui.pbr_base_tint {
            let rgba = linear_rgba_of(pick.color);
            pbr.apply_override(|over| over.base_color = Some(rgba));
        } else if pick.requester == ui.pbr_emissive_tint {
            let rgb = linear_rgb_of(pick.color);
            pbr.apply_override(|over| over.emissive_factor = Some(rgb));
        }
    }
}

/// Apply a PBR alpha-mode combo pick to the selected faces via an override.
fn apply_pbr_alpha_change(
    mut changes: MessageReader<ComboChanged>,
    combos: Query<(), With<PbrAlphaCombo>>,
    ui: Option<Res<BuildMaterialUi>>,
    mut pbr: PbrFaceEdit,
) {
    let Some(ui) = ui else {
        return;
    };
    for change in changes.read() {
        if change.combo != ui.pbr_alpha_combo || !combos.contains(change.combo) {
            continue;
        }
        if !pbr.allowed() {
            continue;
        }
        let mode = pbr_alpha_mode(change.active);
        pbr.apply_override(|over| over.alpha_mode = Some(mode));
    }
}

/// Commit a PBR scalar factor edit (metallic / roughness / alpha cutoff) on
/// `Enter`, blur or a spinner step ([`FieldCommits`]) via an override.
fn commit_pbr_scalars(
    tool: Res<EditToolState>,
    mut commits: FieldCommits,
    fields: Query<(Entity, &PbrScalarField, &EditableText)>,
    mut pbr: PbrFaceEdit,
) {
    if !tool.active {
        commits.reset();
        return;
    }
    for commit in commits.take(|entity| fields.contains(entity)) {
        let Ok((_entity, &field, editor)) = fields.get(commit.field) else {
            continue;
        };
        let Some(value) = parse_tex_value(TextInputKind::Float, &commit.text(editor)) else {
            continue;
        };
        if pbr.allowed() {
            pbr.apply_override(|over| field.apply(over, value));
        }
    }
}

/// Toggle the double-sided flag on the selected PBR faces (reads the primary
/// face's current effective value, flips it).
fn handle_double_sided_press(
    change: On<ValueChange<bool>>,
    buttons: Query<(), With<DoubleSidedButton>>,
    pbr: Option<PbrFaceEdit>,
) {
    if !buttons.contains(change.source) {
        return;
    }
    // Absent only in the gallery / `ui_test` hosts.
    let Some(mut pbr) = pbr else {
        return;
    };
    if !pbr.allowed() {
        return;
    }
    // The faces are the truth, not the box: the widget has already moved its own
    // tick, and the sync puts it back where the selection says on the next pass.
    let (_id, base, over) = pbr.representative();
    let current = effective_pbr_material(base, over.as_ref()).double_sided;
    pbr.apply_override(|over| over.double_sided = Some(!current));
}

/// What the New button reads and where it reports — optional in
/// [`handle_pbr_new_press`], absent only in the gallery / `ui_test` hosts.
type PbrNewSession<'w, 's> = (
    Res<'w, SelectionSet>,
    Res<'w, ObjectState>,
    Res<'w, MaterialManager>,
    RenderFaceLookup<'w, 's>,
    MessageWriter<'w, LocalChatNotice>,
    MessageWriter<'w, SlCommand>,
);

/// What the Save button reads and where it sends — optional in
/// [`handle_pbr_save_press`], absent only in the gallery / `ui_test` hosts.
type PbrSaveSession<'w> = (
    Res<'w, SelectionSet>,
    Res<'w, MaterialManager>,
    Res<'w, crate::inventory::InventoryModel>,
    ResMut<'w, PendingMaterialCreations>,
    MessageWriter<'w, SlCommand>,
);

/// Assign the blank GLTF material to the selected faces — the "New material"
/// action (the reference's `BLANK_MATERIAL_ASSET_ID`). Applies to every selected
/// face regardless of whether it already has a material.
fn handle_pbr_new_press(
    press: On<PointerPress>,
    buttons: Query<(), With<PbrNewButton>>,
    session: Option<PbrNewSession<'_, '_>>,
) {
    if press.button != PointerButton::Primary || !buttons.contains(press.entity) {
        return;
    }
    // Absent only in the gallery / `ui_test` hosts.
    let Some((selection, objects, material_manager, faces, mut notices, mut commands)) = session
    else {
        return;
    };
    if !material_edit_allowed(&selection, &objects, &mut notices) {
        return;
    }
    let updates: Vec<MaterialOverrideUpdate> = selection
        .iter()
        .flat_map(|node| {
            pbr_updates_for_node(node, BLANK_MATERIAL_ASSET_ID, &material_manager, &faces)
        })
        .collect();
    if !updates.is_empty() {
        commands.write(SlCommand(Command::ModifyMaterialParams { updates }));
    }
}

/// Save the primary face's effective PBR material to inventory as a new
/// `AT_MATERIAL` item (the reference's `LLMaterialEditor::saveObjectsMaterialAs`):
/// mint an empty material item in the agent's Materials folder with
/// `CreateInventoryItem`, and hold the encoded material on
/// [`PendingMaterialCreations`] until the grid names the item, when
/// [`finish_material_creations`] writes it in. The user assigns the saved
/// material to faces via the render-material swatch (auto-assign-on-save is
/// not wired).
///
/// # Why not an upload
///
/// This was an `UploadAsset` (`NewFileAgentInventory`, class `material`), and
/// Second Life — the one grid with PBR materials — refuses that class
/// outright: `Upload_InvalidAssetType`, *Invalid asset type: material*
/// (`book/src/gridspec/assets.md` § Uploads). The reference never uploads a
/// material that way; `LLMaterialEditor::createInventoryItem` creates the
/// item and its callback saves the bytes over `UpdateMaterialAgentInventory`,
/// which is what this does.
fn handle_pbr_save_press(
    press: On<PointerPress>,
    buttons: Query<(), With<PbrSaveButton>>,
    faces: RenderFaceLookup,
    session: Option<PbrSaveSession<'_>>,
) {
    if press.button != PointerButton::Primary || !buttons.contains(press.entity) {
        return;
    }
    // Absent only in the gallery / `ui_test` hosts.
    let Some((selection, material_manager, inventory, mut pending, mut commands)) = session else {
        return;
    };
    let (material_id, base, over) = representative_pbr(&selection, &material_manager, &faces);
    if material_id.is_none() {
        // No PBR material on the face to save.
        return;
    }
    let effective = effective_pbr_material(base, over.as_ref());
    let Some(folder_id) = inventory
        .folder_by_type(sl_client_bevy::FolderType::Material)
        .or_else(|| inventory.agent_root())
    else {
        return;
    };
    pending.enqueue(sl_client_bevy::encode_material_asset(&effective));
    commands.write(SlCommand(new_material_item(NEW_MATERIAL_NAME, folder_id)));
}

/// The name a material saved from the Build window is filed under — the
/// reference's `SaveMaterialAs` default, its *New Material* string.
const NEW_MATERIAL_NAME: &str = "New Material";

/// The `CreateInventoryItem` that mints an empty **material** item named
/// `name` in `folder` — the reference's `LLMaterialEditor::createInventoryItem`:
/// no transaction (no asset of ours is bound to it; the body is saved over it
/// afterwards) and no subtype.
fn new_material_item(name: &str, folder: InventoryFolderKey) -> Command {
    Command::CreateInventoryItem(NewInventoryItem {
        folder_id: folder,
        transaction_id: Uuid::nil(),
        next_owner_mask: Permissions::DEFAULT_NEXT_OWNER,
        asset_type: AssetType::Material,
        inv_type: InventoryType::Material,
        // `NO_INV_SUBTYPE`: the byte is the generic subtype, and 0 is none.
        wearable_type: WearableType::from_code(0),
        name: name.to_owned(),
        description: String::new(),
    })
}

/// The **material** items the Build window's Save asked the grid for and has
/// not yet seen named, oldest first, each with the encoded material to write
/// into it.
///
/// `UpdateCreateInventoryItem` names the fresh item but not which request it
/// answers (the callback id is the session's own), so replies are matched in
/// order, as the settings creators match theirs
/// (`sl_viewer_intents::PendingSettingsCreations`). The two queues never take
/// each other's replies: each reads only items of its own asset type.
#[derive(Resource, Debug, Default)]
struct PendingMaterialCreations {
    /// The bodies of the creations in flight, oldest first.
    queue: VecDeque<Vec<u8>>,
    /// The items this queue has already filled. Second Life announces an item
    /// again with the same message when a capability save rewrites it — which
    /// the fill itself is — and that announcement must not spend the entry of
    /// a creation still in flight.
    filled: HashSet<InventoryKey>,
}

impl PendingMaterialCreations {
    /// Enqueue a creation's body, so the reply that names its item is matched
    /// to it.
    fn enqueue(&mut self, body: Vec<u8>) {
        self.queue.push_back(body);
    }

    /// Match an announced material item to the oldest creation in flight,
    /// returning the body to write into it — `None` for an item this queue
    /// did not ask for (an accepted offer, a rewrite of one it already filled,
    /// an item the inventory already held).
    fn claim(&mut self, item: InventoryKey, known: bool) -> Option<Vec<u8>> {
        if known || self.filled.contains(&item) {
            return None;
        }
        let body = self.queue.pop_front()?;
        let _new = self.filled.insert(item);
        Some(body)
    }
}

/// Finish a Build-window material Save when its item is announced: write the
/// encoded material into it over `UpdateMaterialAgentInventory`
/// ([`Command::UpdateInventoryAsset`]) — the second half of
/// [`handle_pbr_save_press`], as `LLObjectsMaterialItemCallback::fire` is the
/// second half of `LLMaterialEditor::createInventoryItem`.
fn finish_material_creations(
    mut events: MessageReader<SlEvent>,
    inventory: Option<Res<crate::inventory::InventoryModel>>,
    mut pending: ResMut<PendingMaterialCreations>,
    mut commands: MessageWriter<SlCommand>,
) {
    for event in events.read() {
        let SlSessionEvent::InventoryItemCreated { item, .. } = &event.0 else {
            continue;
        };
        // The wire item carries raw type codes, not the typed enums.
        if i32::from(item.item_type) != AssetType::Material.to_code() {
            continue;
        }
        let known = inventory
            .as_ref()
            .is_some_and(|model| model.find_item(item.item_id).is_some());
        let Some(data) = pending.claim(item.item_id, known) else {
            continue;
        };
        commands.write(SlCommand(Command::UpdateInventoryAsset {
            location: AssetUpdateLocation::AgentInventory {
                item_id: item.item_id,
            },
            asset_type: UpdatableAssetType::Material,
            data,
        }));
    }
}

/// Apply `edit` to every selected face's resolved legacy material and send them
/// over the `RenderMaterials` PUT — the shared spine of the legacy commits.
fn apply_legacy_edit(
    selection: &SelectionSet,
    legacy_manager: &LegacyMaterialManager,
    prim_faces: &PrimFaceLookup,
    commands: &mut MessageWriter<SlCommand>,
    edit: impl Fn(&mut LegacyMaterial),
) {
    let mut updates: Vec<FaceMaterialPut> = Vec::new();
    for node in selection.iter() {
        let local_id = node.scoped().id().0;
        let faces = prim_faces.current_faces(node.entity);
        if faces.is_empty() {
            continue;
        }
        for index in node_face_indices(node, faces.len()) {
            let Some(face) = faces.get(index) else {
                continue;
            };
            let Ok(face_id) = u8::try_from(index) else {
                continue;
            };
            let mut material = legacy_material_of(face, legacy_manager);
            edit(&mut material);
            updates.push(FaceMaterialPut {
                local_id,
                face: face_id,
                material: Some(material),
            });
        }
    }
    if !updates.is_empty() {
        commands.write(SlCommand(Command::SetRenderMaterials { updates }));
    }
}

// ---------------------------------------------------------------------------
// Small helpers.
// ---------------------------------------------------------------------------

/// Format a field value the way its input kind displays it (integer, or three
/// decimals for a float).
fn format_field(kind: TextInputKind, value: f32) -> String {
    match kind {
        TextInputKind::Integer => round_to_i64(value).to_string(),
        _float => format!("{value:.3}"),
    }
}

/// Round and clamp a display value to a `u8` material byte.
const fn clamp_to_byte(value: f32) -> u8 {
    round_to_byte(value)
}

/// Round a display value to a colour / scalar byte, clamped to 0..=255.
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

/// Round a display value to the integer a scalar field shows.
const fn round_to_i64(value: f32) -> i64 {
    let rounded = value.round();
    if rounded.is_finite() {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "a bounded 0..=255 scalar entry, finite and small"
        )]
        let int = rounded as i64;
        int
    } else {
        0
    }
}

/// Widen a combo index to the `f32` the byte clamp takes.
const fn from_usize(value: usize) -> f32 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "a small combo index (0..=3) widens exactly to f32"
    )]
    let float = value as f32;
    float
}

/// The byte at `index` of an RGBA quad (0 outside 0..4).
fn byte_at(color: [u8; 4], index: usize) -> u8 {
    color.get(index).copied().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, AssetType, AssetUpdateLocation, Command, InventoryFolderKey, InventoryItem,
        InventoryKey, InventoryType, OwnerKey, Permissions, Permissions5, SlCommand, SlEvent,
        SlSessionEvent, UpdatableAssetType, Uuid,
    };

    use super::{
        LegacyField, NEW_MATERIAL_NAME, PendingMaterialCreations, default_legacy_material,
        finish_material_creations, new_material_item, override_kept_under_new_material,
        round_to_byte,
    };

    /// A material assigned over a face clears its override, keeping only the
    /// texture transforms, as the reference's `queueApply` does — and the
    /// `gltf_json` is never left out, which Second Life takes as "keep the
    /// override". Found on aditi, where a picked material stayed under the
    /// face's old override.
    #[test]
    fn a_new_material_clears_the_override_but_its_transforms() {
        use sl_client_bevy::{
            MaterialOverride, TextureTransformOverride, encode_override_gltf_json,
        };

        assert_eq!(override_kept_under_new_material(None), "", "no override");
        let tinted = MaterialOverride {
            base_color: Some([1.0, 0.0, 0.0, 1.0]),
            metallic_factor: Some(1.0),
            roughness_factor: Some(0.0),
            ..MaterialOverride::default()
        };
        assert_eq!(
            override_kept_under_new_material(Some(&tinted)),
            "",
            "tints and factors go with the old material"
        );
        let mut placed = tinted;
        let transform = TextureTransformOverride {
            offset: Some([0.25, 0.5]),
            scale: Some([2.0, 2.0]),
            rotation: Some(0.5),
        };
        if let Some(slot) = placed.transforms.get_mut(0) {
            *slot = transform;
        }
        let kept = override_kept_under_new_material(Some(&placed));
        let expected = encode_override_gltf_json(&MaterialOverride {
            transforms: placed.transforms,
            ..MaterialOverride::default()
        });
        assert_eq!(kept, expected, "only the texture transforms stay");
        assert!(
            !kept.contains("baseColorFactor") && !kept.contains("metallicFactor"),
            "{kept}"
        );
    }

    /// A legacy transform field round-trips degrees ⇔ radians.
    #[test]
    fn normal_rotation_is_degrees() {
        let mut material = default_legacy_material();
        LegacyField::NormalRotation.apply(&mut material, 90.0);
        assert!((material.normal_rotation - core::f32::consts::FRAC_PI_2).abs() < 1.0e-4);
        assert!((LegacyField::NormalRotation.display_value(&material) - 90.0).abs() < 1.0e-3);
    }

    /// The glossiness scalar clamps into the byte range.
    #[test]
    fn glossiness_clamps() {
        let mut material = default_legacy_material();
        LegacyField::Glossiness.apply(&mut material, 300.0);
        assert_eq!(material.specular_exponent, 255);
        assert!((LegacyField::Glossiness.display_value(&material) - 255.0).abs() < f32::EPSILON);
    }

    /// The default material carries the reference specular exponent.
    #[test]
    fn default_specular_exponent() {
        assert_eq!(default_legacy_material().specular_exponent, 51);
    }

    /// The byte rounder clamps and rounds.
    #[test]
    fn byte_rounder_clamps() {
        assert_eq!(round_to_byte(-5.0), 0);
        assert_eq!(round_to_byte(300.0), 255);
        assert_eq!(round_to_byte(127.6), 128);
    }

    /// **A material Save asks for an empty material item, never an upload**:
    /// Second Life refuses `NewFileAgentInventory` for the material class, so
    /// the item is made with `CreateInventoryItem`, binding no transaction.
    #[test]
    fn a_material_save_creates_an_empty_material_item() -> Result<(), String> {
        let folder = InventoryFolderKey::from(Uuid::from_u128(0xF0));
        let command = new_material_item("Polished", folder);
        let Command::CreateInventoryItem(new) = command else {
            return Err(format!("a material is saved with {command:?}"));
        };
        assert_eq!(
            (
                new.folder_id,
                new.asset_type,
                new.inv_type,
                new.transaction_id,
                new.wearable_type.to_code(),
                new.name.as_str(),
            ),
            (
                folder,
                AssetType::Material,
                InventoryType::Material,
                Uuid::nil(),
                0,
                "Polished",
            )
        );
        Ok(())
    }

    /// An announced wire item `id` of `asset_type`.
    fn announced(id: u128, asset_type: AssetType) -> SlEvent {
        let agent = AgentKey::from(Uuid::from_u128(0xA9));
        SlEvent(SlSessionEvent::InventoryItemCreated {
            sim_approved: true,
            transaction_id: Uuid::nil(),
            callback_id: None,
            item: InventoryItem {
                item_id: InventoryKey::from(Uuid::from_u128(id)),
                folder_id: InventoryFolderKey::from(Uuid::from_u128(0xF0)),
                name: NEW_MATERIAL_NAME.to_owned(),
                description: String::new(),
                asset_id: Uuid::from_u128(0xA55E7),
                item_type: i8::try_from(asset_type.to_code()).unwrap_or(-1),
                inv_type: 0,
                flags: 0,
                sale_type: 0,
                sale_price: None,
                creation_date: 0,
                owner: OwnerKey::Agent(agent),
                last_owner_id: Uuid::nil(),
                creator_id: agent,
                group: None,
                permissions: Permissions5 {
                    base: Permissions::empty(),
                    owner: Permissions::empty(),
                    group: Permissions::empty(),
                    everyone: Permissions::empty(),
                    next_owner: Permissions::empty(),
                },
            },
        })
    }

    /// Feed `events` to [`finish_material_creations`] with `bodies` in flight,
    /// returning every `(item, body)` it wrote into a material item.
    fn finished(bodies: &[&[u8]], events: Vec<SlEvent>) -> Vec<(u128, Vec<u8>)> {
        let mut app = App::new();
        app.add_message::<SlEvent>()
            .add_message::<SlCommand>()
            .init_resource::<PendingMaterialCreations>()
            .add_systems(Update, finish_material_creations);
        for body in bodies {
            app.world_mut()
                .resource_mut::<PendingMaterialCreations>()
                .enqueue(body.to_vec());
        }
        for event in events {
            let _id = app.world_mut().write_message(event);
        }
        app.update();
        let written = app.world().resource::<Messages<SlCommand>>();
        written
            .iter_current_update_messages()
            .filter_map(|command| match &command.0 {
                Command::UpdateInventoryAsset {
                    location: AssetUpdateLocation::AgentInventory { item_id },
                    asset_type: UpdatableAssetType::Material,
                    data,
                } => Some((item_id.uuid().as_u128(), data.clone())),
                _other => None,
            })
            .collect()
    }

    /// A material edit the grid refuses is told in local chat with the grid's
    /// reason; one it takes is not.
    #[test]
    fn a_refused_material_edit_is_told() {
        use crate::intents::LocalChatNotice;

        let mut app = App::new();
        app.add_message::<SlEvent>()
            .add_message::<LocalChatNotice>()
            .add_systems(Update, super::report_refused_material_edits);
        for (success, message) in [(true, ""), (false, "permission denied")] {
            let _id =
                app.world_mut()
                    .write_message(SlEvent(SlSessionEvent::MaterialParamsResult {
                        success,
                        message: message.to_owned(),
                    }));
        }
        app.update();
        let told: Vec<String> = app
            .world()
            .resource::<Messages<LocalChatNotice>>()
            .iter_current_update_messages()
            .map(|notice| notice.text.clone())
            .collect();
        assert_eq!(
            told,
            vec![
                "Build Tools: the region refused the material change (permission denied)."
                    .to_owned()
            ]
        );
    }

    /// **Each announced material item gets the body of the Save that asked for
    /// it, in order**, and nothing else spends an entry: an item of another
    /// type (a settings item, another queue's reply), and Second Life's second
    /// announcement of an item the fill itself rewrote.
    #[test]
    fn announced_material_items_are_filled_in_order() {
        let written = finished(
            &[b"first", b"second"],
            vec![
                announced(0x51, AssetType::Settings),
                announced(0x1, AssetType::Material),
                announced(0x1, AssetType::Material),
                announced(0x2, AssetType::Material),
            ],
        );
        assert_eq!(
            written,
            vec![(0x1, b"first".to_vec()), (0x2, b"second".to_vec())]
        );
    }

    /// A material item nobody here asked for — an accepted offer — is left
    /// alone.
    #[test]
    fn an_unasked_material_item_is_left_alone() {
        assert_eq!(
            finished(&[], vec![announced(0x1, AssetType::Material)]),
            vec![]
        );
    }

    /// An item the inventory already holds is a rewrite, not the creation in
    /// flight, and keeps that creation's body for the item still to come.
    #[test]
    fn a_known_item_does_not_spend_a_creation() {
        let mut pending = PendingMaterialCreations::default();
        pending.enqueue(b"body".to_vec());
        let known = InventoryKey::from(Uuid::from_u128(0x7));
        let fresh = InventoryKey::from(Uuid::from_u128(0x8));
        assert_eq!(pending.claim(known, true), None);
        assert_eq!(pending.claim(fresh, false), Some(b"body".to_vec()));
    }
}
