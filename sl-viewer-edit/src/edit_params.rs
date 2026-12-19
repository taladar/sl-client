//! The build floater's **parameter tabs** (`viewer-prim-parameter-editing`):
//! the Object-tab editors — name & description, the physical / temporary /
//! phantom flags, the prim **shape** parameters (type, cut, hollow & hollow
//! shape, twist, taper / hole size, shear, the per-type advanced cut, taper
//! profile, radius offset, revolutions, skew) — and the Features-tab editors —
//! the physical material, the flexible path, the light source, the animated
//! mesh flag, the reflection probe (its rules in `edit_probe`) and the
//! physics shape type with the gravity, friction, density and bounciness
//! spinners (`viewer-build-physics-params`).
//!
//! # Model
//!
//! - Everything reads the **primary selection**
//!   ([`crate::world_api::SelectionSet`]) through
//!   [`ObjectState::edit_data`] (shape / flags / material / extra params) and
//!   the node's `ObjectProperties` (name / description). Widgets rewrite only
//!   when that snapshot **changes** (`ShownSnapshot`), so a just-committed
//!   edit is not clobbered back to the pre-echo value while the simulator's
//!   confirming `ObjectUpdate` is in flight.
//! - **Commits** mirror the reference viewer's message split: name /
//!   description go out as `ObjectName` / `ObjectDescription`; the flag
//!   toggles as an `ObjectFlagUpdate`; the material cycle as `ObjectMaterial`;
//!   every shape edit rebuilds the **full** quantized [`PrimShapeParams`] from
//!   the displayed fields (the reference's `getVolumeParams` — there are no
//!   incremental shape sends) and goes out as `ObjectShape`; the flexi / light
//!   editors rebuild the object's **complete** [`ObjectExtraParams`] (the wire
//!   message states the whole set — a partial send would clear the sculpt /
//!   animesh / render-material params) and go out as `ObjectExtraParams`.
//! - The **S/T flip** (the reference's single biggest shape gotcha,
//!   `llpanelobject.cpp`): for a sphere / torus / tube / ring the "Path Cut"
//!   row edits the *path* begin/end and the advanced row ("Dimple" / "Profile
//!   Cut") the *profile* begin/end; for a box / cylinder / prism it is exactly
//!   reversed ("Slice" = path). `ShapeField` display values likewise scale
//!   twist by ±180° on a linear path and ±360° on a circular one, show hollow
//!   as a percentage, and show the box-family taper as `1 − ratio`.
//! - Deliberate deviations from the reference, pending their own tasks: the
//!   type / hollow-shape / material combos are **cycle buttons**
//!   ([[viewer-ui-combo-widget]]), the light colour is three numeric sRGB
//!   fields ([[viewer-ui-color-picker]]), and the sculpt texture / spotlight
//!   projector texture are not editable ([[viewer-ui-texture-picker]]) — a
//!   sculpt keeps its identity (switching a prim *to* sculpt is not offered),
//!   and an existing spotlight's FOV / focus / ambiance stay editable.
//! - Making a prim a **reflection probe** asks first (`ReflectionProbeApplied`)
//!   and then, as the reference's `doSendIsReflectionProbe` does, makes the
//!   volume match the probe: phantom, no PBR material, every face transparent,
//!   and a fresh box (a prim on a linear path — Firestorm's choice over the
//!   stock viewer's sphere) or sphere. A volume-type change that flips the box
//!   bit does the same, a sphere taking the prim's X size on every axis.
//!   The Dynamic checkbox shows while realtime mirrors are off and the Update
//!   Type combo while they are on, as the reference swaps them on
//!   `RenderMirrors`.
//! - The **physics block** shows where the region lists the physics shape
//!   types it accepts (`SimulatorFeatures`' `PhysicsShapeTypes`) and opens
//!   once the prim's physics record ([`ObjectPhysicsShapes`]) is in. Each
//!   edit sends the whole record as the `ObjectFlagUpdate`'s `ExtraPhysics`
//!   block beside the prim's own flags, as the reference's
//!   `updateFlags(true)` does, and keeps it locally at once. Prim is offered
//!   for a mesh only with a physics shape of its own.
//!
//! Reference (Firestorm, read-only): `llpanelobject`, `llpanelvolume`;
//! messages `ObjectName`, `ObjectDescription`, `ObjectFlagUpdate`,
//! `ObjectMaterial`, `ObjectShape`, `ObjectExtraParams`, `ObjectImage`,
//! `MultipleObjectUpdate`; the `ModifyMaterialParams` capability.

use bevy::input_focus::InputFocus;
use bevy::prelude::*;
use bevy::ui::Checked;
use bevy::ui_widgets::ValueChange;

use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use bevy::text::{EditableText, FontCx, LayoutCx};
use bevy_flair::style::components::ClassList;
use bevy_fluent::Localization;
use sl_client_bevy::{
    AgentKey, CircuitId, Command, ExtendedMesh, FlexibleData, GroupKey, HoleType, LightData,
    Material, MaterialOverrideUpdate, ObjectExtraParams, ObjectFlagSettings, ObjectKey,
    ObjectPhysicsData, ObjectTransform, OwnerKey, PathCurve, PermissionField, Permissions,
    Permissions5, PhysicsShapeType, PhysicsShapeTypes, PrimShapeFloat, PrimShapeParams,
    ProfileCurve, ReflectionProbeFlags, RegionLocalObjectId, ScopedObjectId, SculptOrMeshKey,
    SlCommand, SlEvent, SlSessionEvent, TextureEntry, TextureFace, Uuid, Vector, pcode,
};
use sl_viewer_notifications::{NotificationResponse, OkCancel, ShowNotification, TemplateRef};
use sl_viewer_settings::ViewerSettings;
use sl_viewer_settings::keys::probes::RENDER_MIRRORS_SETTING;
use sl_viewer_world_view::physics::ObjectPhysicsShapes;

use crate::edit_probe::{
    ANIMATED_MESH_ENABLED_FLAG, AnimeshFacts, AnimeshLimits, PROBE_DEFAULTS, PROBE_MAX_AMBIANCE,
    PROBE_MAX_NEAR_CLIP, ProbeChange, ProbeUpdate, ProbeVolume, animesh_allowed,
    apply_probe_change, ingest_animesh_limits,
};
use crate::edit_texture::PrimFaceLookup;
use crate::ui_combo::{
    ComboChanged, ComboRow, ComboRowStates, ComboSelection, ComboSpec, SetComboOptions, spawn_combo,
};
use sl_viewer_world_objects::meshes::MeshManager;

use crate::edit_tool::{
    BuildTabPages, LABEL_CLASS, TOOL_FONT_SIZE, VALUE_CLASS, name_part, spawn_row_label,
    spoken_label,
};
use crate::i18n::{Translated, Translator};
use crate::intents::{GroupPicked, OpenGroupPicker};
use crate::social::GroupsModel;
use crate::ui::{UiPanelShown, column, row};
use crate::ui_font::UiFont;
use crate::ui_spawn::{self, ButtonKind, ButtonSpec, UiLabel};
use crate::ui_spinner::{FieldCommits, SpinStep, Spinner, SpinnerSpec, spawn_spinner};
use crate::ui_text::set_editor_text;
use crate::ui_text_input::{TextInputKind, TextInputSpec, TextInputValue, spawn_text_input};
use crate::world_api::AvatarState;
use crate::world_api::EditToolState;
use crate::world_api::ObjectState;
use crate::world_api::SelectionSet;

// ---------------------------------------------------------------------------
// Wire constants (the reference's `llprimitive.cpp` limits, SL variants).
// ---------------------------------------------------------------------------

// Every `PrimFlags` bit lives in one place, shared with the build-tool
// permission gate and the object menus.
use crate::world_api::{
    FLAGS_OBJECT_COPY, FLAGS_OBJECT_MODIFY, FLAGS_OBJECT_MOVE, FLAGS_OBJECT_TRANSFER,
    FLAGS_PHANTOM, FLAGS_TEMPORARY_ON_REZ, FLAGS_USE_PHYSICS,
};
use sl_viewer_ui_core::semantic::LabelledBy;
use sl_viewer_ui_core::skin_palette::SkinPalette;

/// The group-share mask (the reference's `onCommitGroupShare`): modify +
/// move + copy on the group mask, toggled as one.
const GROUP_SHARE_MASK: Permissions = Permissions::MODIFY
    .union(Permissions::MOVE)
    .union(Permissions::COPY);

/// The **group**-picker field name for the General tab's Set… (see
/// `OpenGroupPicker::field`).
const PICK_GROUP: &str = "build-group";

/// The minimum surviving slice between a cut begin and end (the reference's
/// `OBJECT_MIN_CUT_INC`).
const MIN_CUT_GAP: f32 = 0.02;

/// The maximum hollow, as a fraction (the reference's SL
/// `SL_OBJECT_MAX_HOLLOW_SIZE`, 95%).
const MAX_HOLLOW: f32 = 0.95;

/// The minimum torus-family hole size (the reference's SL
/// `SL_OBJECT_MIN_HOLE_SIZE`).
const MIN_HOLE_SIZE: f32 = 0.05;

/// The maximum torus-family hole size Y (the reference's
/// `OBJECT_MAX_HOLE_SIZE_Y`).
const MAX_HOLE_SIZE_Y: f32 = 0.5;

/// The linear-path twist range, in degrees (`OBJECT_TWIST_LINEAR_MIN/MAX`).
const TWIST_LINEAR_MAX_DEG: f32 = 180.0;

/// The circular-path twist range, in degrees (`OBJECT_TWIST_MIN/MAX`).
const TWIST_CIRCULAR_MAX_DEG: f32 = 360.0;

/// The name field's byte cap (the wire `ObjectName` limit).
const MAX_NAME_CHARS: usize = 63;

/// The description field's byte cap (the wire `ObjectDescription` limit).
const MAX_DESCRIPTION_CHARS: usize = 127;

/// The light-radius cap, in metres (the reference's `LIGHT_MAX_RADIUS` = 20).
const MAX_LIGHT_RADIUS: f32 = 20.0;

/// The light-falloff cap (the reference's `LIGHT_MAX_FALLOFF` = 2).
const MAX_LIGHT_FALLOFF: f32 = 2.0;

/// The spotlight field-of-view cap (the reference's `Light FOV` spinner max).
const MAX_SPOT_FOV: f32 = 3.0;

/// The spotlight focus range (the reference's `Light Focus` spinner ±20).
const MAX_SPOT_FOCUS: f32 = 20.0;

/// The physics gravity multiplier's range (`floater_tools.xml`'s "Physics
/// Gravity" spinner, and the simulator's `GravityModifier` bounds).
const PHYSICS_GRAVITY_RANGE: (f32, f32) = (-1.0, 28.0);

/// The physics friction's range ("Physics Friction").
const PHYSICS_FRICTION_RANGE: (f32, f32) = (0.0, 255.0);

/// The physics density's range in kg/m³ ("Physics Density").
const PHYSICS_DENSITY_RANGE: (f32, f32) = (1.0, 22_587.0);

/// The physics restitution's range ("Physics Restitution").
const PHYSICS_RESTITUTION_RANGE: (f32, f32) = (0.0, 1.0);

/// The physics shape combo's entries, in the reference's order
/// (`LLPanelVolume::getState` adds None, then Prim, then Convex Hull).
const PHYSICS_SHAPE_ENTRIES: [PhysicsShapeType; 3] = [
    PhysicsShapeType::None,
    PhysicsShapeType::Prim,
    PhysicsShapeType::ConvexHull,
];

/// The physics shape combo's element id.
const PHYSICS_SHAPE_COMBO: &str = "build-physics-shape";

/// The flexi scalar range cap (gravity / friction / wind / tension / force
/// spinners all sit inside ±10 in the reference).
const MAX_FLEXI_SCALAR: f32 = 10.0;

/// The defaults the reference seeds a **newly enabled** flexible path with
/// (the `floater_tools.xml` init values): softness 2, gravity 0.3, drag 2,
/// wind 0, tension 1, zero force.
const FLEXI_DEFAULTS: FlexibleData = FlexibleData {
    softness: 2,
    tension: 1.0,
    air_friction: 2.0,
    gravity: 0.3,
    wind_sensitivity: 0.0,
    user_force: Vector {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    },
};

/// The defaults the reference's `LLLightParams` constructor seeds a **newly
/// enabled** light with: white at full intensity, radius 10, cutoff 0,
/// falloff 0.75.
const LIGHT_DEFAULTS: LightData = LightData {
    color: [255, 255, 255, 255],
    radius: 10.0,
    cutoff: 0.0,
    falloff: 0.75,
};

// ---------------------------------------------------------------------------
// The prim-type / hollow-shape / material cycles.
// ---------------------------------------------------------------------------

/// The build combo's prim types (the reference's `comboBaseType` entries), plus
/// the read-only sculpt / mesh classifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrimTypeUi {
    /// A box (square profile, line path).
    Box,
    /// A cylinder (circle profile, line path).
    Cylinder,
    /// A prism (triangle profile, line path).
    Prism,
    /// A sphere (half-circle profile, circle path).
    Sphere,
    /// A torus (circle profile, circle path).
    Torus,
    /// A tube (square profile, circle path).
    Tube,
    /// A ring (triangle profile, circle path).
    Ring,
    /// A sculpted prim (a `PARAMS_SCULPT` block with a sculpt-map texture);
    /// not cycled to or from here (the sculpt texture needs the texture
    /// picker).
    Sculpt,
    /// A mesh object (a `PARAMS_SCULPT` block typed mesh); its shape is the
    /// asset's, so the shape rows do not apply.
    Mesh,
}

/// The `LL_SCULPT_TYPE_MASK` low bits of a sculpt-type byte.
const SCULPT_TYPE_MASK: u8 = 0x07;

/// The `LL_SCULPT_TYPE_MESH` stitching type.
const SCULPT_TYPE_MESH: u8 = 5;

impl PrimTypeUi {
    /// Classify a prim's current shape the way the reference's `getState`
    /// does (`llpanelobject.cpp`): sculpt / mesh from the sculpt block first,
    /// then the path × profile combination — with the circle-path
    /// circle-profile split into sphere vs torus by the dequantized
    /// `path_scale_y` (> 0.75 reads as a squashed sphere).
    pub(crate) fn classify(shape: &PrimShapeFloat, sculpt_type: Option<u8>) -> Self {
        if let Some(sculpt_type) = sculpt_type {
            return if sculpt_type & SCULPT_TYPE_MASK == SCULPT_TYPE_MESH {
                Self::Mesh
            } else {
                Self::Sculpt
            };
        }
        match shape.path_curve {
            PathCurve::Line | PathCurve::Flexible => match shape.profile_curve {
                ProfileCurve::Circle => Self::Cylinder,
                ProfileCurve::IsoTriangle
                | ProfileCurve::EqualTriangle
                | ProfileCurve::RightTriangle => Self::Prism,
                ProfileCurve::Square | ProfileCurve::HalfCircle => Self::Box,
            },
            PathCurve::Circle => match shape.profile_curve {
                ProfileCurve::Circle => {
                    if shape.path_scale_y > 0.75 {
                        Self::Sphere
                    } else {
                        Self::Torus
                    }
                }
                ProfileCurve::HalfCircle => Self::Sphere,
                ProfileCurve::EqualTriangle
                | ProfileCurve::IsoTriangle
                | ProfileCurve::RightTriangle => Self::Ring,
                ProfileCurve::Square => Self::Tube,
            },
            PathCurve::Circle2 => Self::Sphere,
            // The reference has hidden `MI_PATH_TEST_*` entries for these,
            // which its combo cannot show; box is its own fallback.
            PathCurve::Test => Self::Box,
        }
    }

    /// The next type in the cycle button's order (the reference combo's
    /// order); the non-cycleable sculpt / mesh types restart at box.
    pub(crate) const fn next(self) -> Self {
        match self {
            Self::Box => Self::Cylinder,
            Self::Cylinder => Self::Prism,
            Self::Prism => Self::Sphere,
            Self::Sphere => Self::Torus,
            Self::Torus => Self::Tube,
            Self::Tube => Self::Ring,
            Self::Ring | Self::Sculpt | Self::Mesh => Self::Box,
        }
    }

    /// The profile and path curves the reference's `getVolumeParams` switch
    /// applies when this type is picked (`llpanelobject.cpp:1770-1892`);
    /// `None` for the non-cycleable sculpt / mesh entries.
    pub(crate) const fn curves(self) -> Option<(ProfileCurve, PathCurve)> {
        match self {
            Self::Box => Some((ProfileCurve::Square, PathCurve::Line)),
            Self::Cylinder => Some((ProfileCurve::Circle, PathCurve::Line)),
            Self::Prism => Some((ProfileCurve::EqualTriangle, PathCurve::Line)),
            Self::Sphere => Some((ProfileCurve::HalfCircle, PathCurve::Circle)),
            Self::Torus => Some((ProfileCurve::Circle, PathCurve::Circle)),
            Self::Tube => Some((ProfileCurve::Square, PathCurve::Circle)),
            Self::Ring => Some((ProfileCurve::EqualTriangle, PathCurve::Circle)),
            Self::Sculpt | Self::Mesh => None,
        }
    }

    /// Whether the "Path Cut" row edits the **path** begin/end and the
    /// advanced row the **profile** begin/end (the reference's S/T flip for
    /// sphere / torus / tube / ring); box / cylinder / prism are reversed.
    pub(crate) const fn cut_edits_path(self) -> bool {
        matches!(self, Self::Sphere | Self::Torus | Self::Tube | Self::Ring)
    }

    /// Whether this type's path is circular, giving the ±360° twist range
    /// (a linear path twists ±180°).
    pub(crate) const fn circular_path(self) -> bool {
        matches!(self, Self::Sphere | Self::Torus | Self::Tube | Self::Ring)
    }

    /// Whether the taper-scale row displays `1 − ratio` (the box-family
    /// convention) rather than the raw ratio (sphere / torus-family "hole
    /// size").
    pub(crate) const fn taper_displays_inverted(self) -> bool {
        matches!(self, Self::Box | Self::Cylinder | Self::Prism)
    }

    /// Whether this type shows the torus-family "Hole Size" label on the
    /// scale row (vs the box-family / sphere "Taper").
    const fn size_is_hole(self) -> bool {
        matches!(self, Self::Torus | Self::Tube | Self::Ring)
    }

    /// Whether the shape rows apply at all (a sculpt / mesh keeps its asset's
    /// geometry).
    const fn shape_editable(self) -> bool {
        !matches!(self, Self::Sculpt | Self::Mesh)
    }

    /// The Fluent key naming this type on the cycle button.
    const fn label_key(self) -> &'static str {
        match self {
            Self::Box => "build-type-box",
            Self::Cylinder => "build-type-cylinder",
            Self::Prism => "build-type-prism",
            Self::Sphere => "build-type-sphere",
            Self::Torus => "build-type-torus",
            Self::Tube => "build-type-tube",
            Self::Ring => "build-type-ring",
            Self::Sculpt => "build-type-sculpt",
            Self::Mesh => "build-type-mesh",
        }
    }
}

/// The hollow-shape cycle's next entry (Default → Circle → Square → Triangle).
const fn next_hole_type(hole: HoleType) -> HoleType {
    match hole {
        HoleType::Same => HoleType::Circle,
        HoleType::Circle => HoleType::Square,
        HoleType::Square => HoleType::Triangle,
        HoleType::Triangle => HoleType::Same,
    }
}

/// The Fluent key naming a hollow shape on the cycle button.
const fn hole_label_key(hole: HoleType) -> &'static str {
    match hole {
        HoleType::Same => "build-hole-default",
        HoleType::Circle => "build-hole-circle",
        HoleType::Square => "build-hole-square",
        HoleType::Triangle => "build-hole-triangle",
    }
}

/// The material cycle's next entry — the reference combo's list (stone …
/// rubber, excluding the legacy light material, which cycling leaves).
const fn next_material(material: Material) -> Material {
    match material {
        Material::Stone => Material::Metal,
        Material::Metal => Material::Glass,
        Material::Glass => Material::Wood,
        Material::Wood => Material::Flesh,
        Material::Flesh => Material::Plastic,
        Material::Plastic => Material::Rubber,
        // Rubber wraps; the legacy Light material (not offered by the
        // reference combo either) and any future variant restart at stone.
        _other => Material::Stone,
    }
}

/// The Fluent key naming a material on the cycle button.
const fn material_label_key(material: Material) -> &'static str {
    match material {
        Material::Stone => "build-material-stone",
        Material::Metal => "build-material-metal",
        Material::Glass => "build-material-glass",
        Material::Flesh => "build-material-flesh",
        Material::Plastic => "build-material-plastic",
        Material::Rubber => "build-material-rubber",
        Material::Light => "build-material-light",
        // Wood, and any future variant `Material::from_code` collapses to it.
        _other => "build-material-wood",
    }
}

// ---------------------------------------------------------------------------
// Quantization (the exact inverses of `sl-prim`'s `PrimShape::from_params`).
// ---------------------------------------------------------------------------

/// Quantize a cut **begin** fraction (`[0, 1]` → `begin / 0.00002`).
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "f32 → u16 at the wire-quantization boundary; the value is clamped to [0, 50000] first"
)]
fn quantize_cut_begin(begin: f32) -> u16 {
    (begin.clamp(0.0, 1.0) * 50000.0).round() as u16
}

/// Quantize a cut **end** fraction (`[0, 1]` → `50000 - end / 0.00002`).
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "f32 → u16 at the wire-quantization boundary; the value is clamped to [0, 50000] first"
)]
fn quantize_cut_end(end: f32) -> u16 {
    (50000.0 - end.clamp(0.0, 1.0) * 50000.0).round() as u16
}

/// Quantize a hollow fraction (`[0, 0.95]` → `hollow / 0.00002`).
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "f32 → u16 at the wire-quantization boundary; the value is clamped to [0, 47500] first"
)]
fn quantize_hollow(hollow: f32) -> u16 {
    (hollow.clamp(0.0, MAX_HOLLOW) * 50000.0).round() as u16
}

/// Quantize a path scale ratio (`[0, 2]` → `200 - scale / 0.01`).
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "f32 → u8 at the wire-quantization boundary; the value is clamped to [0, 200] first"
)]
fn quantize_path_scale(scale: f32) -> u8 {
    (200.0 - scale.clamp(0.0, 2.0) * 100.0).round() as u8
}

/// Quantize a signed centi-unit value (twist / taper / radius offset / skew /
/// shear, quanta `0.01`) into its `i8` wire form.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "f32 → i8 at the wire-quantization boundary; the value is clamped to ±1.27 first"
)]
fn quantize_signed(value: f32) -> i8 {
    (value.clamp(-1.27, 1.27) * 100.0).round() as i8
}

/// Quantize a shear value into the wire's `u8` field, which carries the `i8`
/// two's-complement bits (the viewer reads it back as `S8`).
fn quantize_shear(value: f32) -> u8 {
    quantize_signed(value.clamp(-0.5, 0.5)).cast_unsigned()
}

/// Quantize path revolutions (`[1, 4]` → `(revolutions - 1) / 0.015`).
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "f32 → u8 at the wire-quantization boundary; the value is clamped to [0, 200] first"
)]
fn quantize_revolutions(revolutions: f32) -> u8 {
    ((revolutions.clamp(1.0, 4.0) - 1.0) / 0.015).round() as u8
}

// ---------------------------------------------------------------------------
// sRGB ↔ linear (the light colour swatch stand-in).
// ---------------------------------------------------------------------------

/// One linear wire colour byte, as its (unrounded) sRGB `0..=255` display
/// value; the field's one-decimal formatting does the rounding.
fn linear_byte_to_srgb(byte: u8) -> f32 {
    let linear = f32::from(byte) / 255.0;
    let srgb = if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    };
    srgb * 255.0
}

/// One sRGB `0..=255` display value, converted back to its linear wire byte.
///
/// The whole-number display is coarser than the linear byte grid in the
/// bright range (the sRGB curve compresses there), so after the analytic
/// inverse the neighbouring bytes are checked against the **forward** mapping
/// and the closest taken — an unedited displayed value then always
/// round-trips to the byte it came from.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "f32 → u8 at the wire-colour boundary; the value is clamped to [0, 255] first"
)]
fn srgb_to_linear_byte(srgb_255: f32) -> u8 {
    let srgb_255 = srgb_255.clamp(0.0, 255.0);
    let srgb = srgb_255 / 255.0;
    let linear = if srgb <= 0.040_45 {
        srgb / 12.92
    } else {
        ((srgb + 0.055) / 1.055).powf(2.4)
    };
    let candidate = (linear * 255.0).round().clamp(0.0, 255.0) as u8;
    [
        candidate.saturating_sub(1),
        candidate,
        candidate.saturating_add(1),
    ]
    .into_iter()
    .min_by(|a, b| {
        let error = |byte: u8| (linear_byte_to_srgb(byte) - srgb_255).abs();
        error(*a).total_cmp(&error(*b))
    })
    .unwrap_or(candidate)
}

/// A `[0, 1]` fraction to its wire byte.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "f32 → u8 at the wire-colour boundary; the value is clamped to [0, 255] first"
)]
fn unit_to_byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

// ---------------------------------------------------------------------------
// The widget markers.
// ---------------------------------------------------------------------------

/// Which editor a parameter text field is, deciding its display value, its
/// clamps, and which commit family an edit belongs to.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ParamField {
    /// The object name (`ObjectName`).
    Name,
    /// The object description (`ObjectDescription`).
    Description,
    /// Path-cut begin (the S/T-flipped "Path Cut" row).
    CutBegin,
    /// Path-cut end.
    CutEnd,
    /// Hollow, displayed as a percentage.
    Hollow,
    /// Twist begin, in degrees.
    TwistBegin,
    /// Twist end, in degrees.
    TwistEnd,
    /// The taper / hole-size X (the wire `path_scale_x`).
    ScaleX,
    /// The taper / hole-size Y (the wire `path_scale_y`).
    ScaleY,
    /// Top shear X.
    ShearX,
    /// Top shear Y.
    ShearY,
    /// The advanced cut begin (the S/T-flipped "Profile Cut" / "Dimple" /
    /// "Slice" row).
    AdvBegin,
    /// The advanced cut end.
    AdvEnd,
    /// The torus-family taper-profile X (the wire `path_taper_x`).
    TaperX,
    /// The torus-family taper-profile Y.
    TaperY,
    /// The path radius offset.
    RadiusOffset,
    /// The path revolutions.
    Revolutions,
    /// The path skew.
    Skew,
    /// Flexi softness (0–3, integer).
    FlexSoftness,
    /// Flexi gravity.
    FlexGravity,
    /// Flexi drag (air friction).
    FlexFriction,
    /// Flexi wind sensitivity.
    FlexWind,
    /// Flexi tension.
    FlexTension,
    /// Flexi force X.
    FlexForceX,
    /// Flexi force Y.
    FlexForceY,
    /// Flexi force Z.
    FlexForceZ,
    /// Light colour red, sRGB `0..=255`.
    LightRed,
    /// Light colour green.
    LightGreen,
    /// Light colour blue.
    LightBlue,
    /// Light intensity, `[0, 1]`.
    LightIntensity,
    /// Light radius, metres.
    LightRadius,
    /// Light falloff.
    LightFalloff,
    /// Spotlight field of view (an existing projector's `LightImage`).
    SpotFov,
    /// Spotlight focus.
    SpotFocus,
    /// Spotlight ambiance.
    SpotAmbiance,
    /// Reflection-probe ambiance.
    ProbeAmbiance,
    /// Reflection-probe near clip, metres.
    ProbeNearClip,
    /// The physics gravity multiplier.
    PhysicsGravity,
    /// The physics friction.
    PhysicsFriction,
    /// The physics density, kg/m³.
    PhysicsDensity,
    /// The physics restitution (bounciness).
    PhysicsRestitution,
}

/// Which wire message a committed [`ParamField`] edit rebuilds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommitFamily {
    /// `ObjectName`.
    Name,
    /// `ObjectDescription`.
    Description,
    /// `ObjectShape` (rebuilt from all shape fields).
    Shape,
    /// `ObjectExtraParams` with the flexi block rebuilt.
    Flexi,
    /// `ObjectExtraParams` with the light block rebuilt.
    Light,
    /// `ObjectExtraParams` with the spotlight projection rebuilt.
    Spot,
    /// `ObjectExtraParams` with the reflection-probe block changed.
    Probe,
    /// `ObjectFlagUpdate` with its `ExtraPhysics` block, the whole physics
    /// record with the one field changed.
    Physics,
}

impl ParamField {
    /// The field's input kind.
    const fn input_kind(self) -> TextInputKind {
        match self {
            Self::Name | Self::Description => TextInputKind::Line,
            Self::FlexSoftness => TextInputKind::NonNegativeInteger,
            _numeric => TextInputKind::Float,
        }
    }

    /// The commit family a committed edit of this field belongs to.
    const fn family(self) -> CommitFamily {
        match self {
            Self::Name => CommitFamily::Name,
            Self::Description => CommitFamily::Description,
            Self::CutBegin
            | Self::CutEnd
            | Self::Hollow
            | Self::TwistBegin
            | Self::TwistEnd
            | Self::ScaleX
            | Self::ScaleY
            | Self::ShearX
            | Self::ShearY
            | Self::AdvBegin
            | Self::AdvEnd
            | Self::TaperX
            | Self::TaperY
            | Self::RadiusOffset
            | Self::Revolutions
            | Self::Skew => CommitFamily::Shape,
            Self::FlexSoftness
            | Self::FlexGravity
            | Self::FlexFriction
            | Self::FlexWind
            | Self::FlexTension
            | Self::FlexForceX
            | Self::FlexForceY
            | Self::FlexForceZ => CommitFamily::Flexi,
            Self::LightRed
            | Self::LightGreen
            | Self::LightBlue
            | Self::LightIntensity
            | Self::LightRadius
            | Self::LightFalloff => CommitFamily::Light,
            Self::SpotFov | Self::SpotFocus | Self::SpotAmbiance => CommitFamily::Spot,
            Self::ProbeAmbiance | Self::ProbeNearClip => CommitFamily::Probe,
            Self::PhysicsGravity
            | Self::PhysicsFriction
            | Self::PhysicsDensity
            | Self::PhysicsRestitution => CommitFamily::Physics,
        }
    }

    /// How many decimals the field displays.
    const fn decimals(self) -> usize {
        match self {
            Self::Name
            | Self::Description
            | Self::FlexSoftness
            | Self::TwistBegin
            | Self::TwistEnd => 0,
            // One decimal keeps the sRGB colour display injective over the
            // linear wire bytes (the curve's minimum slope is ≈ 0.44 per
            // byte), so an unedited channel round-trips exactly.
            Self::Hollow
            | Self::LightRed
            | Self::LightGreen
            | Self::LightBlue
            | Self::PhysicsDensity => 1,
            Self::Revolutions
            | Self::Skew
            | Self::FlexGravity
            | Self::FlexFriction
            | Self::FlexWind
            | Self::FlexTension
            | Self::PhysicsGravity
            | Self::PhysicsFriction
            | Self::PhysicsRestitution => 2,
            _fine => 3,
        }
    }

    /// Format `value` the way this field displays it.
    fn format(self, value: f32) -> String {
        format!("{value:.precision$}", precision = self.decimals())
    }

    /// What one arrow step of this field does for a selection of
    /// `prim_type` (`None` before anything is selected), or `None` for a
    /// field that is no spinner — the name and description, and the light
    /// colour channels, which the reference edits with a colour swatch.
    ///
    /// The reference's `floater_tools.xml` spinners, with the ranges
    /// `LLPanelObject::getState` re-sets per prim type: a circular path twists
    /// ±360° in 18° steps, a linear one ±180° in 9°; the taper row is a
    /// hole size on the torus family, a 0–1 ratio on a sphere and an inverted
    /// ±1 taper on the box family. The decimals are [`Self::decimals`], so a
    /// step shows what a re-sync would.
    fn spin_step(self, prim_type: Option<PrimTypeUi>) -> Option<SpinStep> {
        let decimals = self.decimals();
        let step =
            |increment: f64, min: f64, max: f64| Some(SpinStep::new(increment, min, max, decimals));
        let circular = prim_type.is_some_and(PrimTypeUi::circular_path);
        let twist = f64::from(if circular {
            TWIST_CIRCULAR_MAX_DEG
        } else {
            TWIST_LINEAR_MAX_DEG
        });
        let twist_increment = if circular { 18.0 } else { 9.0 };
        let (scale_min, scale_max_x, scale_max_y) = match prim_type {
            Some(PrimTypeUi::Torus | PrimTypeUi::Tube | PrimTypeUi::Ring) => {
                (f64::from(MIN_HOLE_SIZE), 1.0, f64::from(MAX_HOLE_SIZE_Y))
            }
            Some(PrimTypeUi::Sphere) => (0.0, 1.0, 1.0),
            _box_family => (-1.0, 1.0, 1.0),
        };
        match self {
            Self::Name
            | Self::Description
            | Self::LightRed
            | Self::LightGreen
            | Self::LightBlue => None,
            Self::CutBegin => step(0.025, 0.0, 0.98),
            Self::CutEnd => step(0.025, 0.02, 1.0),
            Self::Hollow => step(5.0, 0.0, f64::from(MAX_HOLLOW) * 100.0),
            Self::TwistBegin | Self::TwistEnd => step(twist_increment, -twist, twist),
            Self::ScaleX => step(0.05, scale_min, scale_max_x),
            Self::ScaleY => step(0.05, scale_min, scale_max_y),
            Self::ShearX | Self::ShearY => step(0.05, -0.5, 0.5),
            Self::AdvBegin => step(0.02, 0.0, 0.98),
            Self::AdvEnd => step(0.02, 0.02, 1.0),
            Self::TaperX | Self::TaperY | Self::RadiusOffset => step(0.05, -1.0, 1.0),
            Self::Revolutions => step(0.1, 1.0, 4.0),
            Self::Skew => step(0.05, -0.95, 0.95),
            Self::FlexSoftness => step(1.0, 0.0, 3.0),
            Self::FlexGravity => step(0.5, -10.0, 10.0),
            Self::FlexFriction | Self::FlexWind | Self::FlexTension => step(0.5, 0.0, 10.0),
            Self::FlexForceX | Self::FlexForceY | Self::FlexForceZ => step(0.01, -10.0, 10.0),
            Self::LightIntensity => step(0.1, 0.0, 1.0),
            Self::LightRadius => step(0.1, 0.0, f64::from(MAX_LIGHT_RADIUS)),
            Self::LightFalloff => step(0.25, 0.0, 2.0),
            Self::SpotFov => step(0.1, 0.0, 3.0),
            Self::SpotFocus => step(0.5, -20.0, 20.0),
            Self::SpotAmbiance => step(0.05, 0.0, 1.0),
            Self::ProbeAmbiance => step(0.05, 0.0, f64::from(PROBE_MAX_AMBIANCE)),
            Self::ProbeNearClip => step(0.05, 0.0, f64::from(PROBE_MAX_NEAR_CLIP)),
            Self::PhysicsGravity => step(
                1.0,
                f64::from(PHYSICS_GRAVITY_RANGE.0),
                f64::from(PHYSICS_GRAVITY_RANGE.1),
            ),
            Self::PhysicsFriction => step(
                0.1,
                f64::from(PHYSICS_FRICTION_RANGE.0),
                f64::from(PHYSICS_FRICTION_RANGE.1),
            ),
            Self::PhysicsDensity => step(
                0.1,
                f64::from(PHYSICS_DENSITY_RANGE.0),
                f64::from(PHYSICS_DENSITY_RANGE.1),
            ),
            Self::PhysicsRestitution => step(
                0.01,
                f64::from(PHYSICS_RESTITUTION_RANGE.0),
                f64::from(PHYSICS_RESTITUTION_RANGE.1),
            ),
        }
    }

    /// The range this physics field's value is clamped to before it is sent,
    /// or [`None`] for a field outside the physics block.
    const fn physics_range(self) -> Option<(f32, f32)> {
        match self {
            Self::PhysicsGravity => Some(PHYSICS_GRAVITY_RANGE),
            Self::PhysicsFriction => Some(PHYSICS_FRICTION_RANGE),
            Self::PhysicsDensity => Some(PHYSICS_DENSITY_RANGE),
            Self::PhysicsRestitution => Some(PHYSICS_RESTITUTION_RANGE),
            _other => None,
        }
    }

    /// The gate guarding this field.
    const fn gate(self) -> ParamGate {
        match self.family() {
            CommitFamily::Name | CommitFamily::Description => ParamGate::Record,
            CommitFamily::Shape => ParamGate::ShapeEditable,
            CommitFamily::Flexi => ParamGate::FlexiFields,
            CommitFamily::Light => ParamGate::LightFields,
            CommitFamily::Spot => ParamGate::SpotFields,
            CommitFamily::Probe => ParamGate::ProbeShapeFields,
            CommitFamily::Physics => ParamGate::PhysicsFields,
        }
    }
}

/// Which build-floater toggle a toggle row flips (distinct from the tool
/// toggles in [`crate::edit_tool`] — these commit wire edits).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum ParamToggle {
    /// The `UsePhysics` flag.
    Physical,
    /// The `IsTemporary` flag.
    Temporary,
    /// The `IsPhantom` flag.
    Phantom,
    /// The flexible-path feature.
    Flexi,
    /// The light feature.
    Light,
    /// The animated-mesh flag (the linkset root's `ExtendedMesh` block).
    AnimatedMesh,
    /// The reflection-probe feature.
    ReflectionProbe,
    /// The probe's Dynamic flag — the control shown while mirrors are off.
    ProbeDynamic,
    /// Next owner can modify (`ObjectPermissions`, next-owner mask).
    NextModify,
    /// Next owner can copy.
    NextCopy,
    /// Next owner can transfer.
    NextTransfer,
    /// Share with group (the group mask's modify + move + copy bits, the
    /// reference's `onCommitGroupShare`).
    ShareGroup,
    /// Anyone can move (the everyone mask's move bit).
    AnyoneMove,
    /// Anyone can copy (the everyone mask's copy bit).
    AnyoneCopy,
}

/// Which cycle button this is (the combo stand-ins).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum ParamCycle {
    /// The prim base type.
    PrimType,
    /// The hollow shape.
    HoleType,
    /// The physical material.
    Material,
}

/// Marks a [`ParamCycle`] button's value text.
#[derive(Component, Debug, Clone, Copy)]
struct ParamCycleValue(ParamCycle);

/// Which combo box this is (the reflection probe's two).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum ParamCombo {
    /// The probe's influence volume ([`ProbeVolume`]).
    ProbeVolume,
    /// The probe's update type ([`ProbeUpdate`]), shown while mirrors are on.
    ProbeUpdate,
}

impl ParamCombo {
    /// The combo's entries' Fluent keys, in order.
    fn label_keys(self) -> Vec<String> {
        match self {
            Self::ProbeVolume => ProbeVolume::ALL
                .iter()
                .map(|volume| volume.label_key().to_owned())
                .collect(),
            Self::ProbeUpdate => ProbeUpdate::ALL
                .iter()
                .map(|update| update.label_key().to_owned())
                .collect(),
        }
    }

    /// The combo's element id.
    const fn element(self) -> &'static str {
        match self {
            Self::ProbeVolume => "build-probe-volume",
            Self::ProbeUpdate => "build-probe-update",
        }
    }

    /// The entry a probe's flags select.
    fn active(self, flags: ReflectionProbeFlags) -> usize {
        match self {
            Self::ProbeVolume => {
                let volume = ProbeVolume::of(flags);
                ProbeVolume::ALL
                    .iter()
                    .position(|entry| *entry == volume)
                    .unwrap_or(0)
            }
            Self::ProbeUpdate => {
                let update = ProbeUpdate::of(flags);
                ProbeUpdate::ALL
                    .iter()
                    .position(|entry| *entry == update)
                    .unwrap_or(0)
            }
        }
    }

    /// The probe edit picking entry `index` makes, or `None` past the end.
    fn change(self, index: usize) -> Option<ProbeChange> {
        match self {
            Self::ProbeVolume => ProbeVolume::ALL
                .get(index)
                .copied()
                .map(ProbeChange::Volume),
            Self::ProbeUpdate => ProbeUpdate::ALL
                .get(index)
                .copied()
                .map(ProbeChange::Update),
        }
    }

    /// The gate guarding the combo: the volume type is the mirror's to fix, so
    /// it greys for a mirror as the reference's does.
    const fn gate(self) -> ParamGate {
        match self {
            Self::ProbeVolume => ParamGate::ProbeShapeFields,
            Self::ProbeUpdate => ParamGate::ProbeFields,
        }
    }
}

/// Which per-type row container this is, for the visibility pass.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum ShapeRow {
    /// The prim-type row (hidden for a non-prim selection only).
    Kind,
    /// The path-cut row.
    Cut,
    /// The hollow + hollow-shape row.
    Hollow,
    /// The twist row.
    Twist,
    /// The taper / hole-size row.
    Scale,
    /// The top-shear row.
    Shear,
    /// The advanced-cut row.
    Advanced,
    /// The torus-family taper-profile row.
    Taper,
    /// The radius offset / revolutions / skew row.
    Circular,
}

/// Which swappable label variant this is (the rows the reference relabels per
/// prim type).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum SwapLabel {
    /// The scale row's box-family / sphere "Taper".
    ScaleTaper,
    /// The scale row's torus-family "Hole Size".
    ScaleHole,
    /// The advanced row's torus-family "Profile Cut".
    AdvProfileCut,
    /// The advanced row's sphere "Dimple".
    AdvDimple,
    /// The advanced row's box-family "Slice".
    AdvSlice,
}

/// The feature sub-sections (always visible; their gates grey the fields out
/// while the feature is off, the reference's cleared-and-disabled look).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum FeatureRows {
    /// The flexible-path parameter rows.
    Flexi,
    /// The light parameter rows.
    Light,
    /// The spotlight projection row.
    Spot,
    /// The reflection-probe parameter rows.
    Probe,
    /// The probe's Dynamic checkbox, shown while realtime mirrors are off.
    ProbeDynamic,
    /// The probe's Update Type row, shown while realtime mirrors are on.
    ProbeUpdate,
    /// The physics shape type and material rows, shown where the region
    /// announces `PhysicsShapeTypes`.
    Physics,
}

impl FeatureRows {
    /// Whether the rows show while realtime mirrors are `mirrors_enabled` and
    /// the region `has_physics_shapes` — the reference swaps the Dynamic
    /// checkbox for the Update Type combo on `RenderMirrors`, and shows the
    /// physics block only where the region's `SimulatorFeatures` list
    /// `PhysicsShapeTypes` (`LLPanelVolume::refresh`); everything else always
    /// shows, greyed by its gate.
    const fn shown(self, mirrors_enabled: bool, has_physics_shapes: bool) -> bool {
        match self {
            Self::ProbeDynamic => !mirrors_enabled,
            Self::ProbeUpdate => mirrors_enabled,
            Self::Physics => has_physics_shapes,
            Self::Flexi | Self::Light | Self::Spot | Self::Probe => true,
        }
    }
}

/// Marks the physics shape type combo box (its entries
/// [`PHYSICS_SHAPE_ENTRIES`]).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
struct PhysicsShapeCombo;

/// The physics shape types the agent's region accepts (`SimulatorFeatures`'
/// `PhysicsShapeTypes`), or [`None`] where it announced none — a region whose
/// build tools show no physics block, as the reference's do.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
struct RegionPhysicsShapes(Option<PhysicsShapeTypes>);

/// Learn the agent's region's accepted physics shape types from each
/// `SimulatorFeatures` it is sent.
fn ingest_region_physics_shapes(
    mut events: MessageReader<SlEvent>,
    mut shapes: ResMut<RegionPhysicsShapes>,
) {
    for event in events.read() {
        if let SlSessionEvent::SimulatorFeatures(features) = &event.0 {
            let next = RegionPhysicsShapes(features.physics_shape_types);
            if *shapes != next {
                *shapes = next;
            }
        }
    }
}

/// What must be true of the selection for an interactive widget to be live.
/// A gated-off widget stays **visible** but greys out and ignores input —
/// the reference viewer's no-selection behaviour (`getState` disables, it
/// does not hide; only the per-type rows hide).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum ParamGate {
    /// Any selected, tracked object (the flag toggles, the material cycle):
    /// what an object update alone says enough about.
    Selection,
    /// A selection whose **record** the simulator has sent — the
    /// `ObjectProperties` a select is answered with (name / description, the
    /// permission toggles). Until it lands these would show a blank name and
    /// unticked permissions as though they were the object's, and a commit
    /// would write them; the reference greys them the same way
    /// (`LLPanelPermissions::refresh` on an invalid selection). Both grids
    /// answer a select of an object within a second, and neither answers one
    /// of an avatar or of a local id the region does not have, so the gate
    /// can stay shut for good — the rest of the floater does not wait on it.
    /// The group's Set… button is not behind it: a picked group is sent
    /// whatever the record says, and reads nothing off it.
    Record,
    /// A selected plain prim whose shape is editable — not a sculpt / mesh
    /// (the shape fields and the type / hollow-shape cycles).
    ShapeEditable,
    /// A selected plain prim, sculpts included (the light toggle).
    Prim,
    /// A selected shape-editable prim on a linear or already-flexible path
    /// (the flexi toggle, the reference's `canBeFlexible`).
    FlexiToggle,
    /// The flexible-path feature enabled (its parameter fields).
    FlexiFields,
    /// The light feature enabled (its parameter fields).
    LightFields,
    /// A spotlight projection present (its parameter fields).
    SpotFields,
    /// One selected volume prim, not a mesh (the reflection-probe toggle,
    /// the reference's `single_volume && !isMesh()`).
    ProbeToggle,
    /// The probe feature on, on one selected prim (the Dynamic checkbox and
    /// the Update Type combo).
    ProbeFields,
    /// The probe feature on and the probe no mirror (the volume type and the
    /// ambiance / near-clip spinners, which a mirror fixes).
    ProbeShapeFields,
    /// One selected linkset, its root the primary, within the animated-object
    /// limits ([`animesh_allowed`]).
    AnimeshToggle,
    /// A selection whose object is set to a group (the Deed button).
    Deed,
    /// A selected volume prim whose physics record the grid has sent (the
    /// physics shape combo and the material spinners): an edit states the
    /// whole record, so there is nothing sound to send before it lands.
    PhysicsFields,
}

/// The gate guarding a toggle row.
const fn toggle_gate(toggle: ParamToggle) -> ParamGate {
    match toggle {
        ParamToggle::Physical | ParamToggle::Temporary | ParamToggle::Phantom => {
            ParamGate::Selection
        }
        ParamToggle::NextModify
        | ParamToggle::NextCopy
        | ParamToggle::NextTransfer
        | ParamToggle::ShareGroup
        | ParamToggle::AnyoneMove
        | ParamToggle::AnyoneCopy => ParamGate::Record,
        ParamToggle::Flexi => ParamGate::FlexiToggle,
        ParamToggle::Light => ParamGate::Prim,
        ParamToggle::AnimatedMesh => ParamGate::AnimeshToggle,
        ParamToggle::ReflectionProbe => ParamGate::ProbeToggle,
        ParamToggle::ProbeDynamic => ParamGate::ProbeFields,
    }
}

/// The gate guarding a cycle button.
const fn cycle_gate(cycle: ParamCycle) -> ParamGate {
    match cycle {
        ParamCycle::PrimType | ParamCycle::HoleType => ParamGate::ShapeEditable,
        ParamCycle::Material => ParamGate::Selection,
    }
}

/// The read-only info lines on the General tab (the reference's
/// `llpanelpermissions` labels).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum InfoText {
    /// The creator's resolved name.
    Creator,
    /// The owner's resolved name (an agent, or a group for a deeded object).
    Owner,
    /// The selected linkset's land impact (`GetObjectCost`).
    LandImpact,
    /// What the agent can do with the object, from the update flags' agent-
    /// relative permission bits.
    YouCan,
    /// The group the object is set to — read-only here, because the **Set…**
    /// button beside it is what changes it (the reference's `llpanelpermissions`
    /// shows the same name-plus-button pair).
    Group,
}

/// A one-shot action button on the parameter tabs.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum ParamAction {
    /// Deed the object to the group it is set to (`ObjectOwner`).
    Deed,
    /// Open the group picker to set (or clear) the object's group.
    SetGroup,
}

/// The skin class greying a gated-off widget's text
/// (`--text-disabled`-driven; see `assets/skins/common.css`).
pub(crate) const DISABLED_CLASS: &str = "sk-build-disabled";

/// What a cycle button shows when there is nothing to show a value for.
const NO_VALUE: &str = "—";

// ---------------------------------------------------------------------------
// Spawn.
// ---------------------------------------------------------------------------

/// The tab indices the parameter widgets start at (the shell's transform
/// fields end at 29).
const PARAM_TAB_INDEX: i32 = 30;

/// Spawn a parameter text field with its marker.
fn spawn_param_field(
    commands: &mut Commands,
    parent: Entity,
    field: ParamField,
    element: &'static str,
    width_glyphs: f32,
    tab_index: &mut i32,
    font_size: f32,
) -> Entity {
    let index = *tab_index;
    *tab_index = tab_index.saturating_add(1);
    let input = TextInputSpec {
        font_size,
        width_glyphs,
        tab_index: index,
        max_characters: match field {
            ParamField::Name => Some(MAX_NAME_CHARS),
            ParamField::Description => Some(MAX_DESCRIPTION_CHARS),
            _numeric => None,
        },
        ..TextInputSpec::new(element, field.input_kind())
    };
    // A reference spinner is one here too; the sync re-ranges it per prim
    // type ([`show_param_snapshot`]).
    let entity = match field.spin_step(None) {
        Some(step) => spawn_spinner(commands, parent, &SpinnerSpec { input, step }).field,
        None => spawn_text_input(commands, parent, &input),
    };
    commands
        .entity(entity)
        .insert((field, field.gate(), ShownText::default()));
    // One of a row's fields: named by the caption and its part.
    if let Some(part) = name_part(element) {
        commands.entity(entity).insert(part);
    }
    entity
}

/// Spawn a labelled **toggle section**: the label on its own line above a
/// non-wrapping row the caller's toggles go into. Used where a wrapping
/// label + toggles row would overlap its second line (the ui-text measure
/// quirk).
fn spawn_toggle_section(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    font_size: f32,
) -> Entity {
    let section = commands
        .spawn((
            Node {
                ..column(Val::Px(2.0))
            },
            ChildOf(parent),
        ))
        .id();
    spawn_row_label(commands, section, label_key, font_size);
    commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                ..row(Val::Px(10.0))
            },
            ChildOf(section),
        ))
        .id()
}

/// Spawn a labelled row container under `parent` and return it.
pub(crate) fn spawn_param_row(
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
    // The caption names a control in the row that names nothing itself.
    commands.entity(row_entity).insert(LabelledBy(label));
    row_entity
}

/// Spawn one wire-committing toggle row — the shared checkbox widget.
///
/// The gate rides on the checkbox itself, so the pass that refuses a control
/// reaches box and caption alike through `.sk-checkbox:disabled`: no class is
/// added to a text node here, and there is no glyph to grey.
fn spawn_param_toggle(
    commands: &mut Commands,
    parent: Entity,
    toggle: ParamToggle,
    label_key: &'static str,
    tab_index: &mut i32,
    font_size: f32,
) {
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
        .insert((toggle, toggle_gate(toggle)))
        .observe(handle_toggle_press);
}

/// Spawn one cycle button (the combo stand-in): a bordered button whose value
/// text the sync pass rewrites.
fn spawn_param_cycle(
    commands: &mut Commands,
    parent: Entity,
    cycle: ParamCycle,
    tab_index: &mut i32,
    font_size: f32,
) {
    let spawned = ui_spawn::spawn_button(
        commands,
        parent,
        // The value text is the caption, rewritten by the sync pass.
        ButtonSpec::bordered(
            UiLabel::literal(String::new()),
            format!("build-params:cycle:{cycle:?}"),
        )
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
    );
    commands
        .entity(spawned.button)
        .insert((cycle, cycle_gate(cycle)))
        .observe(handle_cycle_press);
    commands
        .entity(spawned.label)
        .insert(ParamCycleValue(cycle));
}

/// Spawn one probe combo box, its entries the combo's translated labels, tagged
/// with its [`ParamCombo`] and gate so the sync and the change handler map it
/// back.
fn spawn_param_combo(
    commands: &mut Commands,
    parent: Entity,
    combo: ParamCombo,
    tab_index: &mut i32,
    font_size: f32,
) {
    let index = *tab_index;
    *tab_index = tab_index.saturating_add(1);
    let labels = combo.label_keys();
    let anchor = spawn_combo(
        commands,
        parent,
        &ComboSpec {
            element: combo.element(),
            labels: &labels,
            active: 0,
            tab_index: index,
            font_size,
            translate_labels: true,
        },
    );
    commands.entity(anchor).insert((combo, combo.gate()));
}

/// Spawn one action button (a bordered button with a translated label).
fn spawn_action_button(
    commands: &mut Commands,
    parent: Entity,
    action: ParamAction,
    label_key: &'static str,
    tab_index: &mut i32,
    font_size: f32,
) {
    let index = *tab_index;
    *tab_index = tab_index.saturating_add(1);
    let button = ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(
            UiLabel::key(label_key),
            format!("build-params:action:{label_key}"),
        )
        .kind(ButtonKind::Headless)
        .tab_index(index)
        .padding(10.0, 2.0)
        .colors(
            Color::srgba(0.18, 0.18, 0.2, 1.0),
            Color::srgba(0.4, 0.4, 0.45, 1.0),
        )
        .label_color(Color::WHITE)
        .font_size(font_size)
        .label_class(VALUE_CLASS),
    )
    .button;
    commands
        .entity(button)
        .insert((
            action,
            match action {
                ParamAction::Deed => ParamGate::Deed,
                ParamAction::SetGroup => ParamGate::Selection,
            },
        ))
        .observe(handle_action_press);
}

/// Spawn one read-only info row: a translated label plus the value text the
/// sync pass rewrites.
fn spawn_info_row(
    commands: &mut Commands,
    parent: Entity,
    info: InfoText,
    label_key: &'static str,
    font_size: f32,
) {
    let info_row = spawn_param_row(commands, parent, label_key, font_size);
    spawn_info_value(commands, info_row, info, font_size);
}

/// Spawn just the value text of an info line, into a row a caller already
/// built — the group row, which puts its **Set…** and Deed buttons beside the
/// name rather than on a line of its own.
fn spawn_info_value(commands: &mut Commands, parent: Entity, info: InfoText, font_size: f32) {
    commands.spawn((
        Text::default(),
        UiFont::Sans.at(font_size),
        // The colour `.sk-build-value` paints — see [`VALUE_CLASS`].
        TextColor(SkinPalette::FALLBACK.text_primary),
        ClassList::new_with_classes([VALUE_CLASS]),
        info,
        ChildOf(parent),
    ));
}

/// Spawn a swappable row label (one of the per-type variants), wrapped in its
/// own show/hide container.
fn spawn_swap_label(
    commands: &mut Commands,
    parent: Entity,
    variant: SwapLabel,
    label_key: &'static str,
    shown: bool,
    font_size: f32,
) {
    let holder = commands
        .spawn((
            Node {
                min_width: Val::Px(64.0),
                ..Default::default()
            },
            UiPanelShown(shown),
            variant,
            ChildOf(parent),
        ))
        .id();
    let caption = commands
        .spawn((
            Text::default(),
            Translated::new(label_key),
            UiFont::Sans.at(font_size),
            TextColor(Color::srgba(0.85, 0.85, 0.85, 1.0)),
            ClassList::new_with_classes([LABEL_CLASS]),
            ChildOf(holder),
        ))
        .id();
    if let Some(spoken) = spoken_label(label_key) {
        commands.entity(caption).insert(spoken);
    }
}

/// Spawn the General-, Object- and Features-tab parameter editors into the
/// pages the Build Tools floater publishes ([`BuildTabPages`]), once they
/// appear.
pub(crate) fn spawn_param_tabs(mut commands: Commands, pages: Option<Res<BuildTabPages>>) {
    let Some(pages) = pages else {
        return;
    };
    spawn_param_tabs_into(&mut commands, &pages, TOOL_FONT_SIZE);
}

/// Spawn the General-tab editors (name, description, the info lines, the group
/// row and the permission toggles), the Object-tab editors below the shell's
/// transform rows and the Features-tab editors into `pages`, at `font_size`.
/// Shared by the live floater and its gallery specimen.
pub(crate) fn spawn_param_tabs_into(
    commands: &mut Commands,
    pages: &BuildTabPages,
    font_size: f32,
) {
    let mut tab_index = PARAM_TAB_INDEX;

    // ---- General tab ------------------------------------------------------
    // Name / description sit on the reference's General tab
    // (`llpanelpermissions`), above the permissions and, last, the click
    // action, sale and search controls of `crate::edit_commerce`.
    let general = pages.general;

    let name_row = spawn_param_row(commands, general, "build-object-name-label", font_size);
    spawn_param_field(
        commands,
        name_row,
        ParamField::Name,
        "build-name",
        18.0,
        &mut tab_index,
        font_size,
    );
    let desc_row = spawn_param_row(commands, general, "build-object-desc-label", font_size);
    spawn_param_field(
        commands,
        desc_row,
        ParamField::Description,
        "build-desc",
        18.0,
        &mut tab_index,
        font_size,
    );

    // The read-only info lines (creator / owner / what the agent may do).
    for (info, key) in [
        (InfoText::Creator, "build-info-creator"),
        (InfoText::Owner, "build-info-owner"),
        (InfoText::LandImpact, "build-info-land-impact"),
        (InfoText::YouCan, "build-info-you-can"),
    ] {
        spawn_info_row(commands, general, info, key, font_size);
    }

    // The group row: the group's name, the Set… button that opens the picker,
    // and Deed — the reference's `llpanelpermissions` group line.
    let group_row = spawn_param_row(commands, general, "build-group-label", font_size);
    spawn_info_value(commands, group_row, InfoText::Group, font_size);
    spawn_action_button(
        commands,
        group_row,
        ParamAction::SetGroup,
        "build-set-group",
        &mut tab_index,
        font_size,
    );
    spawn_action_button(
        commands,
        group_row,
        ParamAction::Deed,
        "build-deed",
        &mut tab_index,
        font_size,
    );
    spawn_param_toggle(
        commands,
        general,
        ParamToggle::ShareGroup,
        "build-share-group",
        &mut tab_index,
        font_size,
    );

    // Next owner can: modify / copy / transfer. The label sits on its own
    // line above a **non-wrapping** toggle row: a label + toggles row that
    // wraps mid-row overlaps its second line (the ui-text measure quirk), so
    // these sections avoid wrapping altogether — the toggles alone fit the
    // floater's minimum width.
    let next_owner_row =
        spawn_toggle_section(commands, general, "build-next-owner-label", font_size);
    for (toggle, key) in [
        (ParamToggle::NextModify, "build-perm-modify"),
        (ParamToggle::NextCopy, "build-perm-copy"),
        (ParamToggle::NextTransfer, "build-perm-transfer"),
    ] {
        spawn_param_toggle(
            commands,
            next_owner_row,
            toggle,
            key,
            &mut tab_index,
            font_size,
        );
    }

    // Anyone can: move / copy.
    let anyone_row = spawn_toggle_section(commands, general, "build-anyone-label", font_size);
    for (toggle, key) in [
        (ParamToggle::AnyoneMove, "build-perm-move"),
        (ParamToggle::AnyoneCopy, "build-perm-copy"),
    ] {
        spawn_param_toggle(commands, anyone_row, toggle, key, &mut tab_index, font_size);
    }

    // Click to:, For Sale and Show in search.
    crate::edit_commerce::spawn_general_commerce(commands, general, &mut tab_index, font_size);

    // ---- Object tab -------------------------------------------------------
    let object = pages.object;

    // The flag toggles, one wrapping row.
    let flags_row = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                flex_wrap: FlexWrap::Wrap,
                row_gap: Val::Px(4.0),
                ..row(Val::Px(10.0))
            },
            ChildOf(object),
        ))
        .id();
    for (toggle, key) in [
        (ParamToggle::Physical, "build-flag-physical"),
        (ParamToggle::Temporary, "build-flag-temporary"),
        (ParamToggle::Phantom, "build-flag-phantom"),
    ] {
        spawn_param_toggle(commands, flags_row, toggle, key, &mut tab_index, font_size);
    }
    crate::edit_commerce::spawn_object_lock(commands, flags_row, &mut tab_index, font_size);

    // The prim-type row.
    let kind_row = spawn_param_row(commands, object, "build-type-label", font_size);
    commands
        .entity(kind_row)
        .insert((ShapeRow::Kind, UiPanelShown(true)));
    spawn_param_cycle(
        commands,
        kind_row,
        ParamCycle::PrimType,
        &mut tab_index,
        font_size,
    );

    // The shape rows.
    let cut_row = spawn_param_row(commands, object, "build-cut-label", font_size);
    commands
        .entity(cut_row)
        .insert((ShapeRow::Cut, UiPanelShown(true)));
    spawn_param_field(
        commands,
        cut_row,
        ParamField::CutBegin,
        "build-cut-begin",
        7.0,
        &mut tab_index,
        font_size,
    );
    spawn_param_field(
        commands,
        cut_row,
        ParamField::CutEnd,
        "build-cut-end",
        7.0,
        &mut tab_index,
        font_size,
    );

    let hollow_row = spawn_param_row(commands, object, "build-hollow-label", font_size);
    commands
        .entity(hollow_row)
        .insert((ShapeRow::Hollow, UiPanelShown(true)));
    spawn_param_field(
        commands,
        hollow_row,
        ParamField::Hollow,
        "build-hollow",
        6.0,
        &mut tab_index,
        font_size,
    );
    spawn_param_cycle(
        commands,
        hollow_row,
        ParamCycle::HoleType,
        &mut tab_index,
        font_size,
    );

    let twist_row = spawn_param_row(commands, object, "build-twist-label", font_size);
    commands
        .entity(twist_row)
        .insert((ShapeRow::Twist, UiPanelShown(true)));
    spawn_param_field(
        commands,
        twist_row,
        ParamField::TwistBegin,
        "build-twist-begin",
        6.0,
        &mut tab_index,
        font_size,
    );
    spawn_param_field(
        commands,
        twist_row,
        ParamField::TwistEnd,
        "build-twist-end",
        6.0,
        &mut tab_index,
        font_size,
    );

    // The taper / hole-size row carries both swappable labels.
    let scale_row = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                flex_wrap: FlexWrap::Wrap,
                row_gap: Val::Px(4.0),
                ..row(Val::Px(4.0))
            },
            ShapeRow::Scale,
            UiPanelShown(true),
            ChildOf(object),
        ))
        .id();
    // Its fields are called what the shown one of its captions says.
    commands.entity(scale_row).insert(LabelledBy(scale_row));
    spawn_swap_label(
        commands,
        scale_row,
        SwapLabel::ScaleTaper,
        "build-taper-label",
        true,
        font_size,
    );
    spawn_swap_label(
        commands,
        scale_row,
        SwapLabel::ScaleHole,
        "build-hole-size-label",
        false,
        font_size,
    );
    spawn_param_field(
        commands,
        scale_row,
        ParamField::ScaleX,
        "build-scale-x",
        7.0,
        &mut tab_index,
        font_size,
    );
    spawn_param_field(
        commands,
        scale_row,
        ParamField::ScaleY,
        "build-scale-y",
        7.0,
        &mut tab_index,
        font_size,
    );

    let shear_row = spawn_param_row(commands, object, "build-shear-label", font_size);
    commands
        .entity(shear_row)
        .insert((ShapeRow::Shear, UiPanelShown(true)));
    spawn_param_field(
        commands,
        shear_row,
        ParamField::ShearX,
        "build-shear-x",
        7.0,
        &mut tab_index,
        font_size,
    );
    spawn_param_field(
        commands,
        shear_row,
        ParamField::ShearY,
        "build-shear-y",
        7.0,
        &mut tab_index,
        font_size,
    );

    // The advanced-cut row carries its three swappable labels.
    let adv_row = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                flex_wrap: FlexWrap::Wrap,
                row_gap: Val::Px(4.0),
                ..row(Val::Px(4.0))
            },
            ShapeRow::Advanced,
            UiPanelShown(true),
            ChildOf(object),
        ))
        .id();
    // Its fields are called what the shown one of its captions says.
    commands.entity(adv_row).insert(LabelledBy(adv_row));
    spawn_swap_label(
        commands,
        adv_row,
        SwapLabel::AdvProfileCut,
        "build-adv-profile-cut-label",
        false,
        font_size,
    );
    spawn_swap_label(
        commands,
        adv_row,
        SwapLabel::AdvDimple,
        "build-adv-dimple-label",
        false,
        font_size,
    );
    spawn_swap_label(
        commands,
        adv_row,
        SwapLabel::AdvSlice,
        "build-adv-slice-label",
        true,
        font_size,
    );
    spawn_param_field(
        commands,
        adv_row,
        ParamField::AdvBegin,
        "build-adv-begin",
        7.0,
        &mut tab_index,
        font_size,
    );
    spawn_param_field(
        commands,
        adv_row,
        ParamField::AdvEnd,
        "build-adv-end",
        7.0,
        &mut tab_index,
        font_size,
    );

    let taper_row = spawn_param_row(commands, object, "build-taper2-label", font_size);
    commands
        .entity(taper_row)
        .insert((ShapeRow::Taper, UiPanelShown(true)));
    spawn_param_field(
        commands,
        taper_row,
        ParamField::TaperX,
        "build-taper-x",
        7.0,
        &mut tab_index,
        font_size,
    );
    spawn_param_field(
        commands,
        taper_row,
        ParamField::TaperY,
        "build-taper-y",
        7.0,
        &mut tab_index,
        font_size,
    );

    // Radius offset / revolutions / skew, one wrapping row of labelled pairs.
    let circular_row = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                flex_wrap: FlexWrap::Wrap,
                row_gap: Val::Px(4.0),
                ..row(Val::Px(8.0))
            },
            ShapeRow::Circular,
            UiPanelShown(true),
            ChildOf(object),
        ))
        .id();
    for (field, key, element) in [
        (
            ParamField::RadiusOffset,
            "build-radius-offset-label",
            "build-radius-offset",
        ),
        (
            ParamField::Revolutions,
            "build-revolutions-label",
            "build-revolutions",
        ),
        (ParamField::Skew, "build-skew-label", "build-skew"),
    ] {
        let pair = commands
            .spawn((
                Node {
                    align_items: AlignItems::Center,
                    ..row(Val::Px(4.0))
                },
                ChildOf(circular_row),
            ))
            .id();
        let label = spawn_row_label(commands, pair, key, font_size);
        commands.entity(pair).insert(LabelledBy(label));
        spawn_param_field(
            commands,
            pair,
            field,
            element,
            6.0,
            &mut tab_index,
            font_size,
        );
    }

    // ---- Features tab ------------------------------------------------------
    let features = pages.features;

    let material_row = spawn_param_row(commands, features, "build-material-label", font_size);
    spawn_param_cycle(
        commands,
        material_row,
        ParamCycle::Material,
        &mut tab_index,
        font_size,
    );
    spawn_physics_rows(commands, features, &mut tab_index, font_size);

    // The reference puts the linkset-wide flag first, above the per-prim
    // features.
    spawn_param_toggle(
        commands,
        features,
        ParamToggle::AnimatedMesh,
        "build-feature-animesh",
        &mut tab_index,
        font_size,
    );

    spawn_param_toggle(
        commands,
        features,
        ParamToggle::Flexi,
        "build-feature-flexi",
        &mut tab_index,
        font_size,
    );
    let flexi_rows = commands
        .spawn((
            Node {
                padding: UiRect::left(Val::Px(14.0)),
                ..column(Val::Px(4.0))
            },
            FeatureRows::Flexi,
            UiPanelShown(true),
            ChildOf(features),
        ))
        .id();
    for (field, key, element) in [
        (
            ParamField::FlexSoftness,
            "build-flex-softness-label",
            "build-flex-softness",
        ),
        (
            ParamField::FlexGravity,
            "build-flex-gravity-label",
            "build-flex-gravity",
        ),
        (
            ParamField::FlexFriction,
            "build-flex-friction-label",
            "build-flex-friction",
        ),
        (
            ParamField::FlexWind,
            "build-flex-wind-label",
            "build-flex-wind",
        ),
        (
            ParamField::FlexTension,
            "build-flex-tension-label",
            "build-flex-tension",
        ),
    ] {
        let field_row = spawn_param_row(commands, flexi_rows, key, font_size);
        spawn_param_field(
            commands,
            field_row,
            field,
            element,
            6.0,
            &mut tab_index,
            font_size,
        );
    }
    let force_row = spawn_param_row(commands, flexi_rows, "build-flex-force-label", font_size);
    for (field, element) in [
        (ParamField::FlexForceX, "build-flex-force-x"),
        (ParamField::FlexForceY, "build-flex-force-y"),
        (ParamField::FlexForceZ, "build-flex-force-z"),
    ] {
        spawn_param_field(
            commands,
            force_row,
            field,
            element,
            6.0,
            &mut tab_index,
            font_size,
        );
    }

    spawn_param_toggle(
        commands,
        features,
        ParamToggle::Light,
        "build-feature-light",
        &mut tab_index,
        font_size,
    );
    let light_rows = commands
        .spawn((
            Node {
                padding: UiRect::left(Val::Px(14.0)),
                ..column(Val::Px(4.0))
            },
            FeatureRows::Light,
            UiPanelShown(true),
            ChildOf(features),
        ))
        .id();
    let color_row = spawn_param_row(commands, light_rows, "build-light-color-label", font_size);
    for (field, element) in [
        (ParamField::LightRed, "build-light-red"),
        (ParamField::LightGreen, "build-light-green"),
        (ParamField::LightBlue, "build-light-blue"),
    ] {
        spawn_param_field(
            commands,
            color_row,
            field,
            element,
            5.0,
            &mut tab_index,
            font_size,
        );
    }
    for (field, key, element) in [
        (
            ParamField::LightIntensity,
            "build-light-intensity-label",
            "build-light-intensity",
        ),
        (
            ParamField::LightRadius,
            "build-light-radius-label",
            "build-light-radius",
        ),
        (
            ParamField::LightFalloff,
            "build-light-falloff-label",
            "build-light-falloff",
        ),
    ] {
        let field_row = spawn_param_row(commands, light_rows, key, font_size);
        spawn_param_field(
            commands,
            field_row,
            field,
            element,
            6.0,
            &mut tab_index,
            font_size,
        );
    }
    let spot_row = spawn_param_row(commands, light_rows, "build-spot-label", font_size);
    commands
        .entity(spot_row)
        .insert((FeatureRows::Spot, UiPanelShown(true)));
    for (field, element) in [
        (ParamField::SpotFov, "build-spot-fov"),
        (ParamField::SpotFocus, "build-spot-focus"),
        (ParamField::SpotAmbiance, "build-spot-ambiance"),
    ] {
        spawn_param_field(
            commands,
            spot_row,
            field,
            element,
            6.0,
            &mut tab_index,
            font_size,
        );
    }

    spawn_probe_rows(commands, features, &mut tab_index, font_size);
}

/// Spawn the Features tab's physics block under `features`: the physics shape
/// type combo and the gravity, friction, density and restitution spinners
/// (`floater_tools.xml`'s "Physics Shape Type Combo Ctrl" and "Physics
/// Gravity" … "Physics Restitution"), in one container the sync hides on a
/// region that announces no `PhysicsShapeTypes`.
fn spawn_physics_rows(
    commands: &mut Commands,
    features: Entity,
    tab_index: &mut i32,
    font_size: f32,
) {
    let physics_rows = commands
        .spawn((
            Node {
                ..column(Val::Px(4.0))
            },
            FeatureRows::Physics,
            UiPanelShown(true),
            ChildOf(features),
        ))
        .id();
    let shape_row = spawn_param_row(
        commands,
        physics_rows,
        "build-physics-shape-label",
        font_size,
    );
    let index = *tab_index;
    *tab_index = tab_index.saturating_add(1);
    let labels: Vec<String> = PHYSICS_SHAPE_ENTRIES
        .iter()
        .map(|shape| physics_shape_label_key(*shape).to_owned())
        .collect();
    let anchor = spawn_combo(
        commands,
        shape_row,
        &ComboSpec {
            element: PHYSICS_SHAPE_COMBO,
            labels: &labels,
            active: 1,
            tab_index: index,
            font_size,
            translate_labels: true,
        },
    );
    commands
        .entity(anchor)
        .insert((PhysicsShapeCombo, ParamGate::PhysicsFields));
    for (field, key, element) in [
        (
            ParamField::PhysicsGravity,
            "build-physics-gravity-label",
            "build-physics-gravity",
        ),
        (
            ParamField::PhysicsFriction,
            "build-physics-friction-label",
            "build-physics-friction",
        ),
        (
            ParamField::PhysicsDensity,
            "build-physics-density-label",
            "build-physics-density",
        ),
        (
            ParamField::PhysicsRestitution,
            "build-physics-restitution-label",
            "build-physics-restitution",
        ),
    ] {
        let field_row = spawn_param_row(commands, physics_rows, key, font_size);
        spawn_param_field(
            commands, field_row, field, element, 8.0, tab_index, font_size,
        );
    }
}

/// The Fluent key naming a physics shape type in its combo.
const fn physics_shape_label_key(shape: PhysicsShapeType) -> &'static str {
    match shape {
        PhysicsShapeType::None => "build-physics-shape-none",
        PhysicsShapeType::ConvexHull => "build-physics-shape-convex",
        // The prim's own shape, and a byte no viewer offers, which the
        // simulator falls back to the prim's shape for.
        _prim_or_other => "build-physics-shape-prim",
    }
}

/// Spawn the Features tab's reflection-probe block under `features`: the
/// toggle, then the volume type, the Dynamic checkbox / Update Type combo pair
/// (one shows at a time — see [`FeatureRows::shown`]) and the two spinners.
fn spawn_probe_rows(
    commands: &mut Commands,
    features: Entity,
    tab_index: &mut i32,
    font_size: f32,
) {
    spawn_param_toggle(
        commands,
        features,
        ParamToggle::ReflectionProbe,
        "build-feature-probe",
        tab_index,
        font_size,
    );
    let probe_rows = commands
        .spawn((
            Node {
                padding: UiRect::left(Val::Px(14.0)),
                ..column(Val::Px(4.0))
            },
            FeatureRows::Probe,
            UiPanelShown(true),
            ChildOf(features),
        ))
        .id();
    let volume_row = spawn_param_row(commands, probe_rows, "build-probe-volume-label", font_size);
    spawn_param_combo(
        commands,
        volume_row,
        ParamCombo::ProbeVolume,
        tab_index,
        font_size,
    );
    let dynamic_holder = commands
        .spawn((
            Node::default(),
            FeatureRows::ProbeDynamic,
            UiPanelShown(true),
            ChildOf(probe_rows),
        ))
        .id();
    spawn_param_toggle(
        commands,
        dynamic_holder,
        ParamToggle::ProbeDynamic,
        "build-probe-dynamic",
        tab_index,
        font_size,
    );
    let update_row = spawn_param_row(commands, probe_rows, "build-probe-update-label", font_size);
    commands
        .entity(update_row)
        .insert((FeatureRows::ProbeUpdate, UiPanelShown(true)));
    spawn_param_combo(
        commands,
        update_row,
        ParamCombo::ProbeUpdate,
        tab_index,
        font_size,
    );
    for (field, key, element) in [
        (
            ParamField::ProbeAmbiance,
            "build-probe-ambiance-label",
            "build-probe-ambiance",
        ),
        (
            ParamField::ProbeNearClip,
            "build-probe-near-clip-label",
            "build-probe-near-clip",
        ),
    ] {
        let field_row = spawn_param_row(commands, probe_rows, key, font_size);
        spawn_param_field(
            commands, field_row, field, element, 6.0, tab_index, font_size,
        );
    }
}

// ---------------------------------------------------------------------------
// Reading the selection into display values.
// ---------------------------------------------------------------------------

/// The value a physics field shows for `physics`, or [`None`] for a field
/// outside the physics block.
const fn physics_value(field: ParamField, physics: &ObjectPhysicsData) -> Option<f32> {
    match field {
        ParamField::PhysicsGravity => Some(physics.gravity_multiplier),
        ParamField::PhysicsFriction => Some(physics.friction),
        ParamField::PhysicsDensity => Some(physics.density),
        ParamField::PhysicsRestitution => Some(physics.restitution),
        _other => None,
    }
}

/// `physics` with `field` set to `value`, clamped to the field's range as the
/// reference's spinner clamps it, or [`None`] for a field outside the physics
/// block or a value that is not a number.
fn physics_with(
    physics: ObjectPhysicsData,
    field: ParamField,
    value: f32,
) -> Option<ObjectPhysicsData> {
    let (min, max) = field.physics_range()?;
    if !value.is_finite() {
        return None;
    }
    let value = value.clamp(min, max);
    let mut next = physics;
    match field {
        ParamField::PhysicsGravity => next.gravity_multiplier = value,
        ParamField::PhysicsFriction => next.friction = value,
        ParamField::PhysicsDensity => next.density = value,
        _restitution => next.restitution = value,
    }
    Some(next)
}

/// The physics shape combo's entry for `shape` ([`PHYSICS_SHAPE_ENTRIES`]); a
/// byte no viewer offers shows as Prim, the shape the simulator falls back to.
fn physics_shape_index(shape: PhysicsShapeType) -> usize {
    PHYSICS_SHAPE_ENTRIES
        .iter()
        .position(|entry| *entry == shape)
        .unwrap_or(1)
}

/// Which of the physics shape combo's entries may be picked: those the region
/// accepts (`region`; every one while it has said nothing, the block then
/// being hidden anyway), Prim only when `prim_ok`. A refused entry still
/// shows when it is the prim's current shape.
fn physics_shape_rows(region: Option<PhysicsShapeTypes>, prim_ok: bool) -> Vec<ComboRow> {
    let accepts = region.unwrap_or(PhysicsShapeTypes {
        convex: true,
        none: true,
        prim: true,
    });
    PHYSICS_SHAPE_ENTRIES
        .iter()
        .map(|shape| {
            let offered = match shape {
                PhysicsShapeType::None => accepts.none,
                PhysicsShapeType::ConvexHull => accepts.convex,
                _prim => accepts.prim && prim_ok,
            };
            if offered {
                ComboRow::Selectable
            } else {
                ComboRow::Disabled
            }
        })
        .collect()
}

/// The physics record a prim's material sets, as the reference's
/// `onCommitMaterial` sets it on the object before sending the material: the
/// default gravity and density, and the friction and restitution of
/// `LLMaterialTable`'s basic table for `material`. `shape` is kept.
const fn material_physics(material: Material, shape: PhysicsShapeType) -> ObjectPhysicsData {
    let (friction, restitution) = match material {
        Material::Stone => (0.8, 0.4),
        Material::Metal => (0.3, 0.4),
        Material::Glass | Material::Light => (0.2, 0.7),
        Material::Flesh => (0.9, 0.3),
        Material::Plastic => (0.4, 0.7),
        Material::Rubber => (0.9, 0.9),
        // Wood, and any future variant `Material::from_code` collapses to it.
        _wood => (0.6, 0.5),
    };
    ObjectPhysicsData {
        physics_shape_type: shape,
        density: 1000.0,
        friction,
        restitution,
        gravity_multiplier: 1.0,
    }
}

/// The display value of one shape field for the current dequantized shape
/// under `prim_type`'s conventions (S/T flip, twist scaling, hollow percent,
/// box-family taper inversion).
fn shape_display_value(field: ParamField, shape: &PrimShapeFloat, prim_type: PrimTypeUi) -> f32 {
    let twist_scale = if prim_type.circular_path() {
        TWIST_CIRCULAR_MAX_DEG
    } else {
        TWIST_LINEAR_MAX_DEG
    };
    let cut_is_path = prim_type.cut_edits_path();
    match field {
        ParamField::CutBegin => {
            if cut_is_path {
                shape.path_begin
            } else {
                shape.profile_begin
            }
        }
        ParamField::CutEnd => {
            if cut_is_path {
                shape.path_end
            } else {
                shape.profile_end
            }
        }
        ParamField::AdvBegin => {
            if cut_is_path {
                shape.profile_begin
            } else {
                shape.path_begin
            }
        }
        ParamField::AdvEnd => {
            if cut_is_path {
                shape.profile_end
            } else {
                shape.path_end
            }
        }
        ParamField::Hollow => shape.hollow * 100.0,
        ParamField::TwistBegin => shape.twist_begin * twist_scale,
        ParamField::TwistEnd => shape.twist_end * twist_scale,
        ParamField::ScaleX => {
            if prim_type.taper_displays_inverted() {
                1.0 - shape.path_scale_x
            } else {
                shape.path_scale_x
            }
        }
        ParamField::ScaleY => {
            if prim_type.taper_displays_inverted() {
                1.0 - shape.path_scale_y
            } else {
                shape.path_scale_y
            }
        }
        ParamField::ShearX => shape.path_shear_x,
        ParamField::ShearY => shape.path_shear_y,
        ParamField::TaperX => shape.taper_x,
        ParamField::TaperY => shape.taper_y,
        ParamField::RadiusOffset => shape.radius_offset,
        ParamField::Revolutions => shape.revolutions,
        ParamField::Skew => shape.skew,
        _not_shape => 0.0,
    }
}

/// The display value of one Features-tab numeric field from the object's
/// extra params.
fn feature_display_value(field: ParamField, extra: &ObjectExtraParams) -> f32 {
    match field {
        ParamField::FlexSoftness => extra
            .flexible
            .as_ref()
            .map_or(0.0, |flexi| f32::from(flexi.softness)),
        ParamField::FlexGravity => extra.flexible.as_ref().map_or(0.0, |flexi| flexi.gravity),
        ParamField::FlexFriction => extra
            .flexible
            .as_ref()
            .map_or(0.0, |flexi| flexi.air_friction),
        ParamField::FlexWind => extra
            .flexible
            .as_ref()
            .map_or(0.0, |flexi| flexi.wind_sensitivity),
        ParamField::FlexTension => extra.flexible.as_ref().map_or(0.0, |flexi| flexi.tension),
        ParamField::FlexForceX => extra
            .flexible
            .as_ref()
            .map_or(0.0, |flexi| flexi.user_force.x),
        ParamField::FlexForceY => extra
            .flexible
            .as_ref()
            .map_or(0.0, |flexi| flexi.user_force.y),
        ParamField::FlexForceZ => extra
            .flexible
            .as_ref()
            .map_or(0.0, |flexi| flexi.user_force.z),
        ParamField::LightRed => extra
            .light
            .map_or(0.0, |light| linear_byte_to_srgb(light.color[0])),
        ParamField::LightGreen => extra
            .light
            .map_or(0.0, |light| linear_byte_to_srgb(light.color[1])),
        ParamField::LightBlue => extra
            .light
            .map_or(0.0, |light| linear_byte_to_srgb(light.color[2])),
        ParamField::LightIntensity => extra
            .light
            .map_or(0.0, |light| f32::from(light.color[3]) / 255.0),
        ParamField::LightRadius => extra.light.map_or(0.0, |light| light.radius),
        ParamField::LightFalloff => extra.light.map_or(0.0, |light| light.falloff),
        ParamField::SpotFov => extra
            .light_image
            .as_ref()
            .map_or(0.0, |image| image.params.x),
        ParamField::SpotFocus => extra
            .light_image
            .as_ref()
            .map_or(0.0, |image| image.params.y),
        ParamField::SpotAmbiance => extra
            .light_image
            .as_ref()
            .map_or(0.0, |image| image.params.z),
        ParamField::ProbeAmbiance => extra.reflection_probe.map_or(0.0, |probe| probe.ambiance),
        ParamField::ProbeNearClip => extra
            .reflection_probe
            .map_or(0.0, |probe| probe.clip_distance),
        _not_feature => 0.0,
    }
}

// ---------------------------------------------------------------------------
// Building the wire messages back from the displayed fields.
// ---------------------------------------------------------------------------

/// The parsed display values of every shape field, as committed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ShapeUiValues {
    /// The "Path Cut" row begin/end.
    pub(crate) cut_begin: f32,
    /// See [`cut_begin`](Self::cut_begin).
    pub(crate) cut_end: f32,
    /// Hollow, as the displayed percentage.
    pub(crate) hollow_percent: f32,
    /// Twist begin/end, in displayed degrees.
    pub(crate) twist_begin_deg: f32,
    /// See [`twist_begin_deg`](Self::twist_begin_deg).
    pub(crate) twist_end_deg: f32,
    /// The taper / hole-size row, as displayed.
    pub(crate) scale_x: f32,
    /// See [`scale_x`](Self::scale_x).
    pub(crate) scale_y: f32,
    /// Top shear.
    pub(crate) shear_x: f32,
    /// See [`shear_x`](Self::shear_x).
    pub(crate) shear_y: f32,
    /// The advanced-cut row begin/end.
    pub(crate) adv_begin: f32,
    /// See [`adv_begin`](Self::adv_begin).
    pub(crate) adv_end: f32,
    /// The taper-profile row.
    pub(crate) taper_x: f32,
    /// See [`taper_x`](Self::taper_x).
    pub(crate) taper_y: f32,
    /// The path radius offset.
    pub(crate) radius_offset: f32,
    /// The path revolutions.
    pub(crate) revolutions: f32,
    /// The path skew.
    pub(crate) skew: f32,
}

/// Clamp a cut pair to the reference's rules: each end in `[0, 1]`, and the
/// begin pulled down so at least [`MIN_CUT_GAP`] survives.
fn clamp_cut_pair(begin: f32, end: f32) -> (f32, f32) {
    let end = end.clamp(MIN_CUT_GAP, 1.0);
    let begin = begin.clamp(0.0, 1.0 - MIN_CUT_GAP).min(end - MIN_CUT_GAP);
    (begin.max(0.0), end)
}

/// Build the full quantized [`PrimShapeParams`] from the displayed shape
/// fields — the reference's `getVolumeParams`: interpret the fields under
/// `prim_type`'s conventions (S/T flip, twist scaling, hollow percent), with
/// the box-family taper inversion keyed off `inversion_type` (the *previously
/// shown* type, the reference's `mSelectedType` gotcha), the hole nibble from
/// `hole`, and the path curve kept flexible when the prim is flexi.
pub(crate) fn shape_from_ui(
    ui: &ShapeUiValues,
    prim_type: PrimTypeUi,
    inversion_type: PrimTypeUi,
    hole: HoleType,
    flexible: bool,
) -> Option<PrimShapeParams> {
    let (profile_curve, path_curve) = prim_type.curves()?;
    let path_curve = if path_curve == PathCurve::Line && flexible {
        PathCurve::Flexible
    } else {
        path_curve
    };

    let twist_scale = if prim_type.circular_path() {
        TWIST_CIRCULAR_MAX_DEG
    } else {
        TWIST_LINEAR_MAX_DEG
    };
    let twist_begin = (ui.twist_begin_deg.clamp(-twist_scale, twist_scale)) / twist_scale;
    let twist_end = (ui.twist_end_deg.clamp(-twist_scale, twist_scale)) / twist_scale;

    // The taper-scale row: undo the box-family display inversion (keyed off
    // the previously shown type), then clamp per the new type.
    let mut scale_x = if inversion_type.taper_displays_inverted() {
        1.0 - ui.scale_x
    } else {
        ui.scale_x
    };
    let mut scale_y = if inversion_type.taper_displays_inverted() {
        1.0 - ui.scale_y
    } else {
        ui.scale_y
    };
    match prim_type {
        PrimTypeUi::Sphere => {
            scale_x = scale_x.clamp(0.0, 1.0);
            scale_y = scale_y.clamp(0.0, 1.0);
        }
        PrimTypeUi::Torus | PrimTypeUi::Tube | PrimTypeUi::Ring => {
            scale_x = scale_x.clamp(MIN_HOLE_SIZE, 1.0);
            scale_y = scale_y.clamp(MIN_HOLE_SIZE, MAX_HOLE_SIZE_Y);
        }
        _box_family => {
            scale_x = scale_x.clamp(0.0, 2.0);
            scale_y = scale_y.clamp(0.0, 2.0);
        }
    }

    let (cut_begin, cut_end) = clamp_cut_pair(ui.cut_begin, ui.cut_end);
    let (adv_begin, adv_end) = clamp_cut_pair(ui.adv_begin, ui.adv_end);
    // The S/T flip: which displayed row carries the path vs the profile cut.
    let (path_pair, profile_pair) = if prim_type.cut_edits_path() {
        ((cut_begin, cut_end), (adv_begin, adv_end))
    } else {
        ((adv_begin, adv_end), (cut_begin, cut_end))
    };

    Some(PrimShapeParams {
        path_curve: path_curve.to_byte(),
        profile_curve: profile_curve.to_byte() | hole.to_byte(),
        path_begin: quantize_cut_begin(path_pair.0),
        path_end: quantize_cut_end(path_pair.1),
        path_scale_x: quantize_path_scale(scale_x),
        path_scale_y: quantize_path_scale(scale_y),
        path_shear_x: quantize_shear(ui.shear_x),
        path_shear_y: quantize_shear(ui.shear_y),
        path_twist: quantize_signed(twist_end),
        path_twist_begin: quantize_signed(twist_begin),
        path_radius_offset: quantize_signed(ui.radius_offset.clamp(-1.0, 1.0)),
        path_taper_x: quantize_signed(ui.taper_x.clamp(-1.0, 1.0)),
        path_taper_y: quantize_signed(ui.taper_y.clamp(-1.0, 1.0)),
        path_revolutions: quantize_revolutions(ui.revolutions),
        path_skew: quantize_signed(ui.skew.clamp(-0.95, 0.95)),
        profile_begin: quantize_cut_begin(profile_pair.0),
        profile_end: quantize_cut_end(profile_pair.1),
        profile_hollow: quantize_hollow(ui.hollow_percent.clamp(0.0, 100.0) / 100.0),
    })
}

/// Build the flexi block from the displayed Features-tab fields.
fn flexi_from_ui(values: &dyn Fn(ParamField) -> Option<f32>) -> Option<FlexibleData> {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "f32 → u8 softness at the field boundary; the value is clamped to [0, 3] first"
    )]
    let softness = values(ParamField::FlexSoftness)?.clamp(0.0, 3.0).round() as u8;
    let scalar = |field: ParamField| -> Option<f32> {
        values(field).map(|value| value.clamp(-MAX_FLEXI_SCALAR, MAX_FLEXI_SCALAR))
    };
    Some(FlexibleData {
        softness,
        tension: scalar(ParamField::FlexTension)?.max(0.0),
        air_friction: scalar(ParamField::FlexFriction)?.max(0.0),
        gravity: scalar(ParamField::FlexGravity)?,
        wind_sensitivity: scalar(ParamField::FlexWind)?.max(0.0),
        user_force: Vector {
            x: scalar(ParamField::FlexForceX)?,
            y: scalar(ParamField::FlexForceY)?,
            z: scalar(ParamField::FlexForceZ)?,
        },
    })
}

/// Build the light block from the displayed Features-tab fields.
fn light_from_ui(
    values: &dyn Fn(ParamField) -> Option<f32>,
    current: LightData,
) -> Option<LightData> {
    Some(LightData {
        color: [
            srgb_to_linear_byte(values(ParamField::LightRed)?),
            srgb_to_linear_byte(values(ParamField::LightGreen)?),
            srgb_to_linear_byte(values(ParamField::LightBlue)?),
            unit_to_byte(values(ParamField::LightIntensity)?),
        ],
        radius: values(ParamField::LightRadius)?.clamp(0.0, MAX_LIGHT_RADIUS),
        cutoff: current.cutoff,
        falloff: values(ParamField::LightFalloff)?.clamp(0.0, MAX_LIGHT_FALLOFF),
    })
}

// ---------------------------------------------------------------------------
// The plugin and its systems.
// ---------------------------------------------------------------------------

/// What the widgets currently display, compared each frame so they rewrite
/// only when the underlying data (or the selection, or the locale) actually
/// changed — a commit's displayed value therefore survives until the
/// simulator's echo lands, instead of flickering back.
#[derive(Resource, Debug, Default)]
struct ShownSnapshot {
    /// The last-displayed state, or `None` when nothing valid is shown yet.
    shown: Option<SnapshotData>,
    /// Whether realtime mirrors were on when it was drawn, which decides
    /// which of the probe's two update controls shows; `None` before the
    /// first draw.
    mirrors_enabled: Option<bool>,
    /// The region's physics shape types when it was drawn, which decide
    /// whether the physics block shows; `None` before the first draw.
    region_physics: Option<RegionPhysicsShapes>,
}

/// See `ShownSnapshot`.
#[derive(Debug, Clone, PartialEq)]
struct SnapshotData {
    /// The primary selection's scoped id.
    scoped: ScopedObjectId,
    /// The object's name, from its properties reply.
    name: String,
    /// The object's description.
    description: String,
    /// The `PrimFlags` bits.
    update_flags: u32,
    /// The **agent-relative** `PrimFlags` bits — the object's own OR-ed with its
    /// linkset root's, which is where the simulator puts the modify / copy /
    /// transfer / move grants. What the "You can:" line reads, so a selected
    /// child prim reports the linkset's permissions rather than nothing.
    agent_flags: u32,
    /// Whether this agent may modify the primary selection — the canonical
    /// [`ObjectState::agent_can_modify`], which folds the object's own
    /// agent-relative flags with its linkset **root's**. Part of the snapshot so
    /// a root whose permission bits change re-gates a selected child prim.
    can_modify: bool,
    /// The material byte.
    material: u8,
    /// The object class byte.
    pcode: u8,
    /// The quantized shape.
    shape: PrimShapeParams,
    /// The complete extra params.
    extra: ObjectExtraParams,
    /// The creator line, as displayed (resolved name or an ellipsis while the
    /// name request is in flight).
    creator_label: String,
    /// The owner line, as displayed.
    owner_label: String,
    /// The group the object is set to, from its properties reply.
    group: Option<GroupKey>,
    /// The group line, as displayed.
    group_label: String,
    /// The five permission masks, once the properties reply landed.
    permissions: Option<Permissions5>,
    /// The selected linkset's land-impact state (`GetObjectCost`): a value once
    /// the reply lands, pending while it is in flight, or unavailable on a grid
    /// without the cap.
    land_impact: crate::object_cost::LandImpact,
    /// Whether the selection is exactly one volume prim — the reference's
    /// `single_volume`, which the reflection-probe controls want.
    single_object: bool,
    /// Whether the Animated Mesh checkbox may be used: one linkset selected,
    /// its root the primary, within the animated-object limits.
    animesh_ok: bool,
    /// The primary's physics record (shape type and material), once the grid
    /// sent one.
    physics: Option<ObjectPhysicsData>,
    /// Whether the physics shape combo may offer Prim.
    prim_shape: PrimShapeOffer,
}

/// Whether the physics shape combo may offer Prim for a selection: for any
/// prim but a mesh, and for a mesh whose header carries a physics shape of its
/// own (`LLPanelVolume::getState`'s `hasPhysicsShape`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrimShapeOffer {
    /// Prim may be picked.
    Offered,
    /// A mesh without a physics shape: Prim is not offered.
    Refused,
}

/// The shape-row visibility query (aliased for clippy's type-complexity cap);
/// the three `UiPanelShown` writers are disjoint by their marker filters.
type ShapeRowQuery<'w, 's> = Query<
    'w,
    's,
    (&'static ShapeRow, &'static mut UiPanelShown),
    (Without<SwapLabel>, Without<FeatureRows>),
>;

/// The swappable-label visibility query. See [`ShapeRowQuery`].
type SwapLabelQuery<'w, 's> = Query<
    'w,
    's,
    (&'static SwapLabel, &'static mut UiPanelShown),
    (Without<ShapeRow>, Without<FeatureRows>),
>;

/// The feature-rows visibility query. See [`ShapeRowQuery`].
type FeatureRowQuery<'w, 's> = Query<
    'w,
    's,
    (&'static FeatureRows, &'static mut UiPanelShown),
    (Without<ShapeRow>, Without<SwapLabel>),
>;

/// The text a parameter field last showed the selection as — written by the
/// sync while the field is not being edited, and by a commit — so a blur
/// commits only an edit: the reference's `LLLineEditor::onFocusLost` compares
/// with `mPrevText`. Re-sending an unchanged name when the focus merely moved
/// would overwrite whatever another editor wrote since.
#[derive(Component, Debug, Default)]
struct ShownText(String);

/// The plugin wiring the parameter tabs into the viewer. Registered by
/// [`crate::edit_tool::EditToolPlugin`]'s startup chain (the pages must exist
/// first).
#[derive(Debug, Clone, Copy, Default)]
pub struct EditParamsPlugin;

impl Plugin for EditParamsPlugin {
    /// Register the snapshot / focus state and the sync + commit systems.
    fn build(&self, app: &mut App) {
        crate::ui_spinner::ensure_spinner_widget(app);
        // The General tab's sale, click action and search controls and the
        // Object tab's lock, which these tabs spawn.
        app.add_plugins(crate::edit_commerce::EditCommercePlugin);
        app.init_resource::<ShownSnapshot>()
            .init_resource::<AnimeshLimits>()
            .init_resource::<PendingProbeConfirm>()
            .init_resource::<RegionPhysicsShapes>()
            .add_message::<ShowNotification>()
            .add_message::<NotificationResponse>()
            .add_message::<ComboChanged>()
            .add_message::<SetComboOptions>()
            // Registered here as well as by the picker's own plugin: the Set…
            // button writes one and `apply_group_picks` reads the other, and a
            // harness that stands up the build floater without the picker
            // would otherwise fail parameter validation on frame one.
            .add_message::<OpenGroupPicker>()
            .add_message::<GroupPicked>()
            // Both systems already bailed on `!EditToolState::active`; the gate
            // hoists that out of the scheduler so they are not run at all outside
            // build mode.
            .add_systems(
                Update,
                (sync_param_widgets, commit_param_fields)
                    .chain()
                    .run_if(crate::edit_tool::edit_tool_active_or_settling),
            )
            // Not under that gate: a pick can land the frame the picker closes,
            // and the build tool settling out from under it must not swallow
            // the answer the person just gave.
            .add_systems(Update, apply_group_picks)
            // Neither under the build gate: the warning's answer can land after
            // the window closed, and the limits are learnt at login.
            .add_systems(
                Update,
                (
                    ingest_animesh_limits,
                    ingest_region_physics_shapes,
                    answer_probe_confirmations,
                    apply_probe_combo_changes,
                    apply_physics_shape_changes,
                ),
            );
    }
}

/// An owned copy of one object's editable wire state, so a commit can read it
/// and then mutate [`ObjectState`] (the local echo) without a borrow conflict.
#[derive(Debug, Clone)]
struct OwnedEditData {
    /// The object class byte.
    pcode: u8,
    /// The quantized shape.
    shape: PrimShapeParams,
    /// The material byte.
    material: u8,
    /// The `PrimFlags` bits.
    update_flags: u32,
    /// The complete extra params.
    extra: ObjectExtraParams,
    /// The size in Second Life metres, as last sent.
    scale: Vec3,
}

/// The owned editable state of `scoped`, or `None` if untracked.
fn owned_edit_data(objects: &ObjectState, scoped: &ScopedObjectId) -> Option<OwnedEditData> {
    objects.edit_data(scoped).map(|data| OwnedEditData {
        pcode: data.pcode,
        shape: data.shape,
        material: data.material,
        update_flags: data.update_flags,
        extra: data.extra.clone(),
        scale: data.scale,
    })
}

/// How the selection counts, for the controls that want a single object or a
/// single linkset: `(single volume prim, single linkset of volume prims)`.
/// With whole-linkset selection each selected node stands for its whole
/// linkset; with Edit Linked Parts for itself.
fn selection_counts(
    selection: &SelectionSet,
    objects: &ObjectState,
    edit_linked: bool,
) -> (bool, bool) {
    let all_prims = selection.iter().all(|node| {
        objects
            .edit_data(&node.scoped)
            .is_some_and(|data| data.pcode == pcode::PRIMITIVE)
    });
    let objects_selected: usize = selection
        .iter()
        .map(|node| {
            if edit_linked {
                1
            } else {
                objects.linkset_prim_count(&node.scoped).max(1)
            }
        })
        .sum();
    let roots: std::collections::HashSet<ScopedObjectId> = selection
        .iter()
        .map(|node| objects.linkset_root_of(&node.scoped).unwrap_or(node.scoped))
        .collect();
    (
        all_prims && objects_selected == 1,
        all_prims && roots.len() == 1,
    )
}

/// The animated-object facts of the linkset rooted at `root`: its summed mesh
/// triangle estimate (a mesh whose header has not landed counts nothing, as
/// the reference's `getEstTrianglesMax` does without cost data), whether it is
/// animated already, and, worn, how many animated attachments its wearer has.
fn animesh_facts(
    objects: &ObjectState,
    meshes: Option<&MeshManager>,
    root: &ScopedObjectId,
) -> AnimeshFacts {
    let est_triangles = objects
        .linkset_members(root)
        .iter()
        .filter_map(|member| {
            let data = objects.edit_data(member)?;
            let SculptOrMeshKey::Mesh(mesh) = data.extra.sculpt?.texture else {
                return None;
            };
            meshes?
                .header(mesh)
                .map(sl_client_bevy::MeshHeader::est_triangles_max)
        })
        .sum();
    let animated = objects.edit_data(root).is_some_and(|data| {
        data.extra
            .extended_mesh
            .is_some_and(|mesh| mesh.flags & ANIMATED_MESH_ENABLED_FLAG != 0)
    });
    AnimeshFacts {
        est_triangles,
        animated,
        worn_animated: objects.animated_attachments_beside(root),
    }
}

/// What a still-outstanding answer displays (the land impact while its cost
/// request is in flight).
const PENDING_NAME: &str = "…";

/// The display line for an agent: the name the viewer shows everywhere else
/// (alias, then display name, then legacy), requesting it — deduplicated — as a
/// side effect so an unresolved creator / owner fills in once the reply lands.
fn agent_label(agent: AgentKey, avatars: &mut AvatarState) -> String {
    avatars.request_name(agent);
    avatars.label_text(agent)
}

/// The display line for a group: its resolved name, else its id — requesting the
/// name (via the shared [`GroupsModel`] cache) as a side effect so a non-member
/// group's name fills in once the reply arrives, exactly like the creator /
/// owner avatar names.
fn group_label(
    group: GroupKey,
    groups: &GroupsModel,
    names: &mut MessageWriter<SlCommand>,
) -> String {
    groups.request_name(group, names);
    groups
        .group_name(group)
        .map_or_else(|| group.uuid().to_string(), str::to_owned)
}

/// Build the current [`SnapshotData`] for the primary selection, or `None`
/// when nothing tracked is selected. Resolving the creator / owner names
/// requests them (deduplicated) as a side effect; the arriving reply changes
/// the snapshot, which rewrites the info lines.
fn build_snapshot(
    facts: &mut ParamFacts,
    edit_linked: bool,
    names: &mut MessageWriter<SlCommand>,
) -> Option<SnapshotData> {
    let ParamFacts {
        selection,
        objects,
        avatars,
        groups,
        costs,
        meshes,
        animesh_limits,
        settings: _,
        physics,
        region_physics: _,
    } = facts;
    let primary = selection.primary()?;
    let data = owned_edit_data(objects, &primary.scoped)?;
    let (single_object, single_root) = selection_counts(selection, objects, edit_linked);
    let animesh_ok = single_root
        && objects.heads_linkset(&primary.scoped)
        && animesh_allowed(
            animesh_facts(objects, meshes.as_deref(), &primary.scoped),
            animesh_limits,
        );
    // The selected linkset's land impact (`GetObjectCost`): the shared model
    // sends the request once for the primary root and shares the reply with the
    // hover tooltip (no duplicate requests).
    let land_impact = costs.resolve(primary.full, names);
    let properties = primary.properties.as_ref();
    let (name, description) = properties.map_or_else(
        || (String::new(), String::new()),
        |properties| (properties.name.clone(), properties.description.clone()),
    );
    let creator_label = properties.map_or_else(String::new, |properties| {
        agent_label(properties.creator_id, avatars)
    });
    let owner_label = properties.map_or_else(String::new, |properties| match properties.owner {
        OwnerKey::Agent(agent) => agent_label(agent, avatars),
        OwnerKey::Group(group) => group_label(group, groups, names),
    });
    let group = properties.and_then(|properties| properties.group);
    let physics_record = physics
        .as_deref()
        .and_then(|physics| physics.get(&primary.full))
        .copied();
    let prim_shape = match data.extra.sculpt.map(|sculpt| sculpt.texture) {
        Some(SculptOrMeshKey::Mesh(mesh))
            if !meshes
                .as_deref()
                .and_then(|meshes| meshes.header(mesh))
                .is_some_and(|header| header.physics_mesh.is_some()) =>
        {
            PrimShapeOffer::Refused
        }
        _not_mesh_or_shaped => PrimShapeOffer::Offered,
    };
    Some(SnapshotData {
        scoped: primary.scoped,
        name,
        description,
        update_flags: data.update_flags,
        agent_flags: objects
            .agent_flags(&primary.scoped)
            .unwrap_or(data.update_flags),
        can_modify: objects.agent_can_modify(&primary.scoped),
        material: data.material,
        pcode: data.pcode,
        shape: data.shape,
        extra: data.extra,
        creator_label,
        owner_label,
        group,
        group_label: group.map_or_else(String::new, |group| group_label(group, groups, names)),
        permissions: properties.map(|properties| properties.permissions),
        land_impact,
        single_object,
        animesh_ok,
        physics: physics_record,
        prim_shape,
    })
}

/// Every toggle checkbox, with the marker its tick follows. See
/// [`ParamWidgets`].
type ToggleQuery<'w, 's> = Query<'w, 's, (Entity, &'static ParamToggle, Has<Checked>)>;

/// A cycle value's text + class query row. See [`ParamWidgets`].
type CycleValueQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static ParamCycleValue,
        &'static mut Text,
        &'static mut ClassList,
    ),
    Without<InfoText>,
>;

/// The physics shape combo's query row, disjoint from the probe combos'. See
/// [`ParamWidgets`].
type PhysicsComboQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut ComboSelection,
        Option<&'static ComboRowStates>,
    ),
    (With<PhysicsShapeCombo>, Without<ParamCombo>),
>;

/// A read-only info line's text query row. See [`ParamWidgets`].
type InfoQuery<'w, 's> =
    Query<'w, 's, (&'static InfoText, &'static mut Text), Without<ParamCycleValue>>;

/// Add or remove the greyed-out skin class on a widget text.
pub(crate) fn set_disabled_class(class_list: &mut Mut<'_, ClassList>, disabled: bool) {
    if disabled {
        if !class_list.contains(DISABLED_CLASS) {
            class_list.add(DISABLED_CLASS);
        }
    } else if class_list.contains(DISABLED_CLASS) {
        class_list.remove(DISABLED_CLASS);
    }
}

/// Whether the snapshot's permission mask picked by `mask_of` contains `bit`
/// (false while no selection / no properties reply yet).
fn perm_bit(
    data: Option<&SnapshotData>,
    mask_of: impl Fn(&Permissions5) -> Permissions,
    bit: Permissions,
) -> bool {
    data.and_then(|data| data.permissions.as_ref())
        .is_some_and(|permissions| mask_of(permissions).contains(bit))
}

/// The widget queries the sync pass rewrites, bundled to stay inside Bevy's
/// system-parameter limit. The three `ClassList` writers are disjoint by
/// their marker filters (each text carries exactly one of the markers).
#[derive(bevy::ecs::system::SystemParam)]
struct ParamWidgets<'w, 's> {
    /// The parameter text fields.
    editors: Query<
        'w,
        's,
        (
            Entity,
            &'static ParamField,
            &'static mut EditableText,
            &'static mut ShownText,
        ),
    >,
    /// The toggle checkboxes, whose tick follows the selection.
    toggles: ToggleQuery<'w, 's>,
    /// The cycle buttons' value texts.
    cycle_values: CycleValueQuery<'w, 's>,
    /// The read-only info lines.
    infos: InfoQuery<'w, 's>,
    /// Every gated interactive widget root.
    gates: Query<'w, 's, (Entity, &'static ParamGate)>,
    /// The gated widgets spawned since the last draw, which have drawn
    /// nothing yet whatever the last snapshot shown was.
    new_gates: Query<'w, 's, (), Added<ParamGate>>,
    /// The per-type shape row containers.
    shape_rows: ShapeRowQuery<'w, 's>,
    /// The swappable row labels.
    swap_labels: SwapLabelQuery<'w, 's>,
    /// The feature sub-sections.
    feature_rows: FeatureRowQuery<'w, 's>,
    /// The probe combos' selections.
    combos: Query<'w, 's, (&'static ParamCombo, &'static mut ComboSelection)>,
    /// The physics shape combo: its selection and the row states it holds.
    physics_combos: PhysicsComboQuery<'w, 's>,
    /// Where the physics shape combo's offered entries are rewritten.
    combo_options: MessageWriter<'w, SetComboOptions>,
    /// The fields' spinners, re-ranged per prim type.
    spinners: Query<'w, 's, (&'static ParamField, &'static mut Spinner)>,
    /// The focused field, which a programmatic rewrite must leave alone.
    focus: Res<'w, InputFocus>,
    /// The font context a programmatic [`EditableText`] rewrite relays through.
    font_cx: ResMut<'w, FontCx>,
    /// The layout context the same rewrite relays through.
    layout_cx: ResMut<'w, LayoutCx>,
}

/// The models a shown snapshot is built from, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct ParamFacts<'w> {
    /// The primary selection the panel mirrors.
    selection: Res<'w, SelectionSet>,
    /// Object properties and permissions.
    objects: Res<'w, ObjectState>,
    /// Avatar names, for the owner / creator lines (a lookup may be requested).
    avatars: ResMut<'w, AvatarState>,
    /// Group names, for the group line.
    groups: Res<'w, GroupsModel>,
    /// The land-impact / render-cost scores shown.
    costs: ResMut<'w, crate::object_cost::ObjectCostModel>,
    /// The mesh headers, for an animated object's triangle estimate.
    meshes: Option<Res<'w, MeshManager>>,
    /// The animated-object caps.
    animesh_limits: Res<'w, AnimeshLimits>,
    /// The settings, for whether realtime mirrors are on.
    settings: Option<Res<'w, ViewerSettings>>,
    /// The objects' physics records, absent where the world view's physics
    /// does not run (the `ui_test` hosts).
    physics: Option<Res<'w, ObjectPhysicsShapes>>,
    /// The physics shape types the agent's region accepts.
    region_physics: Res<'w, RegionPhysicsShapes>,
}

/// Whether realtime mirrors are on (`RenderMirrors`) — off where the settings
/// store is absent, the setting's default.
fn mirrors_enabled(settings: Option<&ViewerSettings>) -> bool {
    settings
        .and_then(|settings| settings.store().get_bool(RENDER_MIRRORS_SETTING).ok())
        .unwrap_or(false)
}

/// How the panel's text is worded, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): a localization or locale
/// change re-runs the sync even when the shown snapshot has not moved.
#[derive(bevy::ecs::system::SystemParam)]
struct ParamText<'w> {
    /// The translator every label goes through.
    translator: Translator<'w>,
    /// The loaded bundles, whose change forces a re-render.
    localization: Res<'w, Localization>,
    /// The active locale, likewise.
    locale: Res<'w, crate::i18n::UiLocale>,
}

/// Mirror the primary selection into every parameter widget: field texts,
/// toggle glyphs, cycle labels, the per-type row visibility, and the
/// gated enabled / greyed-out state. Rewrites only when the `ShownSnapshot`
/// changed (or the localization did), and never touches the focused field.
fn sync_param_widgets(
    state: Res<EditToolState>,
    mut facts: ParamFacts,
    text: ParamText,
    mut snapshot: ResMut<ShownSnapshot>,
    mut widgets: ParamWidgets,
    mut commands: Commands,
    mut names: MessageWriter<SlCommand>,
) {
    if !state.active {
        return;
    }
    let current = build_snapshot(&mut facts, state.edit_linked, &mut names);
    let mirrors = mirrors_enabled(facts.settings.as_deref());
    let region_physics = *facts.region_physics;
    // Widgets just spawned have drawn nothing yet, whatever was last shown:
    // with nothing selected the snapshot is `None` before and after, and the
    // fresh controls would keep their spawned (enabled) state until the first
    // selection.
    if snapshot.shown.as_ref() == current.as_ref()
        && snapshot.mirrors_enabled == Some(mirrors)
        && snapshot.region_physics == Some(region_physics)
        && !text.localization.is_changed()
        && !text.locale.is_changed()
        && widgets.new_gates.is_empty()
    {
        return;
    }
    show_param_snapshot(
        current.as_ref(),
        &ShowContext {
            mirrors,
            region_physics: region_physics.0,
        },
        &text.translator,
        &mut widgets,
        &mut commands,
    );
    snapshot.shown = current;
    snapshot.mirrors_enabled = Some(mirrors);
    snapshot.region_physics = Some(region_physics);
}

/// What, beside the selection's snapshot, decides how the parameter widgets
/// are drawn.
#[derive(Debug, Clone, Copy)]
struct ShowContext {
    /// Whether realtime mirrors are on (which probe update control shows).
    mirrors: bool,
    /// The physics shape types the region accepts, [`None`] hiding the
    /// physics block.
    region_physics: Option<PhysicsShapeTypes>,
}

/// Draw `data` (the primary selection's snapshot, or `None` for nothing
/// selected) into every parameter widget: field texts, toggle ticks, cycle
/// labels, info lines, the per-type row visibility, and the gated enabled /
/// greyed-out state. The drawing half of [`sync_param_widgets`], which the
/// gallery specimen calls with a sample snapshot.
fn show_param_snapshot(
    data: Option<&SnapshotData>,
    context: &ShowContext,
    translator: &Translator<'_>,
    widgets: &mut ParamWidgets<'_, '_>,
    commands: &mut Commands<'_, '_>,
) {
    let ShowContext {
        mirrors,
        region_physics,
    } = *context;
    let has_selection = data.is_some();
    // Every parameter edit (shape, flags, name / description, light, flexi, …)
    // is a **modify**, so the whole Object / Features tab greys when the agent
    // lacks modify permission on the primary — values still show, only editing
    // is disabled. The predicate is the canonical `ObjectState::agent_can_modify`
    // — the same one the gizmos, the transform fields, the Texture / Material
    // tabs and prim contents use — so a child prim selected with "Edit linked
    // parts" reads the modify bit that rides its linkset root, instead of its
    // own (which the simulator does not set). Folded into every widget gate
    // below.
    let has_modify = data.is_some_and(|data| data.can_modify);
    let is_prim = data.is_some_and(|data| data.pcode == pcode::PRIMITIVE);
    let float_shape = data.map(|data| PrimShapeFloat::from_params(&data.shape));
    let prim_type = match (float_shape.as_ref(), data) {
        (Some(shape), Some(data)) if is_prim => Some(PrimTypeUi::classify(
            shape,
            data.extra.sculpt.map(|sculpt| sculpt.sculpt_type),
        )),
        _no_prim => None,
    };
    let shape_editable = prim_type.is_some_and(PrimTypeUi::shape_editable);
    // The ranges (and the twist's step) the reference re-sets per prim type.
    for (field, mut spinner) in &mut widgets.spinners {
        if let Some(step) = field.spin_step(prim_type)
            && spinner.step() != step
        {
            spinner.set_step(step);
        }
    }
    let flexi_on = data.is_some_and(|data| data.extra.flexible.is_some());
    let light_on = data.is_some_and(|data| data.extra.light.is_some());
    let spot_on = light_on && data.is_some_and(|data| data.extra.light_image.is_some());
    let flexi_toggle_ok = shape_editable
        && float_shape
            .as_ref()
            .is_some_and(|shape| matches!(shape.path_curve, PathCurve::Line | PathCurve::Flexible));
    let deed_ok = data.is_some_and(|data| data.group.is_some());
    let has_record = data.is_some_and(|data| data.permissions.is_some());
    let single_object = data.is_some_and(|data| data.single_object);
    let probe = data.and_then(|data| data.extra.reflection_probe);
    let probe_on = probe.is_some() && single_object;
    let mirror = probe.is_some_and(|probe| probe.flags.contains(ReflectionProbeFlags::MIRROR));
    let animated = data.is_some_and(|data| {
        data.extra
            .extended_mesh
            .is_some_and(|mesh| mesh.flags & ANIMATED_MESH_ENABLED_FLAG != 0)
    });
    let physics = data.and_then(|data| data.physics).filter(|_| is_prim);
    let enabled_for = |gate: ParamGate| -> bool {
        let base = match gate {
            ParamGate::PhysicsFields => physics.is_some(),
            ParamGate::Selection => has_selection,
            ParamGate::Record => has_record,
            ParamGate::ShapeEditable => shape_editable,
            ParamGate::Prim => is_prim,
            ParamGate::FlexiToggle => flexi_toggle_ok,
            ParamGate::FlexiFields => flexi_on,
            ParamGate::LightFields => light_on,
            ParamGate::SpotFields => spot_on,
            ParamGate::ProbeToggle => {
                is_prim && single_object && prim_type != Some(PrimTypeUi::Mesh)
            }
            ParamGate::ProbeFields => probe_on,
            ParamGate::ProbeShapeFields => probe_on && !mirror,
            ParamGate::AnimeshToggle => data.is_some_and(|data| data.animesh_ok),
            ParamGate::Deed => deed_ok,
        };
        // No modify permission greys every editable parameter control.
        base && has_modify
    };
    // The gated enabled state: a gated-off widget ignores the pointer (no
    // press, no click-to-focus) and reads as disabled to the headless
    // widgets; its texts grey out below.
    for (entity, gate) in &widgets.gates {
        if enabled_for(*gate) {
            commands
                .entity(entity)
                .remove::<bevy::ui::InteractionDisabled>()
                .insert(Pickable::default());
        } else {
            commands
                .entity(entity)
                .insert((bevy::ui::InteractionDisabled, Pickable::IGNORE));
        }
    }

    // Field texts.
    for (entity, field, mut editor, mut shown) in &mut widgets.editors {
        if widgets.focus.get() == Some(entity) {
            continue;
        }
        let want = match (field, data) {
            (ParamField::Name, Some(data)) => data.name.clone(),
            (ParamField::Description, Some(data)) => data.description.clone(),
            (ParamField::Name | ParamField::Description, None) => String::new(),
            (_numeric, None) => String::new(),
            (field, Some(data)) => match field.family() {
                CommitFamily::Shape => match (prim_type, float_shape.as_ref()) {
                    (Some(prim_type), Some(shape)) if prim_type.shape_editable() => {
                        field.format(shape_display_value(*field, shape, prim_type))
                    }
                    _not_editable => String::new(),
                },
                CommitFamily::Flexi => {
                    if flexi_on {
                        field.format(feature_display_value(*field, &data.extra))
                    } else {
                        String::new()
                    }
                }
                CommitFamily::Light => {
                    if light_on {
                        field.format(feature_display_value(*field, &data.extra))
                    } else {
                        String::new()
                    }
                }
                CommitFamily::Spot => {
                    if spot_on {
                        field.format(feature_display_value(*field, &data.extra))
                    } else {
                        String::new()
                    }
                }
                CommitFamily::Probe => {
                    if probe_on {
                        field.format(feature_display_value(*field, &data.extra))
                    } else {
                        String::new()
                    }
                }
                CommitFamily::Physics => physics
                    .and_then(|physics| physics_value(*field, &physics))
                    .map_or_else(String::new, |value| field.format(value)),
                CommitFamily::Name | CommitFamily::Description => String::new(),
            },
        };
        if editor.value().to_string() != want {
            set_editor_text(
                &mut editor,
                &want,
                &mut widgets.font_cx,
                &mut widgets.layout_cx,
            );
        }
        if shown.0 != want {
            shown.0 = want;
        }
    }

    // The toggles' ticks. `Checked` is the whole of it — `.sk-checkbox:checked`
    // draws the mark — and the greying is the gate loop's `InteractionDisabled`
    // above, which lands on the checkbox itself and reaches its caption through
    // `.sk-checkbox:disabled`.
    for (entity, toggle, ticked) in &widgets.toggles {
        let on = match toggle {
            ParamToggle::Physical => data.is_some_and(|d| d.update_flags & FLAGS_USE_PHYSICS != 0),
            ParamToggle::Temporary => {
                data.is_some_and(|d| d.update_flags & FLAGS_TEMPORARY_ON_REZ != 0)
            }
            ParamToggle::Phantom => data.is_some_and(|d| d.update_flags & FLAGS_PHANTOM != 0),
            ParamToggle::Flexi => flexi_on,
            ParamToggle::Light => light_on,
            ParamToggle::AnimatedMesh => animated,
            ParamToggle::ReflectionProbe => probe.is_some(),
            ParamToggle::ProbeDynamic => {
                probe.is_some_and(|probe| probe.flags.contains(ReflectionProbeFlags::DYNAMIC))
            }
            ParamToggle::NextModify => perm_bit(data, |p| p.next_owner, Permissions::MODIFY),
            ParamToggle::NextCopy => perm_bit(data, |p| p.next_owner, Permissions::COPY),
            ParamToggle::NextTransfer => perm_bit(data, |p| p.next_owner, Permissions::TRANSFER),
            // The share checkbox reads the group mask's modify bit, as the
            // reference's `getState` does.
            ParamToggle::ShareGroup => perm_bit(data, |p| p.group, Permissions::MODIFY),
            ParamToggle::AnyoneMove => perm_bit(data, |p| p.everyone, Permissions::MOVE),
            ParamToggle::AnyoneCopy => perm_bit(data, |p| p.everyone, Permissions::COPY),
        };
        if on && !ticked {
            commands.entity(entity).insert(Checked);
        } else if !on && ticked {
            commands.entity(entity).remove::<Checked>();
        }
    }

    // Cycle labels: the value when there is one (a sculpt / mesh still shows
    // its type, greyed), a dash otherwise.
    for (value, mut text, mut class_list) in &mut widgets.cycle_values {
        let want = match value.0 {
            ParamCycle::PrimType => {
                prim_type.map(|prim_type| translator.get(prim_type.label_key()))
            }
            ParamCycle::HoleType => data.map(|data| {
                translator.get(hole_label_key(HoleType::from_byte(
                    data.shape.profile_curve,
                )))
            }),
            ParamCycle::Material => data
                .map(|data| translator.get(material_label_key(Material::from_code(data.material)))),
        }
        .unwrap_or_else(|| NO_VALUE.to_owned());
        if text.0 != want {
            text.0 = want;
        }
        set_disabled_class(&mut class_list, !enabled_for(cycle_gate(value.0)));
    }

    // The read-only info lines.
    for (info, mut text) in &mut widgets.infos {
        let want = match info {
            InfoText::Creator => data
                .filter(|d| !d.creator_label.is_empty())
                .map(|d| d.creator_label.clone()),
            InfoText::Owner => data
                .filter(|d| !d.owner_label.is_empty())
                .map(|d| d.owner_label.clone()),
            InfoText::Group => data.map(|d| {
                if d.group.is_some() {
                    d.group_label.clone()
                } else {
                    translator.get("build-group-none")
                }
            }),
            InfoText::LandImpact => data.and_then(|d| match d.land_impact {
                crate::object_cost::LandImpact::Known(li) => Some(format!("{li:.0}")),
                crate::object_cost::LandImpact::Pending => Some(PENDING_NAME.to_owned()),
                crate::object_cost::LandImpact::CapUnavailable
                | crate::object_cost::LandImpact::NotRequested => None,
            }),
            InfoText::YouCan => data.map(|d| {
                let mut abilities = Vec::new();
                for (bit, key) in [
                    (FLAGS_OBJECT_MODIFY, "build-perm-modify"),
                    (FLAGS_OBJECT_COPY, "build-perm-copy"),
                    (FLAGS_OBJECT_TRANSFER, "build-perm-transfer"),
                    (FLAGS_OBJECT_MOVE, "build-perm-move"),
                ] {
                    if d.agent_flags & bit != 0 {
                        abilities.push(translator.get(key));
                    }
                }
                if abilities.is_empty() {
                    NO_VALUE.to_owned()
                } else {
                    abilities.join(", ")
                }
            }),
        }
        .unwrap_or_else(|| NO_VALUE.to_owned());
        if text.0 != want {
            text.0 = want;
        }
    }

    // Per-type row visibility: with nothing selected every row shows (greyed
    // by its gate, the reference's no-selection look); a selected sculpt /
    // mesh hides the shape rows (the reference's per-type visibility), and a
    // box hides the taper-profile row ("box taper does nothing").
    for (kind, mut shown) in &mut widgets.shape_rows {
        let want = match kind {
            ShapeRow::Kind => true,
            ShapeRow::Taper => {
                (!has_selection || shape_editable) && prim_type != Some(PrimTypeUi::Box)
            }
            _shape => !has_selection || shape_editable,
        };
        if shown.0 != want {
            shown.0 = want;
        }
    }
    for (variant, mut shown) in &mut widgets.swap_labels {
        let want = match variant {
            SwapLabel::ScaleTaper => !prim_type.is_some_and(PrimTypeUi::size_is_hole),
            SwapLabel::ScaleHole => prim_type.is_some_and(PrimTypeUi::size_is_hole),
            SwapLabel::AdvDimple => prim_type == Some(PrimTypeUi::Sphere),
            SwapLabel::AdvSlice => matches!(
                prim_type,
                // The default (no-selection) advanced label too — a fresh
                // selection is most often a box-family prim.
                None | Some(PrimTypeUi::Box | PrimTypeUi::Cylinder | PrimTypeUi::Prism)
            ),
            SwapLabel::AdvProfileCut => matches!(
                prim_type,
                Some(PrimTypeUi::Torus | PrimTypeUi::Tube | PrimTypeUi::Ring)
            ),
        };
        if shown.0 != want {
            shown.0 = want;
        }
    }
    // The probe combos follow the probe; with none they keep their last
    // entry, greyed by their gates.
    if let Some(probe) = probe {
        for (combo, mut selection) in &mut widgets.combos {
            let active = combo.active(probe.flags);
            if selection.active != active {
                selection.active = active;
            }
        }
    }
    // The physics shape combo follows the record; with none it keeps its last
    // entry, greyed by its gate. Prim is offered for a mesh only with a
    // physics shape of its own (the reference leaves it out of the list), and
    // an entry the region does not accept is not offered either.
    for (anchor, mut selection, rows) in &mut widgets.physics_combos {
        if let Some(physics) = physics {
            let active = physics_shape_index(physics.physics_shape_type);
            if selection.active != active {
                selection.active = active;
            }
        }
        let want = physics_shape_rows(
            region_physics,
            data.is_none_or(|data| data.prim_shape == PrimShapeOffer::Offered),
        );
        let held = rows.map_or_else(Vec::new, |rows| rows.0.clone());
        let held_matches = if held.is_empty() {
            want.iter().all(|row| row.is_selectable())
        } else {
            held == want
        };
        if !held_matches {
            widgets.combo_options.write(SetComboOptions {
                combo: anchor,
                labels: PHYSICS_SHAPE_ENTRIES
                    .iter()
                    .map(|shape| physics_shape_label_key(*shape).to_owned())
                    .collect(),
                rows: want,
            });
        }
    }
    // The feature sub-sections stay visible (their fields grey out via the
    // gates, the reference's cleared-and-disabled look), but for the probe's
    // two update controls, one of which shows per the mirror setting, and the
    // physics block, which shows where the region accepts physics shapes.
    for (rows, mut shown) in &mut widgets.feature_rows {
        let want = rows.shown(mirrors, region_physics.is_some());
        if shown.0 != want {
            shown.0 = want;
        }
    }
}

// ---------------------------------------------------------------------------
// Gallery specimen
// ---------------------------------------------------------------------------

/// Fill the parameter tabs of a Build Tools specimen with a sample prim — a
/// modifiable wooden box the agent owns, named and described through `cx` —
/// drawn by the same [`show_param_snapshot`] the live sync uses. Queued, so it
/// runs once the tabs [`spawn_param_tabs_into`] spawned exist.
pub(crate) fn fill_param_tabs_specimen(commands: &mut Commands, cx: crate::ui_element::ElementCx) {
    let owner = cx.text("Sample Resident");
    let full = Permissions5 {
        base: Permissions::ALL,
        owner: Permissions::ALL,
        group: Permissions::empty(),
        everyone: Permissions::empty(),
        next_owner: Permissions::MODIFY | Permissions::COPY,
    };
    let sample = SnapshotData {
        scoped: ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId(1)),
        name: cx.text("Sample Box"),
        description: cx.text("A plain box to try the build tools on"),
        update_flags: 0,
        agent_flags: FLAGS_OBJECT_MODIFY
            | FLAGS_OBJECT_COPY
            | FLAGS_OBJECT_TRANSFER
            | FLAGS_OBJECT_MOVE,
        can_modify: true,
        material: Material::Wood.to_code(),
        pcode: pcode::PRIMITIVE,
        shape: PrimShapeParams {
            // LL_PCODE_PATH_LINE / LL_PCODE_PROFILE_SQUARE: a plain box.
            path_curve: 0x10,
            profile_curve: 0x01,
            path_scale_x: 100,
            path_scale_y: 100,
            ..PrimShapeParams::default()
        },
        extra: ObjectExtraParams::default(),
        creator_label: owner.clone(),
        owner_label: owner,
        group: None,
        group_label: String::new(),
        permissions: Some(full),
        land_impact: crate::object_cost::LandImpact::Known(1.0),
        single_object: true,
        animesh_ok: true,
        // A wooden box's record on either grid.
        physics: Some(material_physics(Material::Wood, PhysicsShapeType::Prim)),
        prim_shape: PrimShapeOffer::Offered,
    };
    commands.queue(move |world: &mut World| {
        if let Err(error) = world.run_system_cached_with(show_param_specimen, sample) {
            warn!("build tools specimen: the sample prim's parameters were not drawn: {error}");
        }
    });
    crate::edit_commerce::fill_commerce_specimen(commands);
}

/// The specimen's one-shot: draw `sample` into the parameter widgets, as
/// [`sync_param_widgets`] does for the primary selection.
fn show_param_specimen(
    In(sample): In<SnapshotData>,
    translator: Translator,
    mut widgets: ParamWidgets,
    mut commands: Commands,
) {
    show_param_snapshot(
        Some(&sample),
        &ShowContext {
            mirrors: true,
            // Every grid the specimen stands for accepts all three.
            region_physics: Some(PhysicsShapeTypes {
                convex: true,
                none: true,
                prim: true,
            }),
        },
        &translator,
        &mut widgets,
        &mut commands,
    );
}

/// Parse a committed numeric field's value.
fn parse_numeric(kind: TextInputKind, text: &str) -> Option<f32> {
    match kind.parse(text.trim()) {
        Some(TextInputValue::Float(value)) => {
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                reason = "f64 → f32 narrowing at the field boundary; the values are bounded \
                          build-parameter entries"
            )]
            let value = value as f32;
            value.is_finite().then_some(value)
        }
        Some(TextInputValue::Integer(value)) => {
            #[expect(
                clippy::as_conversions,
                clippy::cast_precision_loss,
                reason = "i64 → f32 at the field boundary; the values are small bounded entries"
            )]
            let value = value as f32;
            Some(value)
        }
        _other => None,
    }
}

/// What a committed parameter edit writes: the local models it applies the edit
/// to at once (so the panel does not flicker back before the simulator echoes),
/// the shown snapshot it invalidates, and the command it sends. Bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct ParamCommit<'w> {
    /// The selection, whose primary's name / description is set locally.
    selection: ResMut<'w, SelectionSet>,
    /// The object model, which takes the local extra-params edit.
    objects: ResMut<'w, ObjectState>,
    /// The shown snapshot, cleared so the sync re-reads the edited state.
    snapshot: ResMut<'w, ShownSnapshot>,
    /// Where the `SetObject*` command goes.
    commands: MessageWriter<'w, SlCommand>,
    /// The objects' physics records, which take a physics edit at once.
    physics: Option<ResMut<'w, ObjectPhysicsShapes>>,
}

/// Commit parameter-field edits on `Enter`, focus loss or a spinner step
/// ([`FieldCommits`]), dispatching by the field's [`CommitFamily`] — name /
/// description sends, or a full shape / extra-params rebuild from the
/// displayed fields.
fn commit_param_fields(
    state: Res<EditToolState>,
    mut commits: FieldCommits,
    fields: Query<(Entity, &ParamField, &EditableText)>,
    mut shown_texts: Query<&mut ShownText>,
    mut commit_to: ParamCommit,
) {
    if !state.active {
        commits.reset();
        return;
    }
    for commit in commits.take(|entity| fields.contains(entity)) {
        let Ok((_entity, &field, editor)) = fields.get(commit.field) else {
            continue;
        };
        let text = commit.text(editor);
        commit_param_field(
            &PendingParamCommit {
                entity: commit.field,
                field,
                text,
                explicit: commit.is_explicit(),
            },
            &fields,
            &mut shown_texts,
            &mut commit_to,
        );
    }
}

/// One parameter field to commit: which, what it holds, and whether the
/// commit was asked for (`Enter`, a step) rather than focus moving on.
#[derive(Debug)]
struct PendingParamCommit {
    /// The field entity.
    entity: Entity,
    /// Which parameter it edits.
    field: ParamField,
    /// What it holds — typed, or what a step left.
    text: String,
    /// `Enter` or a step, which commit even an unchanged value.
    explicit: bool,
}

/// Commit one parameter field — the body of [`commit_param_fields`]. The
/// other fields a rebuild reads come from their editors; this one from
/// `pending.text`.
fn commit_param_field(
    pending: &PendingParamCommit,
    fields: &Query<(Entity, &ParamField, &EditableText)>,
    shown_texts: &mut Query<&mut ShownText>,
    commit_to: &mut ParamCommit,
) {
    let entity = pending.entity;
    let field = &pending.field;
    let Some((primary_scoped, primary_full)) = commit_to
        .selection
        .primary()
        .map(|primary| (primary.scoped, primary.full))
    else {
        return;
    };
    let text = pending.text.clone();
    // A blur commits an edit, not a focus that merely passed through.
    if let Ok(mut shown) = shown_texts.get_mut(entity) {
        if !pending.explicit && shown.0 == text {
            return;
        }
        text.clone_into(&mut shown.0);
    }

    // A helper reading any displayed field's parsed numeric value — the
    // committed one's from what it is committing.
    let field_value = |wanted: ParamField| -> Option<f32> {
        if wanted == pending.field {
            return parse_numeric(wanted.input_kind(), &pending.text);
        }
        fields.iter().find_map(|(_entity, field, editor)| {
            (*field == wanted)
                .then(|| parse_numeric(wanted.input_kind(), &editor.value().to_string()))
                .flatten()
        })
    };

    match field.family() {
        CommitFamily::Name => {
            commit_to
                .selection
                .set_primary_name_description(Some(&text), None);
            commit_to.commands.write(SlCommand(Command::SetObjectName {
                local_id: primary_scoped,
                name: text,
            }));
        }
        CommitFamily::Description => {
            commit_to
                .selection
                .set_primary_name_description(None, Some(&text));
            commit_to
                .commands
                .write(SlCommand(Command::SetObjectDescription {
                    local_id: primary_scoped,
                    description: text,
                }));
        }
        CommitFamily::Shape => {
            let Some(data) = owned_edit_data(&commit_to.objects, &primary_scoped) else {
                return;
            };
            if data.pcode != pcode::PRIMITIVE {
                return;
            }
            let float_shape = PrimShapeFloat::from_params(&data.shape);
            let prim_type = PrimTypeUi::classify(
                &float_shape,
                data.extra.sculpt.map(|sculpt| sculpt.sculpt_type),
            );
            if !prim_type.shape_editable() {
                return;
            }
            let flexible = data.extra.flexible.is_some();
            let hole = HoleType::from_byte(data.shape.profile_curve);
            let Some(ui) = collect_shape_ui(&field_value) else {
                return;
            };
            let Some(shape) = shape_from_ui(&ui, prim_type, prim_type, hole, flexible) else {
                return;
            };
            debug!("build-params: shape commit on {primary_scoped:?}");
            commit_to.commands.write(SlCommand(Command::SetObjectShape {
                local_id: primary_scoped,
                shape,
            }));
        }
        CommitFamily::Flexi => {
            let Some(data) = owned_edit_data(&commit_to.objects, &primary_scoped) else {
                return;
            };
            if data.extra.flexible.is_none() {
                return;
            }
            let Some(flexi) = flexi_from_ui(&field_value) else {
                return;
            };
            let mut extra = data.extra.clone();
            extra.flexible = Some(flexi);
            commit_to
                .objects
                .apply_local_extra_edit(&primary_scoped, extra.clone());
            commit_to.snapshot.shown = None;
            commit_to
                .commands
                .write(SlCommand(Command::SetObjectExtraParams {
                    local_id: primary_scoped,
                    params: extra,
                }));
        }
        CommitFamily::Light => {
            let Some(data) = owned_edit_data(&commit_to.objects, &primary_scoped) else {
                return;
            };
            let Some(current) = data.extra.light else {
                return;
            };
            let Some(light) = light_from_ui(&field_value, current) else {
                return;
            };
            let mut extra = data.extra.clone();
            extra.light = Some(light);
            commit_to
                .objects
                .apply_local_extra_edit(&primary_scoped, extra.clone());
            commit_to.snapshot.shown = None;
            commit_to
                .commands
                .write(SlCommand(Command::SetObjectExtraParams {
                    local_id: primary_scoped,
                    params: extra,
                }));
        }
        CommitFamily::Spot => {
            let Some(data) = owned_edit_data(&commit_to.objects, &primary_scoped) else {
                return;
            };
            let Some(mut image) = data.extra.light_image.clone() else {
                return;
            };
            let (Some(fov), Some(focus_value), Some(ambiance)) = (
                field_value(ParamField::SpotFov),
                field_value(ParamField::SpotFocus),
                field_value(ParamField::SpotAmbiance),
            ) else {
                return;
            };
            image.params = Vector {
                x: fov.clamp(0.0, MAX_SPOT_FOV),
                y: focus_value.clamp(-MAX_SPOT_FOCUS, MAX_SPOT_FOCUS),
                z: ambiance.clamp(0.0, 1.0),
            };
            let mut extra = data.extra.clone();
            extra.light_image = Some(image);
            commit_to
                .objects
                .apply_local_extra_edit(&primary_scoped, extra.clone());
            commit_to.snapshot.shown = None;
            commit_to
                .commands
                .write(SlCommand(Command::SetObjectExtraParams {
                    local_id: primary_scoped,
                    params: extra,
                }));
        }
        CommitFamily::Probe => {
            let Some(value) = field_value(*field) else {
                return;
            };
            let change = match field {
                ParamField::ProbeAmbiance => ProbeChange::Ambiance(value),
                _near_clip => ProbeChange::NearClip(value),
            };
            // Neither spinner touches the volume type, so no face rewrite can
            // follow: the probe block alone goes out.
            let _volume = commit_probe_change(
                &mut commit_to.objects,
                &mut commit_to.snapshot,
                &mut commit_to.commands,
                primary_scoped,
                change,
            );
        }
        CommitFamily::Physics => {
            let Some(value) = field_value(*field) else {
                return;
            };
            let Some(data) = owned_edit_data(&commit_to.objects, &primary_scoped) else {
                return;
            };
            let Some(physics) = commit_to.physics.as_deref_mut() else {
                return;
            };
            let Some(current) = physics.get(&primary_full).copied() else {
                return;
            };
            let Some(next) = physics_with(current, *field, value) else {
                return;
            };
            send_physics_edit(
                physics,
                &mut commit_to.snapshot,
                &mut commit_to.commands,
                PhysicsEdit {
                    scoped: primary_scoped,
                    full: primary_full,
                    update_flags: data.update_flags,
                    physics: next,
                },
            );
        }
    }
}

/// One physics edit of a prim: which, the flags it has now (sent unchanged
/// beside the record), and its whole new physics record.
#[derive(Debug, Clone, Copy)]
struct PhysicsEdit {
    /// The prim's region-scoped id.
    scoped: ScopedObjectId,
    /// Its full key, which its physics record is kept under.
    full: ObjectKey,
    /// Its `PrimFlags` word.
    update_flags: u32,
    /// Its new physics record.
    physics: ObjectPhysicsData,
}

/// Record `edit`'s physics locally and send it as an `ObjectFlagUpdate` with
/// the record as its `ExtraPhysics` block and the prim's own flags — the
/// reference's `selectionSet*` setters followed by `updateFlags(true)`.
fn send_physics_edit(
    physics: &mut ObjectPhysicsShapes,
    snapshot: &mut ShownSnapshot,
    commands: &mut MessageWriter<SlCommand>,
    edit: PhysicsEdit,
) {
    physics.apply_local_edit(edit.full, edit.physics);
    snapshot.shown = None;
    commands.write(SlCommand(Command::SetObjectFlags {
        local_id: edit.scoped,
        flags: object_flag_settings(edit.update_flags),
        physics: Some(edit.physics),
    }));
}

/// Apply the physics shape combo's user pick: the prim's record with the
/// picked shape type, sent whole. Reads [`ComboChanged`] (a user pick only),
/// so the sync setting the combo's entry never loops back into a send.
fn apply_physics_shape_changes(
    mut changes: MessageReader<ComboChanged>,
    combos: Query<(), With<PhysicsShapeCombo>>,
    selection: Res<SelectionSet>,
    objects: Res<ObjectState>,
    physics: Option<ResMut<ObjectPhysicsShapes>>,
    mut snapshot: ResMut<ShownSnapshot>,
    mut commands: MessageWriter<SlCommand>,
) {
    let Some(mut physics) = physics else {
        return;
    };
    for change in changes.read() {
        if !combos.contains(change.combo) {
            continue;
        }
        let Some(shape) = PHYSICS_SHAPE_ENTRIES.get(change.active).copied() else {
            continue;
        };
        let Some(primary) = selection.primary() else {
            continue;
        };
        let Some(data) = owned_edit_data(&objects, &primary.scoped) else {
            continue;
        };
        let Some(current) = physics.get(&primary.full).copied() else {
            continue;
        };
        if current.physics_shape_type == shape {
            continue;
        }
        send_physics_edit(
            &mut physics,
            &mut snapshot,
            &mut commands,
            PhysicsEdit {
                scoped: primary.scoped,
                full: primary.full,
                update_flags: data.update_flags,
                physics: ObjectPhysicsData {
                    physics_shape_type: shape,
                    ..current
                },
            },
        );
    }
}

/// Apply `change` to the reflection probe of `scoped`, echo it locally and send
/// the object's extra params — the reference's `onCommitProbe`. Returns whether
/// the edit flipped the box bit, which owes the volume a reshape
/// ([`probe_volume_commands`]); nothing is sent when the probe is unchanged
/// (each of the reference's setters returns early on an equal value) or the
/// object is no probe.
fn commit_probe_change(
    objects: &mut ObjectState,
    snapshot: &mut ShownSnapshot,
    commands: &mut MessageWriter<SlCommand>,
    scoped: ScopedObjectId,
    change: ProbeChange,
) -> Option<bool> {
    let data = owned_edit_data(objects, &scoped)?;
    let current = data.extra.reflection_probe?;
    let next = apply_probe_change(current, change);
    if next == current {
        return None;
    }
    let mut extra = data.extra;
    extra.reflection_probe = Some(next);
    objects.apply_local_extra_edit(&scoped, extra.clone());
    snapshot.shown = None;
    commands.write(SlCommand(Command::SetObjectExtraParams {
        local_id: scoped,
        params: extra,
    }));
    let boxed = |flags: ReflectionProbeFlags| flags.contains(ReflectionProbeFlags::BOX_VOLUME);
    Some(boxed(next.flags) != boxed(current.flags))
}

/// A fresh shape of the reference's `LLVolumeParams` with only the curves set:
/// a box (line path, square profile) or a sphere (circle path, half-circle
/// profile), every cut, hollow, twist, taper and shear at its default — what
/// `updateVolume(params)` sends when a prim becomes a probe.
fn probe_volume_shape(box_volume: bool) -> PrimShapeParams {
    let (profile_curve, path_curve) = if box_volume {
        (ProfileCurve::Square, PathCurve::Line)
    } else {
        (ProfileCurve::HalfCircle, PathCurve::Circle)
    };
    PrimShapeParams {
        path_curve: path_curve.to_byte(),
        profile_curve: profile_curve.to_byte(),
        path_begin: quantize_cut_begin(0.0),
        path_end: quantize_cut_end(1.0),
        path_scale_x: quantize_path_scale(1.0),
        path_scale_y: quantize_path_scale(1.0),
        path_shear_x: quantize_shear(0.0),
        path_shear_y: quantize_shear(0.0),
        path_twist: quantize_signed(0.0),
        path_twist_begin: quantize_signed(0.0),
        path_radius_offset: quantize_signed(0.0),
        path_taper_x: quantize_signed(0.0),
        path_taper_y: quantize_signed(0.0),
        path_revolutions: quantize_revolutions(1.0),
        path_skew: quantize_signed(0.0),
        profile_begin: quantize_cut_begin(0.0),
        profile_end: quantize_cut_end(1.0),
        profile_hollow: quantize_hollow(0.0),
    }
}

/// The object a probe's volume is reshaped on.
#[derive(Debug)]
struct ProbeVolumeTarget {
    /// Its region-scoped id.
    scoped: ScopedObjectId,
    /// Its grid-wide key, which the material capability addresses.
    full: ObjectKey,
    /// Its editable state.
    data: OwnedEditData,
    /// Its faces as rendered ([`PrimFaceLookup::current_faces`]).
    faces: Vec<TextureFace>,
    /// Its legacy media URL, which an `ObjectImage` restates.
    media_url: Option<String>,
}

/// What making the volume match the probe sends, in the reference's order
/// (`doSendIsReflectionProbe`, and `onCommitProbe` when the box bit flips):
/// the phantom flag, the PBR material cleared off every face (only where a
/// face carries one — there is nothing to clear otherwise, and a grid without
/// the capability is not asked), every face transparent, for a sphere made by
/// a volume change the prim's X size on every axis (`rescale_sphere`), and
/// the fresh box or sphere shape.
fn probe_volume_commands(
    target: &ProbeVolumeTarget,
    box_volume: bool,
    rescale_sphere: bool,
) -> Vec<Command> {
    let mut sent = Vec::new();
    if target.data.update_flags & FLAGS_PHANTOM == 0 {
        sent.push(Command::SetObjectFlags {
            local_id: target.scoped,
            flags: object_flag_settings(target.data.update_flags | FLAGS_PHANTOM),
            physics: None,
        });
    }
    if !target.data.extra.render_material.is_empty() {
        sent.push(Command::ModifyMaterialParams {
            updates: vec![MaterialOverrideUpdate {
                object_id: target.full,
                side: -1,
                gltf_json: None,
                asset_id: Some(Uuid::nil()),
            }],
        });
    }
    if !target.faces.is_empty() {
        let mut entry = TextureEntry {
            faces: target.faces.clone(),
        };
        for face in &mut entry.faces {
            if let Some(alpha) = face.color.get_mut(3) {
                *alpha = 0;
            }
        }
        sent.push(Command::SetObjectImage {
            local_id: target.scoped,
            media_url: target.media_url.clone(),
            texture_entry: entry,
        });
    }
    if rescale_sphere && !box_volume {
        let side = target.data.scale.x;
        sent.push(Command::UpdateObject {
            local_id: target.scoped,
            transform: ObjectTransform {
                scale: Some(Vector {
                    x: side,
                    y: side,
                    z: side,
                }),
                ..ObjectTransform::default()
            },
        });
    }
    sent.push(Command::SetObjectShape {
        local_id: target.scoped,
        shape: probe_volume_shape(box_volume),
    });
    sent
}

/// The catalogue's warning about what making a prim a reflection probe does,
/// answered OK or Cancel.
const REFLECTION_PROBE_APPLIED: TemplateRef<OkCancel> = TemplateRef::new("ReflectionProbeApplied");

/// The prim a [`REFLECTION_PROBE_APPLIED`] question was asked about, until it is
/// answered.
#[derive(Resource, Debug, Default)]
struct PendingProbeConfirm(Option<ScopedObjectId>);

/// The selection and faces a probe's volume is reshaped from, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct ProbeVolumeSources<'w, 's> {
    /// The selection, for the object's entity and key.
    selection: Res<'w, SelectionSet>,
    /// The rendered faces.
    faces: PrimFaceLookup<'w, 's>,
}

impl ProbeVolumeSources<'_, '_> {
    /// The reshape target for `scoped` — while it is still selected — from
    /// `objects`.
    fn target(&self, objects: &ObjectState, scoped: ScopedObjectId) -> Option<ProbeVolumeTarget> {
        let node = self.selection.iter().find(|node| node.scoped == scoped)?;
        Some(ProbeVolumeTarget {
            scoped,
            full: node.full,
            data: owned_edit_data(objects, &scoped)?,
            faces: self.faces.current_faces(node.entity),
            media_url: objects.media_url_of(&scoped),
        })
    }
}

/// Make the prim the question was asked about a reflection probe once OK is
/// pressed — the reference's `doSendIsReflectionProbe`: the probe block (a box
/// for a prim on a linear path, a sphere otherwise), then the volume made to
/// match it.
fn answer_probe_confirmations(
    mut responses: MessageReader<NotificationResponse>,
    mut pending: ResMut<PendingProbeConfirm>,
    mut objects: ResMut<ObjectState>,
    mut snapshot: ResMut<ShownSnapshot>,
    sources: ProbeVolumeSources,
    mut commands: MessageWriter<SlCommand>,
) {
    for response in responses.read() {
        if !response.is_for(REFLECTION_PROBE_APPLIED) {
            continue;
        }
        let Some(scoped) = pending.0.take() else {
            continue;
        };
        snapshot.shown = None;
        if response.answer(REFLECTION_PROBE_APPLIED) != Some(OkCancel::Ok) {
            continue;
        }
        let Some(data) = owned_edit_data(&objects, &scoped) else {
            continue;
        };
        if data.pcode != pcode::PRIMITIVE || data.extra.reflection_probe.is_some() {
            continue;
        }
        let box_volume = PrimShapeFloat::from_params(&data.shape).path_curve == PathCurve::Line;
        let mut probe = PROBE_DEFAULTS;
        if box_volume {
            probe.flags |= ReflectionProbeFlags::BOX_VOLUME;
        }
        let mut extra = data.extra;
        extra.reflection_probe = Some(probe);
        objects.apply_local_extra_edit(&scoped, extra.clone());
        commands.write(SlCommand(Command::SetObjectExtraParams {
            local_id: scoped,
            params: extra,
        }));
        if let Some(target) = sources.target(&objects, scoped) {
            for command in probe_volume_commands(&target, box_volume, false) {
                commands.write(SlCommand(command));
            }
        }
    }
}

/// Apply a probe combo's user pick: the probe edit it names, and the volume
/// reshaped when the edit flipped the box bit. Reads [`ComboChanged`] (a user
/// pick only), so the sync setting a combo's entry never loops back into a
/// send.
fn apply_probe_combo_changes(
    mut changes: MessageReader<ComboChanged>,
    combos: Query<&ParamCombo>,
    mut objects: ResMut<ObjectState>,
    mut snapshot: ResMut<ShownSnapshot>,
    sources: ProbeVolumeSources,
    mut commands: MessageWriter<SlCommand>,
) {
    for change in changes.read() {
        let Ok(combo) = combos.get(change.combo) else {
            continue;
        };
        let Some(edit) = combo.change(change.active) else {
            continue;
        };
        let Some(scoped) = sources.selection.primary().map(|primary| primary.scoped) else {
            continue;
        };
        let reshape = commit_probe_change(&mut objects, &mut snapshot, &mut commands, scoped, edit);
        if reshape != Some(true) {
            continue;
        }
        let Some(target) = sources.target(&objects, scoped) else {
            continue;
        };
        let box_volume = target
            .data
            .extra
            .reflection_probe
            .is_some_and(|probe| probe.flags.contains(ReflectionProbeFlags::BOX_VOLUME));
        for command in probe_volume_commands(&target, box_volume, true) {
            commands.write(SlCommand(command));
        }
    }
}

/// Parse every displayed shape field into a [`ShapeUiValues`], or `None` when
/// any field holds an unparsable entry (the commit is then abandoned, as the
/// transform rows do).
fn collect_shape_ui(values: &dyn Fn(ParamField) -> Option<f32>) -> Option<ShapeUiValues> {
    Some(ShapeUiValues {
        cut_begin: values(ParamField::CutBegin)?,
        cut_end: values(ParamField::CutEnd)?,
        hollow_percent: values(ParamField::Hollow)?,
        twist_begin_deg: values(ParamField::TwistBegin)?,
        twist_end_deg: values(ParamField::TwistEnd)?,
        scale_x: values(ParamField::ScaleX)?,
        scale_y: values(ParamField::ScaleY)?,
        shear_x: values(ParamField::ShearX)?,
        shear_y: values(ParamField::ShearY)?,
        adv_begin: values(ParamField::AdvBegin)?,
        adv_end: values(ParamField::AdvEnd)?,
        taper_x: values(ParamField::TaperX)?,
        taper_y: values(ParamField::TaperY)?,
        radius_offset: values(ParamField::RadiusOffset)?,
        revolutions: values(ParamField::Revolutions)?,
        skew: values(ParamField::Skew)?,
    })
}

// ---------------------------------------------------------------------------
// The toggle / cycle observers.
// ---------------------------------------------------------------------------

/// What a parameter edit reads and writes: the selection it applies to, the
/// object mirror it echoes into, the shown snapshot it invalidates and the
/// outbox. Bundled as one [`SystemParam`](bevy::ecs::system::SystemParam) so
/// the observers can take it as an `Option`: absent only in the gallery / the
/// `ui_test` hosts, whose specimen has no session behind it.
#[derive(bevy::ecs::system::SystemParam)]
struct ParamEdit<'w> {
    /// The selection whose primary is edited.
    selection: ResMut<'w, SelectionSet>,
    /// The object mirror, for the edited data and the local echo.
    objects: ResMut<'w, ObjectState>,
    /// The shown snapshot, invalidated so the echo redraws.
    snapshot: ResMut<'w, ShownSnapshot>,
    /// Where the edit goes.
    commands: MessageWriter<'w, SlCommand>,
    /// Where the reflection-probe warning is raised.
    notify: MessageWriter<'w, ShowNotification>,
    /// The prim that warning is about.
    pending_probe: ResMut<'w, PendingProbeConfirm>,
    /// The objects' physics records, which a material change resets.
    physics: Option<ResMut<'w, ObjectPhysicsShapes>>,
}

/// The `ObjectFlagUpdate` settings an object's `PrimFlags` word says, as the
/// reference's `LLViewerObject::updateFlags` builds them: physics, temporary
/// and phantom from their own bits, and `CastsShadows` always `false` — the
/// bit it once read (23) is retired and no simulator unpacks the field.
const fn object_flag_settings(flags: u32) -> ObjectFlagSettings {
    ObjectFlagSettings {
        use_physics: flags & FLAGS_USE_PHYSICS != 0,
        is_temporary: flags & FLAGS_TEMPORARY_ON_REZ != 0,
        is_phantom: flags & FLAGS_PHANTOM != 0,
        casts_shadows: false,
    }
}

/// The observer every [`ParamToggle`] row runs on press: flip the toggle's
/// wire state for the primary selection and send the corresponding message
/// (the toggle is read off the pressed row's component).
fn handle_toggle_press(
    change: On<ValueChange<bool>>,
    toggles: Query<&ParamToggle>,
    edit: Option<ParamEdit>,
) {
    // The widget has already moved its own tick; the object is the truth, and
    // the sync pass puts the tick back where the reply says on the next frame.
    let Ok(&toggle) = toggles.get(change.source) else {
        return;
    };
    let Some(ParamEdit {
        mut selection,
        mut objects,
        mut snapshot,
        mut commands,
        mut notify,
        mut pending_probe,
        physics: _,
    }) = edit
    else {
        return;
    };
    let Some(primary_scoped) = selection.primary().map(|primary| primary.scoped) else {
        return;
    };
    let Some(data) = owned_edit_data(&objects, &primary_scoped) else {
        return;
    };
    match toggle {
        ParamToggle::Physical | ParamToggle::Temporary | ParamToggle::Phantom => {
            let bit = match toggle {
                ParamToggle::Physical => FLAGS_USE_PHYSICS,
                ParamToggle::Temporary => FLAGS_TEMPORARY_ON_REZ,
                _phantom => FLAGS_PHANTOM,
            };
            let flags = data.update_flags ^ bit;
            let settings = object_flag_settings(flags);
            objects.apply_local_flag_edit(&primary_scoped, bit, flags & bit != 0);
            snapshot.shown = None;
            commands.write(SlCommand(Command::SetObjectFlags {
                local_id: primary_scoped,
                flags: settings,
                physics: None,
            }));
        }
        ParamToggle::NextModify
        | ParamToggle::NextCopy
        | ParamToggle::NextTransfer
        | ParamToggle::ShareGroup
        | ParamToggle::AnyoneMove
        | ParamToggle::AnyoneCopy => {
            let (field, mask) = match toggle {
                ParamToggle::NextModify => (PermissionField::NextOwner, Permissions::MODIFY),
                ParamToggle::NextCopy => (PermissionField::NextOwner, Permissions::COPY),
                ParamToggle::NextTransfer => (PermissionField::NextOwner, Permissions::TRANSFER),
                ParamToggle::ShareGroup => (PermissionField::Group, GROUP_SHARE_MASK),
                ParamToggle::AnyoneMove => (PermissionField::Everyone, Permissions::MOVE),
                _anyone_copy => (PermissionField::Everyone, Permissions::COPY),
            };
            let Some(properties) = selection.primary_properties_mut() else {
                // The masks are unknown until the properties reply lands;
                // there is nothing sound to toggle against yet.
                return;
            };
            let mask_ref = match field {
                PermissionField::NextOwner => &mut properties.permissions.next_owner,
                PermissionField::Group => &mut properties.permissions.group,
                _everyone => &mut properties.permissions.everyone,
            };
            // The checkbox state reads the mask's first bit (the reference's
            // share checkbox keys off modify); toggling sets or clears the
            // whole mask.
            let set = !mask_ref.contains(match toggle {
                ParamToggle::ShareGroup => Permissions::MODIFY,
                _single_bit => mask,
            });
            *mask_ref = if set {
                mask_ref.union(mask)
            } else {
                mask_ref.difference(mask)
            };
            snapshot.shown = None;
            commands.write(SlCommand(Command::SetObjectPermissions {
                local_ids: vec![primary_scoped],
                field,
                set,
                mask,
            }));
            // Re-request the properties so the simulator's clamped masks
            // (e.g. a no-transfer object refusing copy changes) replace the
            // local echo.
            commands.write(SlCommand(Command::RequestObjectProperties {
                local_ids: vec![primary_scoped],
            }));
        }
        ParamToggle::Flexi => {
            // Only a plain linear-path prim can be flexible (the reference's
            // `canBeFlexible`).
            if data.pcode != pcode::PRIMITIVE || data.extra.sculpt.is_some() {
                return;
            }
            let shape = PrimShapeFloat::from_params(&data.shape);
            let enabling = data.extra.flexible.is_none();
            if enabling && !matches!(shape.path_curve, PathCurve::Line | PathCurve::Flexible) {
                return;
            }
            let mut extra = data.extra.clone();
            let mut new_shape = data.shape;
            if enabling {
                extra.flexible = Some(FLEXI_DEFAULTS);
                new_shape.path_curve = PathCurve::Flexible.to_byte();
            } else {
                extra.flexible = None;
                if shape.path_curve == PathCurve::Flexible {
                    new_shape.path_curve = PathCurve::Line.to_byte();
                }
            }
            objects.apply_local_extra_edit(&primary_scoped, extra.clone());
            snapshot.shown = None;
            commands.write(SlCommand(Command::SetObjectExtraParams {
                local_id: primary_scoped,
                params: extra,
            }));
            // The reference couples the flexi toggle with a shape update
            // (LINE <-> FLEXIBLE path curve).
            if new_shape.path_curve != data.shape.path_curve {
                commands.write(SlCommand(Command::SetObjectShape {
                    local_id: primary_scoped,
                    shape: new_shape,
                }));
            }
        }
        ParamToggle::Light => {
            // Only a volume prim can be a light (the reference's gate);
            // sculpts qualify.
            if data.pcode != pcode::PRIMITIVE {
                return;
            }
            let mut extra = data.extra.clone();
            if extra.light.take().is_none() {
                extra.light = Some(LIGHT_DEFAULTS);
            }
            objects.apply_local_extra_edit(&primary_scoped, extra.clone());
            snapshot.shown = None;
            commands.write(SlCommand(Command::SetObjectExtraParams {
                local_id: primary_scoped,
                params: extra,
            }));
        }
        ParamToggle::AnimatedMesh => {
            // The flag lives on the linkset root, which the gate made the
            // primary; the block stays in use with the bit cleared, as the
            // reference's `setExtendedMeshFlags` leaves it.
            let flags = data.extra.extended_mesh.map_or(0, |mesh| mesh.flags);
            let mut extra = data.extra.clone();
            extra.extended_mesh = Some(ExtendedMesh {
                flags: flags ^ ANIMATED_MESH_ENABLED_FLAG,
            });
            objects.apply_local_extra_edit(&primary_scoped, extra.clone());
            snapshot.shown = None;
            commands.write(SlCommand(Command::SetObjectExtraParams {
                local_id: primary_scoped,
                params: extra,
            }));
        }
        ParamToggle::ReflectionProbe => {
            if data.pcode != pcode::PRIMITIVE {
                return;
            }
            // The tick goes back to what the object says until it changes.
            snapshot.shown = None;
            if data.extra.reflection_probe.is_none() {
                // Ask first; the answer makes it a probe
                // (`answer_probe_confirmations`).
                pending_probe.0 = Some(primary_scoped);
                notify.write(ShowNotification::new(REFLECTION_PROBE_APPLIED.name()));
                return;
            }
            let mut extra = data.extra.clone();
            extra.reflection_probe = None;
            objects.apply_local_extra_edit(&primary_scoped, extra.clone());
            commands.write(SlCommand(Command::SetObjectExtraParams {
                local_id: primary_scoped,
                params: extra,
            }));
            // A probe made phantom inside a linkset would leave the linkset
            // phantom: the reference takes the flag off again there.
            let in_linkset = objects.linkset_prim_count(
                &objects
                    .linkset_root_of(&primary_scoped)
                    .unwrap_or(primary_scoped),
            ) > 1;
            if data.update_flags & FLAGS_PHANTOM != 0 && in_linkset {
                let flags = data.update_flags & !FLAGS_PHANTOM;
                objects.apply_local_flag_edit(&primary_scoped, FLAGS_PHANTOM, false);
                commands.write(SlCommand(Command::SetObjectFlags {
                    local_id: primary_scoped,
                    flags: object_flag_settings(flags),
                    physics: None,
                }));
            }
        }
        ParamToggle::ProbeDynamic => {
            let on = !data
                .extra
                .reflection_probe
                .is_some_and(|probe| probe.flags.contains(ReflectionProbeFlags::DYNAMIC));
            // The Dynamic flag is not the volume type: no reshape can follow.
            let _volume = commit_probe_change(
                &mut objects,
                &mut snapshot,
                &mut commands,
                primary_scoped,
                ProbeChange::Dynamic(on),
            );
        }
    }
}

/// The observer every [`ParamCycle`] button runs on press: advance to the
/// next entry and send the corresponding message (the cycle is read off the
/// pressed button's component).
fn handle_cycle_press(
    press: On<PointerPress>,
    cycles: Query<&ParamCycle>,
    fields: Query<(&ParamField, &EditableText)>,
    edit: Option<ParamEdit>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    let Ok(&cycle) = cycles.get(press.entity) else {
        return;
    };
    let Some(ParamEdit {
        selection,
        mut objects,
        mut snapshot,
        mut commands,
        mut physics,
        ..
    }) = edit
    else {
        return;
    };
    let Some((primary_scoped, primary_full)) = selection
        .primary()
        .map(|primary| (primary.scoped, primary.full))
    else {
        return;
    };
    let Some(data) = owned_edit_data(&objects, &primary_scoped) else {
        return;
    };
    match cycle {
        ParamCycle::Material => {
            let next = next_material(Material::from_code(data.material));
            objects.apply_local_material_edit(&primary_scoped, next.to_code());
            // The material sets the prim's physics material too; the reference
            // shows the table's values at once (`onCommitMaterial`), as
            // OpenSim sends no new record for it (`SceneObjectPart.Material`
            // resets the friction and restitution and pushes nothing).
            if let Some(physics) = physics.as_deref_mut()
                && let Some(current) = physics.get(&primary_full).copied()
            {
                physics.apply_local_edit(
                    primary_full,
                    material_physics(next, current.physics_shape_type),
                );
            }
            snapshot.shown = None;
            commands.write(SlCommand(Command::SetObjectMaterial {
                local_id: primary_scoped,
                material: next,
            }));
        }
        ParamCycle::PrimType | ParamCycle::HoleType => {
            if data.pcode != pcode::PRIMITIVE {
                return;
            }
            let float_shape = PrimShapeFloat::from_params(&data.shape);
            let current_type = PrimTypeUi::classify(
                &float_shape,
                data.extra.sculpt.map(|sculpt| sculpt.sculpt_type),
            );
            if !current_type.shape_editable() {
                return;
            }
            let (new_type, hole) = match cycle {
                ParamCycle::PrimType => (
                    current_type.next(),
                    HoleType::from_byte(data.shape.profile_curve),
                ),
                _hole => (
                    current_type,
                    next_hole_type(HoleType::from_byte(data.shape.profile_curve)),
                ),
            };
            let flexible = data.extra.flexible.is_some();
            let field_value = |wanted: ParamField| -> Option<f32> {
                fields.iter().find_map(|(field, editor)| {
                    (*field == wanted)
                        .then(|| parse_numeric(wanted.input_kind(), &editor.value().to_string()))
                        .flatten()
                })
            };
            // The displayed values are reinterpreted under the NEW type (the
            // reference's `getVolumeParams` semantics), with the taper
            // inversion keyed off the OLD (displayed) type.
            let ui = collect_shape_ui(&field_value)
                .unwrap_or_else(|| shape_ui_from_data(&float_shape, current_type));
            let Some(shape) = shape_from_ui(&ui, new_type, current_type, hole, flexible) else {
                return;
            };
            snapshot.shown = None;
            commands.write(SlCommand(Command::SetObjectShape {
                local_id: primary_scoped,
                shape,
            }));
        }
    }
}

/// The observer every [`ParamAction`] button runs on press.
///
/// Its session half is read optionally, as the toggles' is: absent only in the
/// gallery / `ui_test` hosts.
fn handle_action_press(
    press: On<PointerPress>,
    actions: Query<&ParamAction>,
    session: Option<(
        Res<SelectionSet>,
        MessageWriter<SlCommand>,
        MessageWriter<OpenGroupPicker>,
    )>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    let Ok(&action) = actions.get(press.entity) else {
        return;
    };
    let Some((selection, mut commands, mut group_pickers)) = session else {
        return;
    };
    match action {
        // The agent's own groups only, and "none" among them: an object's group
        // may be cleared, but the simulator refuses one the owner is not in.
        // This replaces a cycle button that walked the memberships one press at
        // a time — usable with three groups, not with thirty.
        ParamAction::SetGroup => {
            group_pickers.write(OpenGroupPicker::new(press.entity, PICK_GROUP));
        }
        ParamAction::Deed => {
            let Some(primary) = selection.primary() else {
                return;
            };
            // Deeding needs the object's group (it becomes the owner); the
            // gate greys the button until one is set.
            let Some(group) = primary
                .properties
                .as_ref()
                .and_then(|properties| properties.group)
            else {
                return;
            };
            commands.write(SlCommand(Command::DeedObjectsToGroup {
                local_ids: vec![primary.scoped],
                group_id: group,
            }));
            commands.write(SlCommand(Command::RequestObjectProperties {
                local_ids: vec![primary.scoped],
            }));
        }
    }
}

/// Fold a group pick into the selected object's group and post it
/// (`ObjectGroup`), echoing it locally so the General tab's group line moves
/// before the simulator's `ObjectProperties` comes back.
///
/// The pick names the **Set… button** that asked, which is how a group picked
/// for some other surface is not applied to the selection.
fn apply_group_picks(
    mut picked: MessageReader<GroupPicked>,
    actions: Query<&ParamAction>,
    mut selection: ResMut<SelectionSet>,
    mut snapshot: ResMut<ShownSnapshot>,
    mut commands: MessageWriter<SlCommand>,
) {
    let frame: Vec<GroupPicked> = picked.read().cloned().collect();
    for event in &frame {
        let Ok(ParamAction::SetGroup) = actions.get(event.requester) else {
            continue;
        };
        let Some(primary_scoped) = selection.primary().map(|primary| primary.scoped) else {
            continue;
        };
        // The local echo is best-effort: `properties` is `None` until the
        // simulator's `ObjectProperties` reply lands, and an object selected a
        // moment ago may not have one yet. Making the *send* wait on it is how
        // the first cut of this silently did nothing — the picker answered, and
        // nothing left the viewer.
        if let Some(properties) = selection.primary_properties_mut() {
            properties.group = event.group;
        }
        snapshot.shown = None;
        commands.write(SlCommand(Command::SetObjectGroup {
            local_ids: vec![primary_scoped],
            group_id: event.group.unwrap_or_else(|| GroupKey::from(Uuid::nil())),
        }));
        commands.write(SlCommand(Command::RequestObjectProperties {
            local_ids: vec![primary_scoped],
        }));
    }
}

/// The [`ShapeUiValues`] the current shape *would* display under `prim_type`
/// — the fallback when a cycle commit finds an unparsable field.
fn shape_ui_from_data(shape: &PrimShapeFloat, prim_type: PrimTypeUi) -> ShapeUiValues {
    ShapeUiValues {
        cut_begin: shape_display_value(ParamField::CutBegin, shape, prim_type),
        cut_end: shape_display_value(ParamField::CutEnd, shape, prim_type),
        hollow_percent: shape_display_value(ParamField::Hollow, shape, prim_type),
        twist_begin_deg: shape_display_value(ParamField::TwistBegin, shape, prim_type),
        twist_end_deg: shape_display_value(ParamField::TwistEnd, shape, prim_type),
        scale_x: shape_display_value(ParamField::ScaleX, shape, prim_type),
        scale_y: shape_display_value(ParamField::ScaleY, shape, prim_type),
        shear_x: shape_display_value(ParamField::ShearX, shape, prim_type),
        shear_y: shape_display_value(ParamField::ShearY, shape, prim_type),
        adv_begin: shape_display_value(ParamField::AdvBegin, shape, prim_type),
        adv_end: shape_display_value(ParamField::AdvEnd, shape, prim_type),
        taper_x: shape_display_value(ParamField::TaperX, shape, prim_type),
        taper_y: shape_display_value(ParamField::TaperY, shape, prim_type),
        radius_offset: shape_display_value(ParamField::RadiusOffset, shape, prim_type),
        revolutions: shape_display_value(ParamField::Revolutions, shape, prim_type),
        skew: shape_display_value(ParamField::Skew, shape, prim_type),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FLEXI_DEFAULTS, LIGHT_DEFAULTS, ParamField, PrimTypeUi, ShapeUiValues, clamp_cut_pair,
        linear_byte_to_srgb, next_hole_type, next_material, quantize_cut_begin, quantize_cut_end,
        quantize_hollow, quantize_path_scale, quantize_revolutions, quantize_shear,
        quantize_signed, shape_display_value, shape_from_ui, srgb_to_linear_byte,
    };
    use crate::world_api::{
        AvatarState, FLAGS_CREATE_SELECTED, FLAGS_OBJECT_COPY, FLAGS_OBJECT_MODIFY,
        FLAGS_OBJECT_MOVE, FLAGS_OBJECT_YOU_OWNER, FLAGS_PHANTOM, FLAGS_TEMPORARY_ON_REZ,
        FLAGS_USE_PHYSICS, NameAlias,
    };
    use pretty_assertions::{assert_eq, assert_ne};
    use sl_client_bevy::{
        AgentKey, DisplayName, HoleType, Material, ObjectFlagSettings, PrimShapeFloat,
        PrimShapeParams, Uuid,
    };

    /// The reference's `FLAGS_OBJECT_ANY_OWNER` (`object_flags.h`), which both
    /// grids set on every owned object. The viewer reads nothing from it; the
    /// test needs it only because it is the bit the Phantom checkbox once read.
    const FLAGS_OBJECT_ANY_OWNER: u32 = 1 << 4;

    /// An owned, solid, permanent box as a simulator flags it: the owner bits,
    /// the agent-relative grants and the create-selected bit, and nothing
    /// physical, phantom or temporary.
    const OWNED_SOLID_BOX: u32 = FLAGS_OBJECT_ANY_OWNER
        | FLAGS_OBJECT_YOU_OWNER
        | FLAGS_OBJECT_MODIFY
        | FLAGS_OBJECT_COPY
        | FLAGS_OBJECT_MOVE
        | FLAGS_CREATE_SELECTED;

    /// Each Build-floater toggle changes its own field of the
    /// `ObjectFlagUpdate` and no other: an owned box made physical stays
    /// solid, made phantom becomes phantom, a phantom one made temporary stays
    /// phantom, and `CastsShadows` is never set
    /// (`viewer-build-phantom-flag-wrong-bit`).
    #[test]
    fn a_flag_toggle_changes_only_its_own_field() {
        assert_eq!(
            super::object_flag_settings(OWNED_SOLID_BOX),
            ObjectFlagSettings::default(),
            "an owned solid box reads as nothing set",
        );
        assert_eq!(
            super::object_flag_settings(OWNED_SOLID_BOX ^ FLAGS_USE_PHYSICS),
            ObjectFlagSettings {
                use_physics: true,
                ..ObjectFlagSettings::default()
            },
        );
        assert_eq!(
            super::object_flag_settings(OWNED_SOLID_BOX ^ FLAGS_PHANTOM),
            ObjectFlagSettings {
                is_phantom: true,
                ..ObjectFlagSettings::default()
            },
        );
        assert_eq!(
            super::object_flag_settings((OWNED_SOLID_BOX | FLAGS_PHANTOM) ^ FLAGS_TEMPORARY_ON_REZ),
            ObjectFlagSettings {
                is_temporary: true,
                is_phantom: true,
                ..ObjectFlagSettings::default()
            },
        );
    }

    /// The creator / owner line shows the name the rest of the viewer shows —
    /// the display name, and the user's own pseudonym over it — and asks for an
    /// unresolved one exactly once
    /// (`viewer-audit-display-name-accessor-sweep`).
    #[test]
    fn the_creator_line_shows_the_display_name() {
        let agent = AgentKey::from(Uuid::from_u128(0x7c));
        let mut avatars = AvatarState::default();

        // Unresolved: a provisional id fragment, and one queued request.
        let provisional = super::agent_label(agent, &mut avatars);
        assert_ne!(provisional, String::new());
        assert!(avatars.pending_name_requests.contains(&agent));
        avatars.pending_name_requests.clear();
        assert_eq!(super::agent_label(agent, &mut avatars), provisional);
        assert!(avatars.pending_name_requests.is_empty());

        assert!(avatars.merge_display_name_record(&DisplayName {
            id: agent,
            username: "marina.vector".to_owned(),
            display_name: "Marina".to_owned(),
            legacy_first_name: "Marina".to_owned(),
            legacy_last_name: "Vector".to_owned(),
            ..DisplayName::default()
        }));
        assert_eq!(super::agent_label(agent, &mut avatars), "Marina");

        avatars.set_name_aliases(
            [(agent, NameAlias::Pseudonym("Skipper".to_owned()))]
                .into_iter()
                .collect(),
        );
        assert_eq!(super::agent_label(agent, &mut avatars), "Skipper");
    }

    /// Everything the General tab reads off the simulator's record of the
    /// selection waits for that record; what an object update says does not.
    /// A select of an avatar, or of a local id the region does not have, is
    /// never answered on either grid (`object-select-scene`,
    /// `object-properties`), and a name field left live over a record that
    /// never came would commit a blank name.
    #[test]
    fn the_record_gates_what_is_read_off_it() {
        use super::{ParamGate, ParamToggle, toggle_gate};
        assert_eq!(ParamField::Name.gate(), ParamGate::Record);
        assert_eq!(ParamField::Description.gate(), ParamGate::Record);
        for toggle in [
            ParamToggle::NextModify,
            ParamToggle::NextCopy,
            ParamToggle::NextTransfer,
            ParamToggle::ShareGroup,
            ParamToggle::AnyoneMove,
            ParamToggle::AnyoneCopy,
        ] {
            assert_eq!(toggle_gate(toggle), ParamGate::Record, "{toggle:?}");
        }
        for toggle in [
            ParamToggle::Physical,
            ParamToggle::Temporary,
            ParamToggle::Phantom,
        ] {
            assert_eq!(toggle_gate(toggle), ParamGate::Selection, "{toggle:?}");
        }
    }

    /// A default (unit-box-like) quantized shape.
    fn box_params() -> PrimShapeParams {
        PrimShapeParams {
            // LL_PCODE_PATH_LINE / LL_PCODE_PROFILE_SQUARE.
            path_curve: 0x10,
            profile_curve: 0x01,
            path_begin: 0,
            path_end: 0,
            path_scale_x: 100,
            path_scale_y: 100,
            ..PrimShapeParams::default()
        }
    }

    /// The display values a default box shows: full cut, no hollow, no twist,
    /// zero displayed taper (`1 − ratio` with ratio 1).
    #[test]
    fn box_display_values() {
        let shape = PrimShapeFloat::from_params(&box_params());
        let prim_type = PrimTypeUi::classify(&shape, None);
        assert_eq!(prim_type, PrimTypeUi::Box);
        let value = |field| shape_display_value(field, &shape, prim_type);
        assert!((value(ParamField::CutBegin)).abs() < 1.0e-6);
        assert!((value(ParamField::CutEnd) - 1.0).abs() < 1.0e-6);
        assert!((value(ParamField::Hollow)).abs() < 1.0e-6);
        assert!((value(ParamField::ScaleX)).abs() < 1.0e-6);
        assert!((value(ParamField::ScaleY)).abs() < 1.0e-6);
    }

    /// Quantize ∘ dequantize is the identity on the wire grid: a shape built
    /// from its own display values round-trips exactly.
    #[test]
    fn shape_round_trip() {
        let mut params = box_params();
        params.path_begin = 5000;
        params.path_end = 5000;
        params.profile_begin = 2500;
        params.profile_end = 10000;
        params.profile_hollow = 20000;
        params.path_twist = 25;
        params.path_twist_begin = -50;
        params.path_scale_x = 150;
        params.path_scale_y = 50;
        params.path_shear_x = 30;
        params.path_shear_y = (-20_i8).cast_unsigned();
        let shape = PrimShapeFloat::from_params(&params);
        let prim_type = PrimTypeUi::classify(&shape, None);
        let ui = super::shape_ui_from_data(&shape, prim_type);
        let Some(rebuilt) = shape_from_ui(&ui, prim_type, prim_type, HoleType::Same, false) else {
            unreachable!("a box is shape-editable")
        };
        assert_eq!(rebuilt, params);
    }

    /// A torus round-trips through the S/T-flipped display too.
    #[test]
    fn torus_round_trip() {
        let params = PrimShapeParams {
            // LL_PCODE_PATH_CIRCLE / LL_PCODE_PROFILE_CIRCLE.
            path_curve: 0x20,
            profile_curve: 0x00,
            path_begin: 2500,
            path_end: 5000,
            profile_begin: 5000,
            profile_end: 2500,
            profile_hollow: 10000,
            // Hole size 0.25 / 0.25.
            path_scale_x: 175,
            path_scale_y: 175,
            path_twist: 50,
            path_twist_begin: -25,
            path_radius_offset: 30,
            path_taper_x: -40,
            path_taper_y: 40,
            path_revolutions: 100,
            path_skew: 20,
            ..PrimShapeParams::default()
        };
        let shape = PrimShapeFloat::from_params(&params);
        let prim_type = PrimTypeUi::classify(&shape, None);
        assert_eq!(prim_type, PrimTypeUi::Torus);
        let ui = super::shape_ui_from_data(&shape, prim_type);
        // The torus "Path Cut" row must carry the *path* begin/end.
        assert!((ui.cut_begin - shape.path_begin).abs() < 1.0e-6);
        assert!((ui.adv_begin - shape.profile_begin).abs() < 1.0e-6);
        let Some(rebuilt) = shape_from_ui(&ui, prim_type, prim_type, HoleType::Same, false) else {
            unreachable!("a torus is shape-editable")
        };
        assert_eq!(rebuilt, params);
    }

    /// The classification matches the reference's `getState` table, including
    /// the sphere-vs-torus `path_scale_y > 0.75` split and the sculpt / mesh
    /// override.
    #[test]
    fn classification_matches_reference() {
        let classify = |path: u8, profile: u8, scale_y: u8| {
            let params = PrimShapeParams {
                path_curve: path,
                profile_curve: profile,
                path_scale_y: scale_y,
                ..PrimShapeParams::default()
            };
            PrimTypeUi::classify(&PrimShapeFloat::from_params(&params), None)
        };
        assert_eq!(classify(0x10, 0x01, 100), PrimTypeUi::Box);
        assert_eq!(classify(0x10, 0x00, 100), PrimTypeUi::Cylinder);
        assert_eq!(classify(0x10, 0x03, 100), PrimTypeUi::Prism);
        // Flexible path counts as linear.
        assert_eq!(classify(0x80, 0x00, 100), PrimTypeUi::Cylinder);
        assert_eq!(classify(0x20, 0x05, 100), PrimTypeUi::Sphere);
        // Circle path + circle profile splits on the dequantized scale_y:
        // raw 100 → 1.0 (> 0.75, a squashed sphere), raw 175 → 0.25 (torus).
        assert_eq!(classify(0x20, 0x00, 100), PrimTypeUi::Sphere);
        assert_eq!(classify(0x20, 0x00, 175), PrimTypeUi::Torus);
        assert_eq!(classify(0x20, 0x01, 175), PrimTypeUi::Tube);
        assert_eq!(classify(0x20, 0x03, 175), PrimTypeUi::Ring);
        assert_eq!(classify(0x30, 0x00, 100), PrimTypeUi::Sphere);
        // The test path has no entry the combo can show; box is the fallback.
        assert_eq!(classify(0x40, 0x01, 100), PrimTypeUi::Box);
        // A sculpt / mesh block overrides the curve classification.
        let box_shape = PrimShapeFloat::from_params(&box_params());
        assert_eq!(
            PrimTypeUi::classify(&box_shape, Some(1)),
            PrimTypeUi::Sculpt
        );
        assert_eq!(PrimTypeUi::classify(&box_shape, Some(5)), PrimTypeUi::Mesh);
    }

    /// Switching type applies the reference's per-type curve bytes, and the
    /// box-family taper inversion keys off the previously displayed type.
    #[test]
    fn type_switch_defaults() {
        // A box displaying taper 0.25 (ratio 0.75) switched to a torus: the
        // ratio must be un-inverted with the *box* convention, then clamped
        // into the torus hole-size range.
        let ui = ShapeUiValues {
            cut_begin: 0.0,
            cut_end: 1.0,
            hollow_percent: 0.0,
            twist_begin_deg: 0.0,
            twist_end_deg: 0.0,
            scale_x: 0.25,
            scale_y: 0.8,
            shear_x: 0.0,
            shear_y: 0.0,
            adv_begin: 0.0,
            adv_end: 1.0,
            taper_x: 0.0,
            taper_y: 0.0,
            radius_offset: 0.0,
            revolutions: 1.0,
            skew: 0.0,
        };
        let Some(torus) = shape_from_ui(
            &ui,
            PrimTypeUi::Torus,
            PrimTypeUi::Box,
            HoleType::Same,
            false,
        ) else {
            unreachable!("a torus is buildable")
        };
        assert_eq!(torus.path_curve, 0x20);
        assert_eq!(torus.profile_curve, 0x00);
        // 1 − 0.25 = 0.75 hole X; 1 − 0.8 = 0.2 hole Y (both in range).
        assert_eq!(torus.path_scale_x, 125);
        assert_eq!(torus.path_scale_y, 180);
        // The sculpt / mesh types build nothing.
        assert!(
            shape_from_ui(
                &ui,
                PrimTypeUi::Mesh,
                PrimTypeUi::Box,
                HoleType::Same,
                false
            )
            .is_none()
        );
    }

    /// The hollow-shape nibble rides the profile byte.
    #[test]
    fn hole_type_nibble() {
        let ui =
            super::shape_ui_from_data(&PrimShapeFloat::from_params(&box_params()), PrimTypeUi::Box);
        let Some(shape) = shape_from_ui(
            &ui,
            PrimTypeUi::Box,
            PrimTypeUi::Box,
            HoleType::Square,
            false,
        ) else {
            unreachable!("a box is buildable")
        };
        assert_eq!(shape.profile_curve, 0x21);
        assert_eq!(next_hole_type(HoleType::Same), HoleType::Circle);
        assert_eq!(next_hole_type(HoleType::Triangle), HoleType::Same);
    }

    /// The quantizers are the exact inverses of `sl-prim`'s dequantization
    /// formulas.
    #[test]
    fn quantizer_inverses() {
        assert_eq!(quantize_cut_begin(0.1), 5000);
        assert_eq!(quantize_cut_end(0.9), 5000);
        assert_eq!(quantize_hollow(0.4), 20000);
        // Ratio 1.0 → raw 100; ratio 0.25 → raw 175.
        assert_eq!(quantize_path_scale(1.0), 100);
        assert_eq!(quantize_path_scale(0.25), 175);
        assert_eq!(quantize_signed(-0.5), -50);
        assert_eq!(quantize_shear(-0.2), (-20_i8).cast_unsigned());
        // Revolutions 1.0 → 0; 2.5 → 100.
        assert_eq!(quantize_revolutions(1.0), 0);
        assert_eq!(quantize_revolutions(2.5), 100);
    }

    /// The cut clamp keeps the reference's minimum 0.02 slice.
    #[test]
    fn cut_gap_clamped() {
        let (begin, end) = clamp_cut_pair(0.99, 1.0);
        assert!((begin - 0.98).abs() < 1.0e-6);
        assert!((end - 1.0).abs() < 1.0e-6);
        let (begin, end) = clamp_cut_pair(0.5, 0.3);
        assert!((begin - 0.28).abs() < 1.0e-5);
        assert!((end - 0.3).abs() < 1.0e-6);
    }

    /// The one-decimal sRGB display round-trips every linear wire byte: an
    /// unedited colour channel commits back to the byte it displayed.
    #[test]
    fn srgb_round_trip() {
        for byte in 0_u16..=255 {
            let Ok(byte) = u8::try_from(byte) else {
                unreachable!("the loop range is bounded to bytes")
            };
            let displayed = ParamField::LightRed.format(linear_byte_to_srgb(byte));
            let Ok(parsed) = displayed.parse::<f32>() else {
                unreachable!("the display is a plain decimal")
            };
            assert_eq!(srgb_to_linear_byte(parsed), byte, "display {displayed}");
        }
    }

    /// The material cycle covers the reference combo (and skips the legacy
    /// light material).
    #[test]
    fn material_cycle() {
        let mut material = Material::Stone;
        let mut seen = vec![material];
        for _step in 0..6 {
            material = next_material(material);
            seen.push(material);
        }
        assert_eq!(next_material(material), Material::Stone);
        assert!(!seen.contains(&Material::Light));
        assert_eq!(next_material(Material::Light), Material::Stone);
    }

    /// The enable defaults match the reference's seeds.
    #[test]
    fn feature_defaults() {
        assert_eq!(FLEXI_DEFAULTS.softness, 2);
        assert!((FLEXI_DEFAULTS.gravity - 0.3).abs() < 1.0e-6);
        assert!((FLEXI_DEFAULTS.air_friction - 2.0).abs() < 1.0e-6);
        assert!((FLEXI_DEFAULTS.tension - 1.0).abs() < 1.0e-6);
        assert_eq!(LIGHT_DEFAULTS.color, [255, 255, 255, 255]);
        assert!((LIGHT_DEFAULTS.radius - 10.0).abs() < 1.0e-6);
        assert!((LIGHT_DEFAULTS.falloff - 0.75).abs() < 1.0e-6);
    }

    /// A reshape target: a tapered, hollow box with a PBR material on one
    /// face, two opaque faces, and a 2 × 3 × 4 m size.
    fn probe_target(phantom: bool, pbr: bool) -> super::ProbeVolumeTarget {
        use sl_client_bevy::{
            CircuitId, ObjectExtraParams, ObjectKey, RegionLocalObjectId, RenderMaterialRef,
            ScopedObjectId, TextureFace, TextureKey,
        };
        let mut extra = ObjectExtraParams::default();
        if pbr {
            extra.render_material = vec![RenderMaterialRef {
                face: 0,
                material_id: Uuid::from_u128(0xa1),
            }];
        }
        super::ProbeVolumeTarget {
            scoped: ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId(7)),
            full: ObjectKey::from(Uuid::from_u128(0x77)),
            data: super::OwnedEditData {
                pcode: sl_client_bevy::pcode::PRIMITIVE,
                shape: PrimShapeParams {
                    profile_hollow: 20_000,
                    path_scale_x: 150,
                    ..box_params()
                },
                material: Material::Wood.to_code(),
                update_flags: OWNED_SOLID_BOX | if phantom { FLAGS_PHANTOM } else { 0 },
                extra,
                scale: bevy::math::Vec3::new(2.0, 3.0, 4.0),
            },
            faces: vec![TextureFace::new(TextureKey::from(Uuid::from_u128(0xf0))); 2],
            media_url: Some("https://example.invalid/media".to_owned()),
        }
    }

    /// Making the volume match the probe sends, in the reference's order, the
    /// phantom flag (unless already phantom), the PBR material cleared off
    /// every face (only where one is on), every face transparent with its
    /// media URL kept, and a fresh box — tapered and hollow no more.
    #[test]
    fn a_new_probe_is_made_phantom_transparent_and_a_plain_box() -> Result<(), String> {
        use sl_client_bevy::Command;
        let target = probe_target(false, true);
        let sent = super::probe_volume_commands(&target, true, false);
        let [
            Command::SetObjectFlags { flags, .. },
            Command::ModifyMaterialParams { updates },
            Command::SetObjectImage {
                texture_entry,
                media_url,
                ..
            },
            Command::SetObjectShape { shape, .. },
        ] = sent.as_slice()
        else {
            return Err(format!("unexpected sends: {sent:#?}"));
        };
        assert!(flags.is_phantom && !flags.use_physics && !flags.is_temporary);
        assert_eq!(updates.len(), 1);
        assert_eq!(updates.first().map(|update| update.side), Some(-1));
        assert_eq!(
            updates.first().and_then(|update| update.asset_id),
            Some(Uuid::nil())
        );
        assert!(
            texture_entry
                .faces
                .iter()
                .all(|face| face.color.get(3) == Some(&0))
        );
        assert_eq!(texture_entry.faces.len(), 2);
        assert_eq!(media_url.as_deref(), Some("https://example.invalid/media"));
        assert_eq!(*shape, super::probe_volume_shape(true));
        let float = PrimShapeFloat::from_params(shape);
        assert_eq!(PrimTypeUi::classify(&float, None), PrimTypeUi::Box);
        assert!(float.hollow.abs() < 1.0e-6);
        assert!((float.path_scale_x - 1.0).abs() < 1.0e-6);

        // Already phantom and without a PBR material: neither is re-sent.
        let plain = probe_target(true, false);
        let sent = super::probe_volume_commands(&plain, true, false);
        assert!(
            matches!(
                sent.as_slice(),
                [
                    Command::SetObjectImage { .. },
                    Command::SetObjectShape { .. }
                ]
            ),
            "{sent:#?}"
        );
        Ok(())
    }

    /// A volume change to a sphere also makes the prim as deep and tall as it
    /// is wide (its X size, as the reference's `onCommitProbe` does), and the
    /// fresh sphere classifies as one.
    #[test]
    fn a_probe_turned_sphere_takes_its_width_on_every_axis() -> Result<(), String> {
        use sl_client_bevy::Command;
        let target = probe_target(true, false);
        let sent = super::probe_volume_commands(&target, false, true);
        let [
            Command::SetObjectImage { .. },
            Command::UpdateObject { transform, .. },
            Command::SetObjectShape { shape, .. },
        ] = sent.as_slice()
        else {
            return Err(format!("unexpected sends: {sent:#?}"));
        };
        let scale = transform
            .scale
            .as_ref()
            .map(|scale| [scale.x, scale.y, scale.z]);
        assert_eq!(scale, Some([2.0, 2.0, 2.0]));
        assert!(transform.position.is_none() && transform.rotation.is_none());
        let float = PrimShapeFloat::from_params(shape);
        assert_eq!(PrimTypeUi::classify(&float, None), PrimTypeUi::Sphere);
        // A new probe is never resized, sphere or not.
        let fresh = super::probe_volume_commands(&target, false, false);
        assert!(
            !fresh
                .iter()
                .any(|command| matches!(command, Command::UpdateObject { .. }))
        );
        Ok(())
    }

    /// The probe combos read their entry back off the flags they wrote, and
    /// one entry past the end edits nothing.
    #[test]
    fn a_probe_combo_reads_back_what_it_wrote() -> Result<(), String> {
        use super::ParamCombo;
        use crate::edit_probe::{PROBE_DEFAULTS, apply_probe_change};
        for combo in [ParamCombo::ProbeVolume, ParamCombo::ProbeUpdate] {
            let entries = combo.label_keys().len();
            for index in 0..entries {
                let change = combo.change(index);
                let Some(change) = change else {
                    return Err(format!("{combo:?} entry {index} edits nothing"));
                };
                let probe = apply_probe_change(PROBE_DEFAULTS, change);
                assert_eq!(combo.active(probe.flags), index, "{combo:?} entry {index}");
            }
            assert_eq!(combo.change(entries), None);
        }
        Ok(())
    }

    /// While realtime mirrors are on the Update Type combo shows and the
    /// Dynamic checkbox does not, and the other way round while they are off;
    /// the rest of the Features tab shows either way.
    #[test]
    fn the_probe_update_controls_swap_on_the_mirror_setting() {
        use super::FeatureRows;
        assert!(FeatureRows::ProbeUpdate.shown(true, true));
        assert!(!FeatureRows::ProbeDynamic.shown(true, true));
        assert!(!FeatureRows::ProbeUpdate.shown(false, true));
        assert!(FeatureRows::ProbeDynamic.shown(false, true));
        for rows in [
            FeatureRows::Flexi,
            FeatureRows::Light,
            FeatureRows::Spot,
            FeatureRows::Probe,
        ] {
            assert!(
                rows.shown(true, true) && rows.shown(false, false),
                "{rows:?}"
            );
        }
    }

    /// The physics block shows exactly where the region announced the
    /// physics shape types it accepts (`LLPanelVolume::refresh`), whatever
    /// the mirror setting.
    #[test]
    fn the_physics_block_shows_where_the_region_lists_physics_shapes() {
        use super::FeatureRows;
        assert!(FeatureRows::Physics.shown(true, true));
        assert!(FeatureRows::Physics.shown(false, true));
        assert!(!FeatureRows::Physics.shown(true, false));
        assert!(!FeatureRows::Physics.shown(false, false));
    }

    /// A physics spinner's edit changes its own field of the record and no
    /// other, clamped to the reference spinner's range; a field outside the
    /// block and a value that is no number change nothing.
    #[test]
    fn a_physics_edit_changes_only_its_own_field_within_range() -> Result<(), String> {
        use super::{ParamField, PhysicsShapeType, material_physics, physics_with};
        let wood = material_physics(sl_client_bevy::Material::Wood, PhysicsShapeType::Prim);
        let edited = physics_with(wood, ParamField::PhysicsFriction, 2.5)
            .ok_or("friction is a physics field")?;
        assert_eq!(
            edited,
            sl_client_bevy::ObjectPhysicsData {
                friction: 2.5,
                ..wood
            }
        );
        let heavy = physics_with(wood, ParamField::PhysicsDensity, 1.0e9)
            .ok_or("density is a physics field")?;
        assert!((heavy.density - 22_587.0).abs() < f32::EPSILON, "{heavy:?}");
        let floating = physics_with(wood, ParamField::PhysicsGravity, -5.0)
            .ok_or("gravity is a physics field")?;
        assert!(
            (floating.gravity_multiplier + 1.0).abs() < f32::EPSILON,
            "{floating:?}"
        );
        let bouncy = physics_with(wood, ParamField::PhysicsRestitution, 0.9)
            .ok_or("restitution is a physics field")?;
        assert!(
            (bouncy.restitution - 0.9).abs() < f32::EPSILON,
            "{bouncy:?}"
        );
        assert_eq!(physics_with(wood, ParamField::FlexGravity, 1.0), None);
        assert_eq!(
            physics_with(wood, ParamField::PhysicsFriction, f32::NAN),
            None
        );
        Ok(())
    }

    /// A physics edit goes out as an `ObjectFlagUpdate` carrying the prim's
    /// own flags unchanged beside the whole new record (OpenSim reads only
    /// the record when one is there), and the record is the prim's at once.
    #[test]
    fn a_physics_edit_sends_the_record_beside_the_prims_own_flags() -> Result<(), String> {
        use super::{
            ObjectPhysicsShapes, PhysicsEdit, PhysicsShapeType, ShownSnapshot, material_physics,
            send_physics_edit,
        };
        use bevy::ecs::message::Messages;
        use bevy::ecs::system::RunSystemOnce as _;
        use bevy::prelude::{App, MessageWriter, ResMut};
        use sl_client_bevy::{
            CircuitId, Command, ObjectKey, RegionLocalObjectId, ScopedObjectId, SlCommand,
        };
        let full = ObjectKey::from(Uuid::from_u128(0x77));
        let edit = PhysicsEdit {
            scoped: ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId(7)),
            full,
            update_flags: OWNED_SOLID_BOX | FLAGS_PHANTOM,
            physics: material_physics(Material::Rubber, PhysicsShapeType::ConvexHull),
        };
        let mut app = App::new();
        app.add_message::<SlCommand>()
            .init_resource::<ObjectPhysicsShapes>()
            .init_resource::<ShownSnapshot>();
        app.world_mut()
            .run_system_once(
                move |mut physics: ResMut<ObjectPhysicsShapes>,
                      mut snapshot: ResMut<ShownSnapshot>,
                      mut commands: MessageWriter<SlCommand>| {
                    send_physics_edit(&mut physics, &mut snapshot, &mut commands, edit);
                },
            )
            .map_err(|error| error.to_string())?;
        let sent: Vec<Command> = app
            .world_mut()
            .resource_mut::<Messages<SlCommand>>()
            .drain()
            .map(|command| command.0)
            .collect();
        let [
            Command::SetObjectFlags {
                local_id,
                flags,
                physics: Some(physics),
            },
        ] = sent.as_slice()
        else {
            return Err(format!("unexpected sends: {sent:#?}"));
        };
        assert_eq!(*local_id, edit.scoped);
        assert!(flags.is_phantom && !flags.use_physics && !flags.is_temporary);
        assert_eq!(*physics, edit.physics);
        assert_eq!(
            app.world().resource::<ObjectPhysicsShapes>().get(&full),
            Some(&edit.physics)
        );
        Ok(())
    }

    /// The material's physics are `LLMaterialTable`'s: rubber grips and
    /// bounces, glass slides, and every material keeps the default gravity
    /// and density and the prim's shape type.
    #[test]
    fn a_material_sets_the_reference_tables_physics() {
        use super::{PhysicsShapeType, material_physics};
        use sl_client_bevy::Material;
        let rubber = material_physics(Material::Rubber, PhysicsShapeType::ConvexHull);
        assert_eq!(rubber.physics_shape_type, PhysicsShapeType::ConvexHull);
        assert!((rubber.friction - 0.9).abs() < f32::EPSILON);
        assert!((rubber.restitution - 0.9).abs() < f32::EPSILON);
        let glass = material_physics(Material::Glass, PhysicsShapeType::Prim);
        assert!((glass.friction - 0.2).abs() < f32::EPSILON);
        assert!((glass.restitution - 0.7).abs() < f32::EPSILON);
        for material in [Material::Stone, Material::Metal, Material::Flesh] {
            let physics = material_physics(material, PhysicsShapeType::Prim);
            assert!((physics.density - 1000.0).abs() < f32::EPSILON);
            assert!((physics.gravity_multiplier - 1.0).abs() < f32::EPSILON);
        }
    }

    /// The shape combo reads a record's shape back as the entry that sets it,
    /// shows an unknown byte as Prim, and refuses Prim for a mesh without a
    /// physics shape and any entry the region does not accept.
    #[test]
    fn the_physics_shape_combo_offers_what_the_prim_and_region_allow() {
        use super::{
            ComboRow, PHYSICS_SHAPE_ENTRIES, PhysicsShapeType, PhysicsShapeTypes,
            physics_shape_index, physics_shape_rows,
        };
        for (index, shape) in PHYSICS_SHAPE_ENTRIES.iter().enumerate() {
            assert_eq!(physics_shape_index(*shape), index);
        }
        assert_eq!(physics_shape_index(PhysicsShapeType::Other(9)), 1);
        let all = PhysicsShapeTypes {
            convex: true,
            none: true,
            prim: true,
        };
        assert_eq!(
            physics_shape_rows(Some(all), true),
            vec![ComboRow::Selectable; 3]
        );
        assert_eq!(
            physics_shape_rows(Some(all), false),
            vec![
                ComboRow::Selectable,
                ComboRow::Disabled,
                ComboRow::Selectable
            ]
        );
        assert_eq!(
            physics_shape_rows(Some(PhysicsShapeTypes { none: false, ..all }), true),
            vec![
                ComboRow::Disabled,
                ComboRow::Selectable,
                ComboRow::Selectable
            ]
        );
    }

    /// The probe's controls are gated as the reference's `getState` gates
    /// them: the toggle on a single volume, the update controls on a probe,
    /// the volume type and spinners on a probe that is no mirror.
    #[test]
    fn the_probe_controls_have_their_own_gates() {
        use super::{ParamCombo, ParamGate, ParamToggle, toggle_gate};
        assert_eq!(
            toggle_gate(ParamToggle::ReflectionProbe),
            ParamGate::ProbeToggle
        );
        assert_eq!(
            toggle_gate(ParamToggle::ProbeDynamic),
            ParamGate::ProbeFields
        );
        assert_eq!(
            toggle_gate(ParamToggle::AnimatedMesh),
            ParamGate::AnimeshToggle
        );
        assert_eq!(ParamCombo::ProbeUpdate.gate(), ParamGate::ProbeFields);
        assert_eq!(ParamCombo::ProbeVolume.gate(), ParamGate::ProbeShapeFields);
        assert_eq!(
            ParamField::ProbeAmbiance.gate(),
            ParamGate::ProbeShapeFields
        );
        assert_eq!(
            ParamField::ProbeNearClip.gate(),
            ParamGate::ProbeShapeFields
        );
    }
}
