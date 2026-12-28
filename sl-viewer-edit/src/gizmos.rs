//! The transform gizmos (`viewer-transform-gizmos`): interactive move /
//! rotate / stretch manipulators for the selected objects
//! ([`crate::edit_selection`]), with grid snapping and world / local grid
//! frames, pushing edits to the simulator as `MultipleObjectUpdate`
//! ([`Command::UpdateObject`]).
//!
//! # Model
//!
//! - While the build tool is active with a non-empty selection, a **gizmo
//!   rig** sits at the selection pivot, oriented to the grid frame
//!   ([`crate::world_api::GridFrame`]) and scaled each frame to a constant
//!   on-screen size. The active tool ([`crate::world_api::EditTool`]) picks
//!   the handles: two-headed axis arrows + planar pads (move), axis rings
//!   (rotate), face + corner cubes (stretch).
//! - The rig renders through its **own overlay camera** (a child of the main
//!   camera on `EDIT_GIZMO_RENDER_LAYER`, drawn between the world and the
//!   HUD) so handles are never occluded by scene geometry, the reference's
//!   always-on-top manipulator rendering.
//! - **Dragging** intersects the mouse ray with the reference viewer's drag
//!   geometry ([`crate::edit_math`]): a camera-facing plane through the drag
//!   axis (translate), the ring plane (rotate), or the handle's line
//!   (stretch). Edits apply to the scene immediately (the local echo the
//!   reference performs with `setPosition` / `setRotation`) and are sent on
//!   release — except a stretch, which also streams at the reference's 10 Hz
//!   while dragging. Snapping quantises translate coordinates and stretch
//!   extents to the grid unit and rotations to 5.625° detents while
//!   [`EditToolState::snap`] is on.
//! - **Frames**: `World` aligns the rig to the region axes, `Local` to the
//!   primary selection's rotation; `Reference` (set by the future
//!   grid-options task) currently falls back to `World`. A face stretch drags
//!   along the **grid-frame** axis and each object folds the delta onto its
//!   own nearest local scale axis, divided by the alignment (the reference's
//!   `stretchFace` `nearestAxis` fold) — which is what makes world- and
//!   local-frame stretching genuinely different. Stretch-both-sides scales
//!   about the centre; off, a face stretch holds the opposite face and a
//!   corner stretch scales about the opposite corner with the reference's
//!   halved cursor mapping (`0.5 + t/2`).
//!
//! - **Shift-drag copy** (the reference's `LLManipTranslate` `MASK_COPY`
//!   branch, driven by `LLSelectMgr::selectDuplicate`): holding `Shift` while
//!   starting a **move**-handle drag leaves a copy of the selection behind. On
//!   the drag's first movement it fires one `ObjectDuplicate`
//!   ([`Command::DuplicateObjects`]) at **zero** offset for the selected roots
//!   — the simulator drops an unselected copy in place — and then the original
//!   is dragged away as normal (the reference keeps the original selected and
//!   moves it, leaving the copy at the start point). Repeating the gesture lays
//!   down a row of identical prims. Armed only in whole-object mode, matching
//!   the reference's block on copy-drag while editing linked parts. A selection
//!   the agent lacks copy permission on is not duplicated — a no-permission
//!   notice goes to local chat instead (the reference's `NoCopyPermsNoObject`).
//!
//! Deliberate simplifications vs. the reference (`llmaniptranslate` /
//! `llmaniprotate` / `llmanipscale`): the stretch rig is a fixed-size widget
//! rather than handles on the selection's bounding box (the drag math is
//! ratio-based, so behaviour matches); corner drags scale about the selection
//! pivot, snapping to quarter-factor steps; there is no free-rotate sphere;
//! and the manipulators read the pointer directly (the keyboard-only input
//! action map has no pointer axis to consume).
//!
//! Reference (Firestorm, read-only): `llmanip`, `llmaniptranslate`,
//! `llmaniprotate`, `llmanipscale`, `llselectmgr` (`sendMultipleUpdate`).

use std::collections::HashSet;

use bevy::app::Propagate;
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{CameraOutputMode, Hdr};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::ecs::system::SystemParam;
use bevy::picking::hover::HoverMap;
use bevy::prelude::*;
use bevy::render::render_resource::BlendState;
use bevy::window::PrimaryWindow;
use sl_client_bevy::{Command, ObjectTransform, Rotation, ScopedObjectId, SlCommand, Vector};

use crate::coords::{
    bevy_to_sl_vec, sl_rotation_to_quat, sl_to_bevy_object_rotation, sl_to_bevy_rotation,
    sl_to_bevy_vec,
};
use crate::edit_math::{
    MAX_PRIM_SCALE, MIN_PRIM_SCALE, SNAP_ANGLE_DEG, clamp_scale, closest_line_param,
    constant_screen_scale, manip_plane_normal, nearest_local_axis, project_onto_axis,
    quat_to_rotation, ray_plane_intersect, ring_angle, snap_angle, snap_to_grid, vadd, vscale,
    vsub,
};
use crate::intents::LocalChatNotice;
use crate::objects::{ObjectCategory, ObjectSlMotion, SceneObject};
use crate::world_api::GridFrame;
use crate::world_api::ObjectState;
use crate::world_api::SelectionSet;
use crate::world_api::ViewerCamera;
use crate::world_api::pointer_over_blocking_ui;
use crate::world_api::rlv_gate::RlvGate;
use crate::world_api::{EditTool, EditToolState};
use crate::world_api::{ManipulatorAxis, ManipulatorHandle, ManipulatorProbes};

mod plan;

/// The render layer the gizmo rig (and only it) lives on, drawn by the
/// overlay camera between the world (order 0) and the HUD (order 2).
pub(crate) const EDIT_GIZMO_RENDER_LAYER: usize = 3;

/// Whether an entity's [`RenderLayers`] put it on the gizmo layer — the
/// counterpart of [`crate::world_api::on_hud_layer`], used to keep gizmo handles out
/// of world picks.
pub(crate) fn on_gizmo_layer(layers: Option<&RenderLayers>) -> bool {
    layers.is_some_and(|layers| layers.intersects(&RenderLayers::layer(EDIT_GIZMO_RENDER_LAYER)))
}

/// The gizmo rig's target on-screen size, in logical pixels (arrow length
/// from the pivot), the reference's constant-screen-size arrows.
const GIZMO_SCREEN_PX: f32 = 110.0;

/// How often a stretch drag streams `MultipleObjectUpdate`s, in seconds — the
/// reference's `UPDATE_DELAY` (10 Hz).
const SCALE_STREAM_INTERVAL: f32 = 0.1;

/// One of the three grid axes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GizmoAxis {
    /// The frame's X axis (red).
    X,
    /// The frame's Y axis (green).
    Y,
    /// The frame's Z axis (blue).
    Z,
}

impl GizmoAxis {
    /// All three, in order.
    const ALL: [Self; 3] = [Self::X, Self::Y, Self::Z];

    /// The axis' unit vector in the (Second Life space) grid frame.
    const fn unit(self) -> Vec3 {
        match self {
            Self::X => Vec3::X,
            Self::Y => Vec3::Y,
            Self::Z => Vec3::Z,
        }
    }

    /// The axis' index into a `[f32; 3]` / `Vector` triple.
    const fn index(self) -> usize {
        match self {
            Self::X => 0,
            Self::Y => 1,
            Self::Z => 2,
        }
    }

    /// The reference viewer's axis colour (X red, Y green, Z blue).
    const fn color(self) -> Color {
        match self {
            Self::X => Color::srgba(0.9, 0.2, 0.15, 1.0),
            Self::Y => Color::srgba(0.2, 0.85, 0.2, 1.0),
            Self::Z => Color::srgba(0.2, 0.4, 0.95, 1.0),
        }
    }

    /// The rotation carrying a Y-axis-authored Bevy primitive (cylinder /
    /// cone) onto this Second Life axis, in the rig's (Second Life) local
    /// space.
    fn orientation(self) -> Quat {
        match self {
            Self::X => Quat::from_rotation_z(-core::f32::consts::FRAC_PI_2),
            Self::Y => Quat::IDENTITY,
            Self::Z => Quat::from_rotation_x(core::f32::consts::FRAC_PI_2),
        }
    }

    /// The other two axes, in a fixed order — the plane a box edge along this
    /// axis is positioned in.
    const fn others(self) -> (Self, Self) {
        match self {
            Self::X => (Self::Y, Self::Z),
            Self::Y => (Self::X, Self::Z),
            Self::Z => (Self::X, Self::Y),
        }
    }

    /// One component of a glam [`Vec3`] by axis.
    const fn of(self, vector: Vec3) -> f32 {
        match self {
            Self::X => vector.x,
            Self::Y => vector.y,
            Self::Z => vector.z,
        }
    }
}

/// One interactive handle of the rig.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GizmoPart {
    /// A translate arrow along an axis.
    TranslateAxis(GizmoAxis),
    /// A translate pad in the plane whose **normal** is the axis.
    TranslatePlane(GizmoAxis),
    /// A rotate ring about an axis.
    RotateRing(GizmoAxis),
    /// A stretch face handle on an axis; `true` is the positive side.
    ScaleFace(GizmoAxis, bool),
    /// A stretch corner handle; each `bool` is that axis' sign.
    ScaleCorner([bool; 3]),
}

impl GizmoPart {
    /// The part's stable test address suffix: every rig handle is named
    /// `edit-gizmo:<slug>`, so a headless interaction test can find a handle
    /// by [`Name`] without reaching into this module's private types. The
    /// public vocabulary's ([`ManipulatorHandle::slug`]), so the two agree.
    fn slug(self) -> String {
        ManipulatorHandle::from(self).slug()
    }
}

impl From<GizmoAxis> for ManipulatorAxis {
    fn from(axis: GizmoAxis) -> Self {
        match axis {
            GizmoAxis::X => Self::X,
            GizmoAxis::Y => Self::Y,
            GizmoAxis::Z => Self::Z,
        }
    }
}

impl From<ManipulatorAxis> for GizmoAxis {
    fn from(axis: ManipulatorAxis) -> Self {
        match axis {
            ManipulatorAxis::X => Self::X,
            ManipulatorAxis::Y => Self::Y,
            ManipulatorAxis::Z => Self::Z,
        }
    }
}

impl From<GizmoPart> for ManipulatorHandle {
    fn from(part: GizmoPart) -> Self {
        match part {
            GizmoPart::TranslateAxis(axis) => Self::Translate(axis.into()),
            GizmoPart::TranslatePlane(axis) => Self::TranslatePlane(axis.into()),
            GizmoPart::RotateRing(axis) => Self::Rotate(axis.into()),
            GizmoPart::ScaleFace(axis, positive) => Self::StretchFace(axis.into(), positive),
            GizmoPart::ScaleCorner(signs) => Self::StretchCorner(signs),
        }
    }
}

impl From<ManipulatorHandle> for GizmoPart {
    fn from(handle: ManipulatorHandle) -> Self {
        match handle {
            ManipulatorHandle::Translate(axis) => Self::TranslateAxis(axis.into()),
            ManipulatorHandle::TranslatePlane(axis) => Self::TranslatePlane(axis.into()),
            ManipulatorHandle::Rotate(axis) => Self::RotateRing(axis.into()),
            ManipulatorHandle::StretchFace(axis, positive) => {
                Self::ScaleFace(axis.into(), positive)
            }
            ManipulatorHandle::StretchCorner(signs) => Self::ScaleCorner(signs),
        }
    }
}

/// Marks a handle entity with its part.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct GizmoHandle {
    /// Which part this handle is.
    part: GizmoPart,
}

/// Marks the rig root entity.
#[derive(Component, Debug)]
pub(crate) struct GizmoRoot;

/// One wireframe edge of the stretch tool's selection bounding box, keyed by
/// the axis it runs along and the signs of its position on the other two axes
/// — repositioned every frame as the live box changes.
#[derive(Component, Debug)]
pub(crate) struct GizmoBoxEdge {
    /// The axis the edge runs along.
    axis: GizmoAxis,
    /// Its sign on the first other axis ([`GizmoAxis::others`] order).
    sign_a: f32,
    /// Its sign on the second other axis.
    sign_b: f32,
}

/// The mutable scene-transform query the edit write-backs use, disjoint from
/// the rig root's own transform (`Without<GizmoRoot>`) so a system may read
/// the rig while writing object transforms without a B0001 access conflict.
pub(crate) type EditTransformQuery<'w, 's> =
    Query<'w, 's, &'static mut Transform, Without<GizmoRoot>>;

/// The rig's positionable children — stretch handles and box-wireframe edges
/// — as one query (a type alias per `clippy::type_complexity`), disjoint from
/// the rig root so [`place_gizmo_rig`] can move both.
type GizmoPartsQuery<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static GizmoHandle>,
        Option<&'static GizmoBoxEdge>,
        &'static mut Transform,
    ),
    (
        bevy::ecs::query::Or<(With<GizmoHandle>, With<GizmoBoxEdge>)>,
        Without<GizmoRoot>,
    ),
>;

/// Marks the gizmo overlay camera.
#[derive(Component, Debug)]
struct GizmoCamera;

/// The shared handle meshes and materials.
#[derive(Resource, Debug)]
pub(crate) struct GizmoAssets {
    /// The arrow shaft (a thin cylinder along Y).
    shaft: Handle<Mesh>,
    /// The arrow head (a cone along Y).
    cone: Handle<Mesh>,
    /// The planar pad (a thin square).
    pad: Handle<Mesh>,
    /// The rotate ring (a torus about Y).
    ring: Handle<Mesh>,
    /// The stretch handle cube.
    cube: Handle<Mesh>,
    /// A unit cuboid the snap-guide lines / ticks scale into shape.
    unit: Handle<Mesh>,
    /// Per-axis solid materials.
    axis: [Handle<StandardMaterial>; 3],
    /// Per-axis translucent pad materials.
    pad_axis: [Handle<StandardMaterial>; 3],
    /// The corner-handle material.
    corner: Handle<StandardMaterial>,
    /// The hover / active highlight material.
    hover: Handle<StandardMaterial>,
    /// The white snap-guide ruler material.
    snap_guide: Handle<StandardMaterial>,
}

impl FromWorld for GizmoAssets {
    /// Build the shared meshes and unlit materials once.
    fn from_world(world: &mut World) -> Self {
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        // Chunky like the reference's manipulators: thin shafts / rings are
        // hard to aim a cursor at, and the mesh IS the pick target.
        let shaft = meshes.add(Cylinder {
            radius: 0.035,
            half_height: 1.0,
        });
        let cone = meshes.add(Cone {
            radius: 0.10,
            height: 0.28,
        });
        let pad = meshes.add(Cuboid::new(0.24, 0.24, 0.02));
        let ring = meshes.add(Torus {
            minor_radius: 0.05,
            major_radius: 1.0,
        });
        let cube = meshes.add(Cuboid::new(0.11, 0.11, 0.11));
        let unit = meshes.add(Cuboid::new(1.0, 1.0, 1.0));
        let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
        let mut solid = |color: Color, alpha: bool| {
            materials.add(StandardMaterial {
                base_color: color,
                unlit: true,
                alpha_mode: if alpha {
                    AlphaMode::Blend
                } else {
                    AlphaMode::Opaque
                },
                cull_mode: None,
                ..Default::default()
            })
        };
        let axis = [
            solid(GizmoAxis::X.color(), false),
            solid(GizmoAxis::Y.color(), false),
            solid(GizmoAxis::Z.color(), false),
        ];
        let pad_axis = [
            solid(GizmoAxis::X.color().with_alpha(0.45), true),
            solid(GizmoAxis::Y.color().with_alpha(0.45), true),
            solid(GizmoAxis::Z.color().with_alpha(0.45), true),
        ];
        let corner = solid(Color::srgba(0.9, 0.9, 0.9, 1.0), false);
        let hover = solid(Color::srgba(1.0, 0.85, 0.1, 1.0), false);
        let snap_guide = solid(Color::srgba(1.0, 1.0, 1.0, 0.85), true);
        Self {
            shaft,
            cone,
            pad,
            ring,
            cube,
            unit,
            axis,
            pad_axis,
            corner,
            hover,
            snap_guide,
        }
    }
}

/// Marks the root of the snap-guide ruler shown during an axis-translate drag
/// (the reference's `renderSnapGuides`): two white lines parallel to the drag
/// axis at the snap offset, with tick marks on the absolute world grid.
/// Despawned the moment no translate drag is live.
#[derive(Component, Debug)]
pub(crate) struct SnapGuideRoot;

/// The held-mark highlight on a snap guide: a brighter notch slid to the grid
/// mark / detent the drag currently holds ([`GizmoDrag::snap_progress`]),
/// hidden while the drag is free.
#[derive(Component, Debug)]
pub(crate) struct SnapGuideMarker {
    /// The marker's fixed perpendicular offset in the guide root's (Second
    /// Life) local space — a translate ruler line's side offset; zero on the
    /// rotate wheel.
    offset: Vec3,
}

/// Slide the snap-guide held-mark highlights to the grid mark / detent the
/// live drag holds, and hide them while it is free.
fn update_snap_guide_markers(
    interaction: Res<GizmoInteraction>,
    mut markers: Query<(&SnapGuideMarker, &mut Transform, &mut Visibility)>,
) {
    let Some(drag) = &interaction.drag else {
        // No drag: the guide (and its markers) despawn this frame anyway.
        return;
    };
    for (marker, mut transform, mut visibility) in &mut markers {
        match (drag.part, drag.snap_progress) {
            (GizmoPart::TranslateAxis(axis), Some(along)) => {
                let world_axis = drag.frame.mul_vec3(axis.unit());
                transform.translation = vadd(marker.offset, vscale(world_axis, along));
                *visibility = Visibility::Visible;
            }
            (GizmoPart::RotateRing(axis), Some(angle)) => {
                let (axis_a, axis_b) = ring_axes(drag.frame, axis);
                let radial = vadd(vscale(axis_a, angle.cos()), vscale(axis_b, angle.sin()));
                let normal = axis_a.cross(axis_b);
                transform.translation = vscale(radial, drag.snap_offset);
                transform.rotation = Quat::from_mat3(&bevy::math::Mat3::from_cols(
                    radial,
                    normal,
                    radial.cross(normal),
                ));
                *visibility = Visibility::Visible;
            }
            (GizmoPart::ScaleFace(axis, positive), Some(along)) => {
                let sign = if positive { 1.0 } else { -1.0 };
                let dir = vscale(drag.frame.mul_vec3(axis.unit()), sign);
                transform.translation = vadd(marker.offset, vscale(dir, along));
                *visibility = Visibility::Visible;
            }
            (GizmoPart::ScaleCorner(signs), Some(along)) => {
                let dir = drag.corner_dir(signs);
                transform.translation = vadd(marker.offset, vscale(dir, along));
                *visibility = Visibility::Visible;
            }
            _free => {
                *visibility = Visibility::Hidden;
            }
        }
    }
}

/// Where the snap-guide ruler sits, in **rig units** (multiplied by the rig's
/// constant-screen-size scale into metres): the off-axis distance the cursor
/// must cross to enter the snap regime — the reference's `mSnapOffsetMeters`
/// (`SnapMargin` scaled to the arrow length).
const SNAP_GUIDE_OFFSET_RIG: f32 = 0.45;

/// Where the rotate snap-guide tick circle sits, in rig units (the ring's
/// major radius is 1): the in-plane cursor distance beyond which a ring drag
/// enters the snap regime — the reference's `SNAP_GUIDE_INNER_RADIUS` band
/// outside the ring.
const ROTATE_SNAP_GUIDE_RADIUS_RIG: f32 = 1.35;

/// The corner (uniform) stretch's snapped-factor step: quarter multiples of
/// the starting size, with the guide marking the ×0.5 multiples and ×1.0
/// specially.
const CORNER_FACTOR_STEP: f32 = 0.25;

/// The geometry one axis snap-guide ruler is built from — the drag's pivot in
/// both spaces, the two in-plane directions, the offset and the grid step.
#[derive(Clone, Copy, Debug)]
struct AxisRuler {
    /// The drag pivot in Bevy space — where the ruler's root sits.
    pivot_bevy: Vec3,
    /// The same pivot in Second Life space, which anchors the tick ladder on
    /// the absolute grid.
    pivot_sl: Vec3,
    /// The dragged axis, in world Second Life space.
    axis_world_sl: Vec3,
    /// The in-plane perpendicular the two lines are offset along.
    perp_world_sl: Vec3,
    /// How far off the axis each of the two lines sits.
    snap_offset: f32,
    /// The grid step the ticks mark.
    grid_unit: f32,
}

/// Spawn the snap-guide ruler for an axis drag: two lines parallel to the
/// (world) axis through the pivot, offset by ±`snap_offset` along the
/// perpendicular, each carrying tick marks at absolute-grid multiples of the
/// grid unit. Everything is world-sized (not rig-scaled), so the ticks measure
/// real metres.
fn spawn_snap_guide(commands: &mut Commands, assets: &GizmoAssets, ruler: &AxisRuler) {
    let AxisRuler {
        pivot_bevy,
        pivot_sl,
        axis_world_sl,
        perp_world_sl,
        snap_offset,
        grid_unit,
    } = *ruler;
    let root = commands
        .spawn((
            SnapGuideRoot,
            // World-positioned, axis-aligned via the two direction vectors
            // below; the root itself carries only the pivot and the Second
            // Life → Bevy basis change (directions are given in Second Life
            // space).
            Transform {
                translation: pivot_bevy,
                rotation: sl_to_bevy_rotation(),
                scale: Vec3::ONE,
            },
            Visibility::default(),
            Propagate(RenderLayers::layer(EDIT_GIZMO_RENDER_LAYER)),
            Name::new("edit-gizmo:snap-guide"),
        ))
        .id();
    // Orientation carrying the unit cuboid's local Y onto the axis, X onto
    // the perpendicular (in the root's Second Life local space).
    let orientation = Quat::from_mat3(&bevy::math::Mat3::from_cols(
        perp_world_sl,
        axis_world_sl,
        perp_world_sl.cross(axis_world_sl),
    ));
    let half_span = (grid_unit * 12.0).clamp(3.0, 48.0);
    // Ticks sit on the ABSOLUTE world grid along the axis (the same grid the
    // drag snaps to): the offset from the pivot to its nearest grid multiple
    // anchors the ladder.
    let pivot_coord = pivot_sl.dot(axis_world_sl);
    let base = snap_to_grid(pivot_coord, grid_unit) - pivot_coord;
    let step = grid_unit.max(0.01);
    for side in [-1.0_f32, 1.0_f32] {
        let offset = vscale(perp_world_sl, snap_offset * side);
        // The guide line.
        commands.spawn((
            Mesh3d(assets.unit.clone()),
            MeshMaterial3d(assets.snap_guide.clone()),
            Transform {
                translation: offset,
                rotation: orientation,
                scale: Vec3::new(0.012, half_span * 2.0, 0.012),
            },
            ChildOf(root),
        ));
        // The tick marks, every grid unit on the absolute grid, graded like a
        // tape measure: every 10th grid mark longest, every 5th medium, the
        // rest short.
        let mut along = base - half_span;
        while along <= half_span {
            let grid_index = ((pivot_coord + along) / step).round();
            let tenth = (grid_index / 10.0).round() * 10.0;
            let fifth = (grid_index / 5.0).round() * 5.0;
            let length = if (grid_index - tenth).abs() < 0.25 {
                0.17
            } else if (grid_index - fifth).abs() < 0.25 {
                0.12
            } else {
                0.07
            };
            commands.spawn((
                Mesh3d(assets.unit.clone()),
                MeshMaterial3d(assets.snap_guide.clone()),
                Transform {
                    translation: vadd(offset, vscale(axis_world_sl, along)),
                    rotation: orientation,
                    scale: Vec3::new(length, 0.012, 0.012),
                },
                ChildOf(root),
            ));
            along += step;
        }
        // The held-mark highlight: slides to the grid mark the drag holds,
        // hidden while the drag is free.
        commands.spawn((
            SnapGuideMarker { offset },
            Mesh3d(assets.unit.clone()),
            MeshMaterial3d(assets.hover.clone()),
            Transform {
                translation: offset,
                rotation: orientation,
                scale: Vec3::new(0.24, 0.05, 0.05),
            },
            Visibility::Hidden,
            ChildOf(root),
        ));
    }
}

/// Spawn the rotate snap-guide: a circle of tick marks in the ring's plane at
/// the snap radius, one per 5.625° detent (a longer tick every 22.5°) — the
/// reference's rotation snap guides. Crossing the circle with the cursor
/// engages the angle detents.
fn spawn_rotate_snap_guide(
    commands: &mut Commands,
    assets: &GizmoAssets,
    pivot_bevy: Vec3,
    axis_a_sl: Vec3,
    axis_b_sl: Vec3,
    radius: f32,
    anchor: f32,
) {
    let root = commands
        .spawn((
            SnapGuideRoot,
            Transform {
                translation: pivot_bevy,
                rotation: sl_to_bevy_rotation(),
                scale: Vec3::ONE,
            },
            Visibility::default(),
            Propagate(RenderLayers::layer(EDIT_GIZMO_RENDER_LAYER)),
            Name::new("edit-gizmo:rotate-snap-guide"),
        ))
        .id();
    let detents = 64_u32;
    for index in 0..detents {
        #[expect(
            clippy::cast_precision_loss,
            clippy::as_conversions,
            reason = "a detent index (< 64) is exactly representable in f32"
        )]
        // `anchor` places tick 0 where the held-mark lands when the object's
        // absolute twist about the axis is 0° — so the graded cardinals mean
        // the OBJECT standing at 0° / 90° / 180° / 270° in the grid frame,
        // repeatable across drags whatever the grab point.
        let angle = anchor + (index as f32) * SNAP_ANGLE_DEG.to_radians();
        let radial = vadd(
            vscale(axis_a_sl, angle.cos()),
            vscale(axis_b_sl, angle.sin()),
        );
        // Graded like the translate ruler: the ±90° / 180° cardinals (from
        // the grab) longest (and thicker, so they pop), the 22.5°
        // quarter-detents medium, plain detents short.
        let length = if index % 16 == 0 {
            0.22
        } else if index % 4 == 0 {
            0.12
        } else {
            0.06
        };
        let girth = if index % 16 == 0 { 0.03 } else { 0.014 };
        let orientation = Quat::from_mat3(&bevy::math::Mat3::from_cols(
            radial,
            axis_a_sl.cross(axis_b_sl),
            radial.cross(axis_a_sl.cross(axis_b_sl)),
        ));
        commands.spawn((
            Mesh3d(assets.unit.clone()),
            MeshMaterial3d(assets.snap_guide.clone()),
            Transform {
                translation: vscale(radial, radius),
                rotation: orientation,
                scale: Vec3::new(length, girth, girth),
            },
            ChildOf(root),
        ));
    }
    // The held-detent highlight: slides around the circle to the detent the
    // drag holds, hidden while the rotation is free.
    commands.spawn((
        SnapGuideMarker { offset: Vec3::ZERO },
        Mesh3d(assets.unit.clone()),
        MeshMaterial3d(assets.hover.clone()),
        Transform::from_scale(Vec3::new(0.28, 0.05, 0.05)),
        Visibility::Hidden,
        ChildOf(root),
    ));
}

/// One tick of a scale snap-guide ruler: its position along the drag line
/// (line-param metres from the pivot) and its size.
struct ScaleTick {
    /// Position along the drag direction, in metres from the pivot.
    along: f32,
    /// Tick length (across the line), in metres.
    length: f32,
    /// Tick girth, in metres.
    girth: f32,
}

/// The tick ladder for a **face** (single-axis) stretch: the absolute size
/// grid of the primary's affected LOCAL axis (tape-measure graded like the
/// translate ruler) plus the reference's scale-factor marks — ×0.5 multiples
/// of the starting size medium-large, ×1.0 (the original size) largest.
/// `alignment` maps local-extent space onto the (possibly world-frame) drag
/// line: one metre of local size is `alignment` metres of cursor travel.
fn face_scale_ticks(
    start_param: f32,
    start_extent: f32,
    grid_unit: f32,
    alignment: f32,
) -> Vec<ScaleTick> {
    let step = grid_unit.max(0.01);
    let alignment = alignment.max(1.0e-4);
    let reach = (start_extent * 2.0).max(step * 8.0).clamp(1.0, 48.0);
    let mut ticks = Vec::new();
    // The absolute size grid: extent e = k·grid, positioned at
    // start_param + (e - start_extent) · alignment.
    let mut extent = (((start_extent - reach) / step).ceil() * step).max(step);
    let mut guard = 0_u32;
    while extent <= start_extent + reach && guard < 400 {
        guard = guard.saturating_add(1);
        let grid_index = (extent / step).round();
        let tenth = (grid_index / 10.0).round() * 10.0;
        let fifth = (grid_index / 5.0).round() * 5.0;
        let (length, girth) = if (grid_index - tenth).abs() < 0.25 {
            (0.17, 0.012)
        } else if (grid_index - fifth).abs() < 0.25 {
            (0.12, 0.012)
        } else {
            (0.07, 0.012)
        };
        ticks.push(ScaleTick {
            along: start_param + (extent - start_extent) * alignment,
            length,
            girth,
        });
        extent += step;
    }
    // The factor marks: ×0.5 multiples of the starting size, ×1.0 largest.
    for half_steps in 1_u32..=8_u32 {
        #[expect(
            clippy::cast_precision_loss,
            clippy::as_conversions,
            reason = "a half-step count (≤ 8) is exactly representable in f32"
        )]
        let factor = (half_steps as f32) * 0.5;
        let extent = start_extent * factor;
        if (extent - start_extent).abs() <= reach {
            let one = (factor - 1.0).abs() < 1.0e-3;
            ticks.push(ScaleTick {
                along: start_param + (extent - start_extent) * alignment,
                length: if one { 0.30 } else { 0.20 },
                girth: if one { 0.035 } else { 0.022 },
            });
        }
    }
    ticks
}

/// The tick ladder for a **corner** (uniform) stretch: pure factor space —
/// quarter-step ticks, ×0.5 multiples medium, whole multiples long, ×1.0 (the
/// original size) largest. With stretch-both-sides OFF the cursor mapping is
/// halved (the reference's `0.5 + t/2`), so a factor `f` sits at cursor param
/// `(f − 0.5) · 2 · start_param` instead of `f · start_param`.
fn corner_scale_ticks(start_param: f32, stretch_both: bool) -> Vec<ScaleTick> {
    let mut ticks = Vec::new();
    for quarter_steps in 1_u32..=12_u32 {
        #[expect(
            clippy::cast_precision_loss,
            clippy::as_conversions,
            reason = "a quarter-step count (≤ 12) is exactly representable in f32"
        )]
        let factor = (quarter_steps as f32) * CORNER_FACTOR_STEP;
        let one = (factor - 1.0).abs() < 1.0e-3;
        let whole = (factor - factor.round()).abs() < 1.0e-3;
        let half = (factor * 2.0 - (factor * 2.0).round()).abs() < 1.0e-3;
        let (length, girth) = if one {
            (0.30, 0.04)
        } else if whole {
            (0.22, 0.03)
        } else if half {
            (0.13, 0.014)
        } else {
            (0.07, 0.012)
        };
        let ratio = if stretch_both {
            factor
        } else {
            (factor - 0.5) * 2.0
        };
        // A tick behind the pivot (a shrunken far-side factor with the
        // halved mapping) would sit inside the object; skip it.
        if ratio > 0.05 {
            ticks.push(ScaleTick {
                along: ratio * start_param,
                length,
                girth,
            });
        }
    }
    ticks
}

/// Spawn a scale snap-guide ruler: two lines along the (world) drag direction
/// `dir` through the pivot, offset by ±`snap_offset` along `perp`, carrying
/// the given tick ladder, plus the sliding held-mark highlights.
fn spawn_scale_snap_guide(
    commands: &mut Commands,
    assets: &GizmoAssets,
    pivot_bevy: Vec3,
    dir_sl: Vec3,
    perp_sl: Vec3,
    snap_offset: f32,
    ticks: &[ScaleTick],
) {
    let root = commands
        .spawn((
            SnapGuideRoot,
            Transform {
                translation: pivot_bevy,
                rotation: sl_to_bevy_rotation(),
                scale: Vec3::ONE,
            },
            Visibility::default(),
            Propagate(RenderLayers::layer(EDIT_GIZMO_RENDER_LAYER)),
            Name::new("edit-gizmo:scale-snap-guide"),
        ))
        .id();
    let orientation = Quat::from_mat3(&bevy::math::Mat3::from_cols(
        perp_sl,
        dir_sl,
        perp_sl.cross(dir_sl),
    ));
    let (lo, hi) = ticks.iter().fold((0.0_f32, 0.0_f32), |(lo, hi), tick| {
        (lo.min(tick.along), hi.max(tick.along))
    });
    let mid = f32::midpoint(lo, hi);
    let span = (hi - lo).max(0.5) + 0.3;
    for side in [-1.0_f32, 1.0_f32] {
        let offset = vscale(perp_sl, snap_offset * side);
        commands.spawn((
            Mesh3d(assets.unit.clone()),
            MeshMaterial3d(assets.snap_guide.clone()),
            Transform {
                translation: vadd(offset, vscale(dir_sl, mid)),
                rotation: orientation,
                scale: Vec3::new(0.012, span, 0.012),
            },
            ChildOf(root),
        ));
        for tick in ticks {
            commands.spawn((
                Mesh3d(assets.unit.clone()),
                MeshMaterial3d(assets.snap_guide.clone()),
                Transform {
                    translation: vadd(offset, vscale(dir_sl, tick.along)),
                    rotation: orientation,
                    scale: Vec3::new(tick.length, tick.girth, tick.girth),
                },
                ChildOf(root),
            ));
        }
        // The held-mark highlight (slid by `update_snap_guide_markers`).
        commands.spawn((
            SnapGuideMarker { offset },
            Mesh3d(assets.unit.clone()),
            MeshMaterial3d(assets.hover.clone()),
            Transform {
                translation: offset,
                rotation: orientation,
                scale: Vec3::new(0.24, 0.05, 0.05),
            },
            Visibility::Hidden,
            ChildOf(root),
        ));
    }
}

/// The screen-space live-value read-out shown beside the gizmo during a drag
/// (the reference's in-viewport position / degrees / size display), spawned
/// lazily and hidden between drags.
#[derive(Resource, Debug, Default)]
struct GizmoReadoutUi {
    /// The read-out's UI node, once spawned.
    node: Option<Entity>,
    /// Its text child.
    text: Option<Entity>,
}

/// The readout label's own world, bundled as one
/// [`SystemParam`]: the label is spawned lazily,
/// so its bookkeeping, the root it hangs under and the three queries that place
/// it all travel together.
#[derive(bevy::ecs::system::SystemParam)]
struct GizmoReadout<'w, 's> {
    /// The spawned label, once there is one.
    ui: ResMut<'w, GizmoReadoutUi>,
    /// The UI root it hangs under (absent before the UI exists).
    root: Option<Res<'w, crate::ui::UiRoot>>,
    /// Its layout, to park it under the projected pivot.
    nodes: Query<'w, 's, &'static mut Node>,
    /// Its text, filled from [`GizmoDrag::readout`].
    texts: Query<'w, 's, &'static mut Text>,
    /// Its visibility, hidden between drags.
    visibilities: Query<'w, 's, &'static mut Visibility>,
    /// What spawns it.
    commands: Commands<'w, 's>,
}

/// Show the live drag value beside the gizmo: project the selection pivot to
/// the viewport and park a small label under it, filled from
/// [`GizmoDrag::readout`].
fn update_gizmo_readout(
    interaction: Res<GizmoInteraction>,
    cameras: Query<(&Camera, &GlobalTransform), With<ViewerCamera>>,
    mut readout: GizmoReadout,
) {
    let shown = interaction
        .drag
        .as_ref()
        .filter(|drag| !drag.readout.is_empty());
    let Some(drag) = shown else {
        if let Some(node) = readout.ui.node
            && let Ok(mut visibility) = readout.visibilities.get_mut(node)
        {
            *visibility = Visibility::Hidden;
        }
        return;
    };
    let Ok((camera, camera_transform)) = cameras.single() else {
        return;
    };
    let Ok(at) = camera.world_to_viewport(camera_transform, sl_to_bevy_vec(&vec3_sl(drag.pivot)))
    else {
        return;
    };
    // Lazily spawn the label on first use.
    if readout.ui.node.is_none() {
        let Some(root) = readout.root.as_ref().map(|root| root.0) else {
            return;
        };
        let node = readout
            .commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    padding: UiRect::axes(Val::Px(6.0), Val::Px(2.0)),
                    ..Default::default()
                },
                BackgroundColor(Color::srgba(0.05, 0.05, 0.08, 0.8)),
                Pickable::IGNORE,
                Visibility::Hidden,
                Name::new("edit-gizmo:readout"),
                ChildOf(root),
            ))
            .id();
        let text = readout
            .commands
            .spawn((
                Text::default(),
                crate::ui_font::UiFont::Mono.at(13.0),
                TextColor(Color::srgba(1.0, 0.92, 0.5, 1.0)),
                Pickable::IGNORE,
                ChildOf(node),
            ))
            .id();
        readout.ui.node = Some(node);
        readout.ui.text = Some(text);
        return;
    }
    if let Some(node) = readout.ui.node
        && let Ok(mut layout) = readout.nodes.get_mut(node)
    {
        // Park the label a little under the pivot so it never hides the
        // handle being dragged.
        layout.left = Val::Px(at.x + 18.0);
        layout.top = Val::Px(at.y + 26.0);
    }
    if let Some(node) = readout.ui.node
        && let Ok(mut visibility) = readout.visibilities.get_mut(node)
    {
        *visibility = Visibility::Visible;
    }
    if let Some(text) = readout.ui.text
        && let Ok(mut value) = readout.texts.get_mut(text)
        && value.0 != drag.readout
    {
        value.0.clone_from(&drag.readout);
    }
}

/// One dragged object's start-of-drag snapshot.
#[derive(Debug, Clone)]
struct DragObject {
    /// The object's region-scoped id (the update's address).
    scoped: ScopedObjectId,
    /// Its scene entity.
    entity: Entity,
    /// Its geometry-holder entity, for the live scale echo.
    geometry: Option<Entity>,
    /// Whether it is a linkset root (wire frame = region) or a linked part
    /// (wire frame = parent-relative).
    is_root: bool,
    /// Its parent entity when a linked part, to fold a world edit back into
    /// the parent frame.
    parent: Option<Entity>,
    /// Start scale.
    start_scale: Vector,
    /// Start world position, Second Life space.
    start_world_pos: Vec3,
    /// Start world rotation, Second Life space.
    start_world_rot: Quat,
    /// Whether it is an avatar (selected while `AllowSelectAvatar` is on): it
    /// moves and turns in this viewer only, and is never stretched or sent.
    avatar: bool,
}

/// An avatar's pose after a drag frame moved it: its object, region-local
/// position and rotation (Second Life frame). See [`GizmoDrag::avatar_poses`].
pub(crate) type DraggedAvatarPose = (ScopedObjectId, Vector, Rotation);

/// A live drag.
#[derive(Debug, Clone)]
struct GizmoDrag {
    /// The dragged part.
    part: GizmoPart,
    /// The selection pivot at drag start (Second Life space).
    pivot: Vec3,
    /// The grid frame at drag start (Second Life space rotation).
    frame: Quat,
    /// The drag plane's normal (translate / rotate), Second Life space.
    plane_normal: Vec3,
    /// The plane hit at drag start (translate), Second Life space.
    start_hit: Vec3,
    /// The handle-line parameter at drag start (stretch).
    start_param: f32,
    /// The ring angle at drag start (rotate), radians.
    start_angle: f32,
    /// The primary object's **absolute twist** about the ring axis at drag
    /// start (rotate), radians — what the detents quantise, so a snapped
    /// rotation always lands the object on repeatable orientations
    /// (0° / 90° / … in the grid frame) regardless of where the ring was
    /// grabbed.
    start_twist: f32,
    /// The raw ring angle seen last frame (rotate), for the per-step wrap.
    last_ring_angle: f32,
    /// The continuous, wrap-free rotation accumulated since drag start
    /// (rotate), radians — what the detents quantise and the read-out shows,
    /// so the value grows and shrinks linearly across the ±180° seam.
    accumulated_angle: f32,
    /// The off-axis cursor distance (metres, in the drag plane) beyond which
    /// an axis-translate drag enters the **snap regime** — the reference's
    /// `mSnapOffsetMeters`, where the white snap-guide ruler sits. For a ring
    /// drag it is instead the in-plane radius of the detent tick circle.
    snap_offset: f32,
    /// While a translate drag is snapped: the pivot-relative distance along
    /// the drag axis of the grid mark currently held, so the guide can
    /// highlight it. `None` while free.
    snap_progress: Option<f32>,
    /// The live value read-out shown beside the gizmo while dragging — the
    /// reference's in-viewport position / degrees / size display. Rebuilt
    /// each drag frame; empty until the first movement.
    readout: String,
    /// The per-object snapshots.
    objects: Vec<DragObject>,
    /// Whether any motion has been applied (a no-op drag sends nothing).
    moved: bool,
    /// Seconds (app time) of the last streamed update (stretch only).
    last_stream: f32,
    /// The selection bounding box's half-extents along the grid-frame axes at
    /// drag start (stretch only; [`Vec3::ONE`] otherwise) — the corner
    /// handles' diagonal runs through the actual box corner.
    bbox_ext: Vec3,
    /// The **display** box while a stretch drag is live: `(world centre,
    /// frame-space half-extents)`, derived from the start box plus the drag —
    /// a face drag changes it on the dragged axis alone (grabbed side follows
    /// the cursor; the opposite side pinned, or mirrored with
    /// stretch-both-sides) instead of re-fitting an AABB whose extents would
    /// couple on a rotated object.
    live_box: Option<(Vec3, Vec3)>,
    /// Whether this is a **Shift-drag copy** (armed at press by a held `Shift`
    /// on a move handle in whole-object mode): its first movement leaves a copy
    /// of the selection behind ([`GizmoDrag::duplicate_sent`]), the reference's
    /// `MASK_COPY` translate branch.
    duplicate: bool,
    /// Whether the copy has been fired yet — the copy is left behind exactly
    /// once, when the drag first moves past the slop, matching the reference's
    /// `mCopyMadeThisDrag` one-shot.
    duplicate_sent: bool,
    /// The dragged avatars' poses as the last drag frame left them, read
    /// straight after it wrote them (the server's update of the same frame may
    /// land on the scene after that), for `crate::edit_avatar` to hold.
    avatar_poses: Vec<DraggedAvatarPose>,
}

impl GizmoDrag {
    /// A corner handle's drag direction: through the actual bounding-box
    /// corner (the extents-weighted diagonal), in Second Life world space —
    /// the reference's `mScaleDir = box_corner - center`.
    fn corner_dir(&self, signs: [bool; 3]) -> Vec3 {
        let [x, y, z] = signs;
        let signed = Vec3::new(
            if x { self.bbox_ext.x } else { -self.bbox_ext.x },
            if y { self.bbox_ext.y } else { -self.bbox_ext.y },
            if z { self.bbox_ext.z } else { -self.bbox_ext.z },
        );
        self.frame.mul_vec3(signed.normalize_or_zero())
    }
}

/// The bounding box of a set of oriented boxes `(world position, world
/// rotation, size)` — all Second Life space — in the grid `frame`: its world
/// centre and half-extents along the frame axes. The reference's
/// `getBBoxOfSelection` the stretch handles mount on.
fn bbox_from_parts(
    parts: impl Iterator<Item = (Vec3, Quat, Vec3)>,
    frame: Quat,
) -> Option<(Vec3, Vec3)> {
    let inverse = frame.inverse();
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for (position, rotation, size) in parts {
        let half = vscale(size, 0.5);
        for index in 0_u8..8_u8 {
            let corner = Vec3::new(
                if index & 1 == 0 { -half.x } else { half.x },
                if index & 2 == 0 { -half.y } else { half.y },
                if index & 4 == 0 { -half.z } else { half.z },
            );
            let world = vadd(position, rotation.mul_vec3(corner));
            let framed = inverse.mul_vec3(world);
            min = min.min(framed);
            max = max.max(framed);
        }
    }
    if !min.x.is_finite() || !max.x.is_finite() {
        return None;
    }
    let center = frame.mul_vec3(vscale(vadd(min, max), 0.5));
    let ext = vscale(vsub(max, min), 0.5).max(Vec3::splat(0.01));
    Some((center, ext))
}

/// [`bbox_from_parts`] over a drag's start-of-drag snapshots.
fn bbox_from_snapshots(objects: &[DragObject], frame: Quat) -> Option<(Vec3, Vec3)> {
    bbox_from_parts(
        objects.iter().map(|object| {
            (
                object.start_world_pos,
                object.start_world_rot,
                Vec3::new(
                    object.start_scale.x,
                    object.start_scale.y,
                    object.start_scale.z,
                ),
            )
        }),
        frame,
    )
}

/// [`bbox_from_parts`] over the LIVE selection (entity globals + the
/// [`ObjectSlMotion`] mirror), for the rig placement between drags.
fn bbox_live(
    selection: &SelectionSet,
    frame: Quat,
    globals: &Query<&GlobalTransform>,
    motions: &Query<&ObjectSlMotion>,
) -> Option<(Vec3, Vec3)> {
    bbox_from_parts(
        selection.iter().filter_map(|node| {
            let global = globals.get(node.entity).ok()?;
            let motion = motions.get(node.entity).ok()?;
            Some((
                sl_vec3(bevy_to_sl_vec(global.translation())),
                sl_world_rotation(global.rotation()),
                Vec3::new(motion.scale.x, motion.scale.y, motion.scale.z),
            ))
        }),
        frame,
    )
}

/// The gizmo pointer state the selection click defers to.
#[derive(Resource, Debug, Default)]
pub(crate) struct GizmoInteraction {
    /// The handle under the cursor, if any.
    hovered: Option<GizmoPart>,
    /// The live drag, if any.
    drag: Option<GizmoDrag>,
    /// The linkset roots a Shift-drag copy asked to duplicate this frame, set on
    /// the drag's first movement and drained by [`dispatch_shift_drag_copy`]
    /// (which checks copy permission before sending the `ObjectDuplicate`) —
    /// kept off the maxed-out [`drive_gizmo_interaction`] parameter list.
    pending_copy: Option<Vec<ScopedObjectId>>,
    /// A permission-denied notice a blocked manipulator press queued this frame,
    /// emitted to local chat by [`dispatch_shift_drag_copy`] (same reason as
    /// [`pending_copy`](Self::pending_copy): the drag system has no free
    /// parameter slot for a [`LocalChatNotice`] writer).
    pending_notice: Option<String>,
}

impl GizmoInteraction {
    /// Whether the gizmo owns the pointer (hovering a handle or dragging) —
    /// the guard that keeps a manipulator press from doubling as a selection
    /// click.
    pub(crate) const fn claims_pointer(&self) -> bool {
        self.hovered.is_some() || self.drag.is_some()
    }

    /// The avatars the live move / rotate drag has moved, as its last frame
    /// left them, and whether the drag turns them; empty without one.
    pub(crate) fn dragged_avatars(&self) -> (&[DraggedAvatarPose], bool) {
        self.drag.as_ref().map_or((&[], false), |drag| {
            (
                drag.avatar_poses.as_slice(),
                matches!(drag.part, GizmoPart::RotateRing(..)),
            )
        })
    }
}

/// Which tool the currently spawned rig was built for (so a tool change
/// rebuilds it).
#[derive(Resource, Debug, Default)]
struct BuiltRig {
    /// The spawned rig root and its tool, if a rig exists.
    current: Option<(Entity, EditTool)>,
}

/// The plugin wiring the transform gizmos into the viewer.
#[derive(Debug, Clone, Copy, Default)]
pub struct EditGizmoPlugin;

impl Plugin for EditGizmoPlugin {
    /// Register the gizmo resources and systems.
    fn build(&self, app: &mut App) {
        // A drag refused for want of a permission says so in local chat, so
        // the channel is registered by the crate that writes it.
        // A dragged avatar is held by `edit_avatar`, which reads the drags.
        if !app.is_plugin_added::<crate::edit_avatar::EditAvatarPlugin>() {
            app.add_plugins(crate::edit_avatar::EditAvatarPlugin);
        }
        app.add_message::<LocalChatNotice>()
            .init_resource::<GizmoAssets>()
            .init_resource::<GizmoInteraction>()
            .init_resource::<ManipulatorProbes>()
            .init_resource::<BuiltRig>()
            .init_resource::<GizmoReadoutUi>()
            // Gated on build mode: the interaction / drag / readout systems all
            // bailed on `!active`, and `maintain_gizmo_rig` is the teardown that
            // despawns the manipulator rig once the tool goes inactive — the
            // settling window keeps it scheduled across that edge. The overlay
            // camera `spawn_gizmo_camera` creates is spawned lazily on the first
            // build-mode entry and then persists.
            .add_systems(
                Update,
                (
                    spawn_gizmo_camera,
                    maintain_gizmo_rig,
                    drive_gizmo_interaction,
                    plan::plan_manipulator_drags,
                    dispatch_shift_drag_copy,
                    update_snap_guide_markers,
                    update_gizmo_readout,
                    place_gizmo_rig,
                    tint_gizmo_handles,
                )
                    .chain()
                    .run_if(crate::edit_tool::edit_tool_active_or_settling),
            );
    }
}

/// The main viewer camera's entity + projection, excluding the overlay camera
/// itself (a type alias for the query, per `clippy::type_complexity`).
type MainCameraQuery<'w, 's> =
    Query<'w, 's, (Entity, &'static Projection), (With<ViewerCamera>, Without<GizmoCamera>)>;

/// The main viewer camera's projection, only when it changed this frame.
type ChangedMainProjectionQuery<'w, 's> = Query<
    'w,
    's,
    &'static Projection,
    (
        With<ViewerCamera>,
        Without<GizmoCamera>,
        Changed<Projection>,
    ),
>;

/// Spawn the gizmo overlay camera as a child of the viewer camera, once it
/// exists: a perspective camera drawing only the gizmo layer, composited over
/// the world (order 1, between the world's 0 and the HUD's 2) without
/// clearing it.
fn spawn_gizmo_camera(
    cameras: MainCameraQuery,
    existing: Query<&GizmoCamera>,
    mut commands: Commands,
) {
    if !existing.is_empty() {
        return;
    }
    let Ok((camera, projection)) = cameras.single() else {
        return;
    };
    let overlay = commands
        .spawn((
            GizmoCamera,
            Camera3d::default(),
            Camera {
                order: 1,
                clear_color: ClearColorConfig::None,
                // The same rule the HUD camera states and for the same reason
                // (`sl_viewer_world_view::hud`): a camera after the first on a
                // target has its blit auto-switched to alpha blending, and a
                // viewer frame's alpha is the glow mask rather than coverage.
                // This camera shares the world camera's main texture and draws
                // into the frame already in it, so its blit must *replace*.
                // Gizmos happened to survive the default — their geometry writes
                // a solid alpha where it draws — but that is an accident of what
                // they draw, not a property of the arrangement.
                output_mode: CameraOutputMode::Write {
                    blend_state: Some(BlendState::REPLACE),
                    clear_color: ClearColorConfig::None,
                },
                ..Default::default()
            },
            projection.clone(),
            Transform::default(),
            RenderLayers::layer(EDIT_GIZMO_RENDER_LAYER),
            // Must match the world camera's sample count and HDR-ness — this
            // camera draws into the frame the world camera left there.
            Msaa::Sample4,
            Hdr,
            Tonemapping::None,
            // Which overlay of the composited frame this camera draws, so the
            // screenshot harness can route the gizmos into a captured frame
            // independently of the world, the HUD and the UI — without the
            // harness's crate having to know this one.
            sl_viewer_world_api::OverlayCamera::Gizmos,
            ChildOf(camera),
        ))
        .id();
    debug!("gizmos: spawned overlay camera {overlay:?}");
}

/// The two cameras the overlay mirrors between, bundled as one
/// [`SystemParam`]: the gizmo is drawn by its own
/// camera, which must carry the world camera's projection or picking and
/// rendering disagree.
#[derive(bevy::ecs::system::SystemParam)]
struct GizmoCameras<'w, 's> {
    /// The world camera's projection, when it has changed.
    main: ChangedMainProjectionQuery<'w, 's>,
    /// The overlay camera's projection, which takes it.
    overlay: Query<'w, 's, &'static mut Projection, With<GizmoCamera>>,
}

/// Spawn / despawn / rebuild the rig to match the tool state and selection,
/// and keep the overlay camera's projection identical to the main camera's so
/// gizmo picking (main-camera rays) and gizmo rendering agree.
fn maintain_gizmo_rig(
    tool: Res<EditToolState>,
    selection: Res<SelectionSet>,
    assets: Res<GizmoAssets>,
    mut built: ResMut<BuiltRig>,
    mut interaction: ResMut<GizmoInteraction>,
    mut cameras: GizmoCameras,
    mut commands: Commands,
) {
    // Mirror a main-camera projection change onto the overlay camera.
    if let (Ok(main), Ok(mut overlay)) = (cameras.main.single(), cameras.overlay.single_mut()) {
        *overlay = main.clone();
    }

    // Never rebuild the rig under a live drag: a mid-drag modifier change
    // (the `Ctrl` / `Ctrl+Shift` tool chords) must not despawn the handle
    // being dragged — the reference likewise keeps the active manipulation.
    if interaction.drag.is_some() {
        return;
    }
    // The Select Face, Create and Land tools
    // ([`crate::world_api::EditTool::SelectFace`] / [`EditTool::Create`] /
    // [`EditTool::SelectLand`]) drive no transform gizmo — one picks per-face
    // texture-entry selections, one rezzes new objects, and the third works on
    // the ground rather than on any object — so none of them rigs.
    let want = (tool.active && !selection.is_empty())
        .then_some(tool.effective_tool())
        .filter(|effective| {
            !matches!(
                effective,
                EditTool::SelectFace | EditTool::Create | EditTool::SelectLand
            )
        });
    let up_to_date = match (built.current, want) {
        (None, None) => true,
        (Some((_root, current)), Some(target)) => current == target,
        _mismatch => false,
    };
    if up_to_date {
        return;
    }
    if let Some((root, _tool)) = built.current.take() {
        commands.entity(root).despawn();
    }
    interaction.hovered = None;
    interaction.drag = None;
    if let Some(target) = want {
        let root = spawn_rig(&mut commands, &assets, target);
        built.current = Some((root, target));
    }
}

/// Spawn the rig root and the handles for `tool`.
fn spawn_rig(commands: &mut Commands, assets: &GizmoAssets, tool: EditTool) -> Entity {
    let root = commands
        .spawn((
            GizmoRoot,
            Transform::default(),
            Visibility::default(),
            Propagate(RenderLayers::layer(EDIT_GIZMO_RENDER_LAYER)),
            Name::new("edit-gizmo"),
        ))
        .id();
    let handle = |part: GizmoPart,
                  mesh: &Handle<Mesh>,
                  material: &Handle<StandardMaterial>,
                  transform: Transform,
                  commands: &mut Commands| {
        commands.spawn((
            GizmoHandle { part },
            // The handle's test address (`edit-gizmo:translate-x`, …): the
            // headless interaction tests find handles by name, because the
            // part component is module-private.
            Name::new(format!("edit-gizmo:{}", part.slug())),
            Mesh3d(mesh.clone()),
            MeshMaterial3d(material.clone()),
            transform,
            ChildOf(root),
        ));
    };
    match tool {
        // The Select Face, Create and Land tools rig no handles (the caller
        // never asks for them, but the match stays exhaustive).
        EditTool::SelectFace | EditTool::Create | EditTool::SelectLand => {}
        EditTool::Move => {
            for axis in GizmoAxis::ALL {
                let material = assets.axis.get(axis.index()).unwrap_or(&assets.corner);
                let orientation = axis.orientation();
                handle(
                    GizmoPart::TranslateAxis(axis),
                    &assets.shaft,
                    material,
                    Transform::from_rotation(orientation),
                    commands,
                );
                for positive in [true, false] {
                    let sign = if positive { 1.0 } else { -1.0 };
                    let flip = if positive {
                        Quat::IDENTITY
                    } else {
                        Quat::from_rotation_z(core::f32::consts::PI)
                    };
                    handle(
                        GizmoPart::TranslateAxis(axis),
                        &assets.cone,
                        material,
                        Transform {
                            translation: vscale(axis.unit(), 1.06 * sign),
                            rotation: orientation.mul_quat(flip),
                            scale: Vec3::ONE,
                        },
                        commands,
                    );
                }
                // The pad in the plane whose normal is this axis, offset into
                // the plane's quadrant.
                let pad_material = assets.pad_axis.get(axis.index()).unwrap_or(&assets.corner);
                let (pad_rotation, pad_offset) = match axis {
                    GizmoAxis::X => (
                        Quat::from_rotation_y(core::f32::consts::FRAC_PI_2),
                        Vec3::new(0.0, 0.42, 0.42),
                    ),
                    GizmoAxis::Y => (
                        Quat::from_rotation_x(core::f32::consts::FRAC_PI_2),
                        Vec3::new(0.42, 0.0, 0.42),
                    ),
                    GizmoAxis::Z => (Quat::IDENTITY, Vec3::new(0.42, 0.42, 0.0)),
                };
                handle(
                    GizmoPart::TranslatePlane(axis),
                    &assets.pad,
                    pad_material,
                    Transform {
                        translation: pad_offset,
                        rotation: pad_rotation,
                        scale: Vec3::ONE,
                    },
                    commands,
                );
            }
        }
        EditTool::Rotate => {
            for axis in GizmoAxis::ALL {
                let material = assets.axis.get(axis.index()).unwrap_or(&assets.corner);
                // The torus is authored about Bevy Y; carry Y onto the axis.
                handle(
                    GizmoPart::RotateRing(axis),
                    &assets.ring,
                    material,
                    Transform::from_rotation(axis.orientation()),
                    commands,
                );
            }
        }
        EditTool::Stretch => {
            for axis in GizmoAxis::ALL {
                let material = assets.axis.get(axis.index()).unwrap_or(&assets.corner);
                for positive in [true, false] {
                    let sign = if positive { 1.0 } else { -1.0 };
                    handle(
                        GizmoPart::ScaleFace(axis, positive),
                        &assets.cube,
                        material,
                        Transform::from_translation(vscale(axis.unit(), 1.0 * sign)),
                        commands,
                    );
                }
            }
            for signs in [
                [false, false, false],
                [true, false, false],
                [false, true, false],
                [false, false, true],
                [true, true, false],
                [true, false, true],
                [false, true, true],
                [true, true, true],
            ] {
                let offset = corner_direction(signs);
                handle(
                    GizmoPart::ScaleCorner(signs),
                    &assets.cube,
                    &assets.corner,
                    Transform::from_translation(vscale(offset, 0.62)),
                    commands,
                );
            }
            // The selection bounding box's wireframe — the box the handles
            // mount on (the reference's stretch-tool box), repositioned live
            // by `place_gizmo_rig`.
            for axis in GizmoAxis::ALL {
                for sign_a in [-1.0_f32, 1.0_f32] {
                    for sign_b in [-1.0_f32, 1.0_f32] {
                        commands.spawn((
                            GizmoBoxEdge {
                                axis,
                                sign_a,
                                sign_b,
                            },
                            Mesh3d(assets.unit.clone()),
                            MeshMaterial3d(assets.snap_guide.clone()),
                            Transform::default(),
                            ChildOf(root),
                        ));
                    }
                }
            }
        }
    }
    root
}

/// A corner's unit direction in the rig frame from its per-axis signs.
fn corner_direction(signs: [bool; 3]) -> Vec3 {
    let [x, y, z] = signs;
    Vec3::new(
        if x { 1.0 } else { -1.0 },
        if y { 1.0 } else { -1.0 },
        if z { 1.0 } else { -1.0 },
    )
    .normalize()
}

/// The selection pivot in Bevy world space: the mean of the selected
/// entities' translations.
fn selection_pivot_bevy(
    selection: &SelectionSet,
    globals: &Query<&GlobalTransform>,
) -> Option<Vec3> {
    let mut sum = Vec3::ZERO;
    let mut count = 0.0_f32;
    for node in selection.iter() {
        if let Ok(global) = globals.get(node.entity) {
            sum = vadd(sum, global.translation());
            count += 1.0;
        }
    }
    (count > 0.0).then(|| vscale(sum, 1.0 / count))
}

/// The grid frame's rotation in Second Life space for the current settings:
/// world = identity, local = the primary selection's world rotation,
/// reference = world until the grid-options task supplies a reference object.
fn grid_frame_rotation(
    tool: &EditToolState,
    selection: &SelectionSet,
    globals: &Query<&GlobalTransform>,
) -> Quat {
    match tool.frame {
        GridFrame::World | GridFrame::Reference => Quat::IDENTITY,
        GridFrame::Local => local_frame_rotation(selection, globals),
    }
}

/// The primary selection's own world rotation (Second Life space), the
/// `GridFrame::Local` frame — identity when nothing tracked is selected.
fn local_frame_rotation(selection: &SelectionSet, globals: &Query<&GlobalTransform>) -> Quat {
    selection
        .primary()
        .and_then(|node| globals.get(node.entity).ok())
        .map_or(Quat::IDENTITY, |global| {
            sl_world_rotation(global.rotation())
        })
}

/// The frame the *current effective tool* manipulates in. Move and rotate honour
/// the World / Local / Reference grid setting ([`grid_frame_rotation`]); **stretch
/// always uses the selection's local frame**, whatever the grid setting.
///
/// The reference scale manipulator (`LLManipScale`) mounts its bounding box on
/// the object's own axes and ignores the grid toggle, so World and Local grid
/// modes render an identical stretch box — verified against Firestorm. Keeping
/// the drag on the same frame as the drawn box (both go through this helper) is
/// what makes a face drag change the box on the dragged axis alone; the live
/// display box is carried in [`GizmoDrag::live_box`] during the drag.
fn manipulation_frame(
    tool: &EditToolState,
    selection: &SelectionSet,
    globals: &Query<&GlobalTransform>,
) -> Quat {
    if tool.effective_tool() == EditTool::Stretch {
        local_frame_rotation(selection, globals)
    } else {
        grid_frame_rotation(tool, selection, globals)
    }
}

/// A Bevy world rotation as the equivalent Second Life world rotation (strip
/// the basis change off the left).
pub(crate) fn sl_world_rotation(bevy_rotation: Quat) -> Quat {
    sl_to_bevy_rotation().inverse().mul_quat(bevy_rotation)
}

/// Where the selection *is*, bundled as one
/// [`SystemParam`]: the world transforms the
/// pivot and the manipulation frame come from, and the Second Life sizes the
/// stretch box is fitted to.
#[derive(bevy::ecs::system::SystemParam)]
struct SelectionPose<'w, 's> {
    /// World transforms, for the pivot and the frame.
    globals: Query<'w, 's, &'static GlobalTransform>,
    /// Second Life sizes, for the stretch bounding box.
    motions: Query<'w, 's, &'static ObjectSlMotion>,
}

/// The view the constant-screen-size scale is computed against, bundled as one
/// [`SystemParam`].
#[derive(bevy::ecs::system::SystemParam)]
struct ScreenView<'w, 's> {
    /// The world camera's pose and projection.
    cameras: Query<'w, 's, (&'static GlobalTransform, &'static Projection), With<ViewerCamera>>,
    /// The window, for the viewport height the scale is in pixels of.
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
}

/// Place the rig at the live selection pivot, grid-frame orientation, and
/// constant-screen-size scale.
fn place_gizmo_rig(
    tool: Res<EditToolState>,
    selection: Res<SelectionSet>,
    interaction: Res<GizmoInteraction>,
    pose: SelectionPose,
    view: ScreenView,
    mut rigs: Query<&mut Transform, With<GizmoRoot>>,
    mut parts: GizmoPartsQuery,
) {
    let Ok(mut rig) = rigs.single_mut() else {
        return;
    };
    let Some(pivot) = selection_pivot_bevy(&selection, &pose.globals) else {
        return;
    };
    // Move / rotate follow the grid frame; stretch is always object-local (so its
    // box aligns with the object's axes in World mode too, like the reference).
    let frame = manipulation_frame(&tool, &selection, &pose.globals);
    let Ok((camera_transform, projection)) = view.cameras.single() else {
        return;
    };
    let fov = match projection {
        Projection::Perspective(perspective) => perspective.fov,
        _other => core::f32::consts::FRAC_PI_4,
    };
    let height = view
        .windows
        .single()
        .map_or(720.0, bevy::window::Window::height);

    // The stretch rig mounts on the live selection BOUNDING BOX (world units,
    // the reference's stretch-tool box): a single object's own oriented box,
    // or the grid-aligned combined box of a multi-selection. The other tools
    // keep the constant-screen-size widget at the pivot.
    let box_frame = frame;
    // While a stretch drag is live the DISPLAY box comes from the drag state
    // (only the dragged axis changes); between drags it re-fits the live
    // selection.
    let stretch_box = interaction
        .drag
        .as_ref()
        .and_then(|drag| drag.live_box)
        .or_else(|| bbox_live(&selection, box_frame, &pose.globals, &pose.motions));
    if tool.effective_tool() == EditTool::Stretch
        && let Some((center, ext)) = stretch_box
    {
        let center_bevy = sl_to_bevy_vec(&vec3_sl(center));
        let distance = vsub(center_bevy, camera_transform.translation()).length();
        let handle_scale = Vec3::splat(constant_screen_scale(
            distance,
            fov,
            height,
            GIZMO_SCREEN_PX,
        ));
        let edge_girth = 0.012 * constant_screen_scale(distance, fov, height, GIZMO_SCREEN_PX);
        *rig = Transform {
            translation: center_bevy,
            rotation: sl_to_bevy_rotation().mul_quat(box_frame),
            scale: Vec3::ONE,
        };
        for (handle, edge, mut transform) in &mut parts {
            if let Some(handle) = handle {
                match handle.part {
                    GizmoPart::ScaleFace(axis, positive) => {
                        let sign = if positive { 1.0 } else { -1.0 };
                        transform.translation = vscale(axis.unit(), axis.of(ext) * sign);
                        transform.scale = handle_scale;
                    }
                    GizmoPart::ScaleCorner(signs) => {
                        let [x, y, z] = signs;
                        transform.translation = Vec3::new(
                            if x { ext.x } else { -ext.x },
                            if y { ext.y } else { -ext.y },
                            if z { ext.z } else { -ext.z },
                        );
                        transform.scale = handle_scale;
                    }
                    _other => {}
                }
            } else if let Some(edge) = edge {
                let (other_a, other_b) = edge.axis.others();
                transform.translation = vadd(
                    vscale(other_a.unit(), edge.sign_a * other_a.of(ext)),
                    vscale(other_b.unit(), edge.sign_b * other_b.of(ext)),
                );
                transform.rotation = edge.axis.orientation();
                transform.scale = Vec3::new(edge_girth, edge.axis.of(ext) * 2.0, edge_girth);
            }
        }
        return;
    }

    let distance = vsub(pivot, camera_transform.translation()).length();
    let scale = constant_screen_scale(distance, fov, height, GIZMO_SCREEN_PX);
    *rig = Transform {
        translation: pivot,
        // The rig's local space is Second Life space in the grid frame: the
        // basis change carries it into Bevy's Y-up world.
        rotation: sl_to_bevy_rotation().mul_quat(frame),
        scale: Vec3::splat(scale),
    };
}

/// The pointer / camera / occlusion inputs the gizmo interaction reads,
/// bundled as one [`SystemParam`] to stay inside Bevy's system-parameter
/// limit.
#[derive(SystemParam)]
pub(crate) struct GizmoPointer<'w, 's> {
    /// The mouse buttons.
    buttons: Res<'w, ButtonInput<MouseButton>>,
    /// The keyboard, for the Alt (camera-orbit) guard.
    keyboard: Res<'w, ButtonInput<KeyCode>>,
    /// The `bevy_ui` hover map, for the UI-occlusion guard.
    hover_map: Res<'w, HoverMap>,
    /// Pickability, for the UI-occlusion guard.
    pickables: Query<'w, 's, &'static Pickable>,
    /// Node sizes, for the UI-occlusion guard.
    node_sizes: Query<'w, 's, &'static ComputedNode>,
    /// Whether a UI node took this frame's press while it was still alive,
    /// for the UI-occlusion guard: a node its own press despawns leaves a
    /// hover entry the hover-map test reads as no UI at all.
    ui_claim: Option<Res<'w, crate::ui::UiPointerClaim>>,
    /// The window, for the cursor position.
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    /// The world camera, to build the pick ray (the overlay camera shares its
    /// pose and projection).
    cameras: Query<'w, 's, (&'static Camera, &'static GlobalTransform), With<ViewerCamera>>,
}

/// The rig's own entities, bundled as one
/// [`SystemParam`]: the handles a pick hits, the
/// root whose scale sets the drag's screen-to-world ratio, the snap guides a drag
/// owns, and the assets and commands that spawn and despawn them.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct GizmoRig<'w, 's> {
    /// The handle entities and which part each is.
    handles: Query<'w, 's, (Entity, &'static GizmoHandle)>,
    /// The ray cast that hits them.
    ray_cast: MeshRayCast<'w, 's>,
    /// The rig root, whose scale is the constant-screen-size factor.
    rigs: Query<'w, 's, &'static Transform, With<GizmoRoot>>,
    /// The snap-guide rulers, which live exactly as long as a drag.
    guides: Query<'w, 's, Entity, With<SnapGuideRoot>>,
    /// The shared meshes / materials a ruler is built from.
    assets: Res<'w, GizmoAssets>,
    /// What spawns and despawns them.
    commands: Commands<'w, 's>,
}

/// What a drag reads and writes, bundled as one
/// [`SystemParam`]: the selected objects, their
/// world and Second Life state, and the wire updates the drag streams.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct DragTargets<'w, 's> {
    /// The objects being dragged.
    selection: Res<'w, SelectionSet>,
    /// The object model, for permissions, parents and geometry.
    state: Res<'w, ObjectState>,
    /// World transforms, for the pivot and each object's start pose.
    globals: Query<'w, 's, &'static GlobalTransform>,
    /// The Second Life motion state the drag rewrites.
    motions: Query<'w, 's, (&'static mut ObjectSlMotion, &'static SceneObject)>,
    /// The Bevy transforms it rewrites alongside.
    transforms: EditTransformQuery<'w, 's>,
    /// Where the `ObjectUpdate`s go.
    commands: MessageWriter<'w, SlCommand>,
}

/// The hover + drag state machine. Runs before the selection's pointer
/// handler ([`crate::edit_selection`] orders itself after this) so a press on
/// a handle claims the pointer first.
pub(crate) fn drive_gizmo_interaction(
    tool: Res<EditToolState>,
    pointer: GizmoPointer,
    time: Res<Time>,
    mut interaction: ResMut<GizmoInteraction>,
    mut rig: GizmoRig,
    mut targets: DragTargets,
) {
    // The snap-guide ruler lives exactly as long as a translate drag: no
    // drag, no ruler (covers release, tool switch, and deactivation alike).
    if interaction.drag.is_none() {
        let stale: Vec<Entity> = rig.guides.iter().collect();
        for guide in stale {
            rig.commands.entity(guide).despawn();
        }
    }
    if !tool.active || targets.selection.is_empty() {
        interaction.hovered = None;
        interaction.drag = None;
        return;
    }
    let Ok(window) = pointer.windows.single() else {
        return;
    };
    let Ok((camera, camera_transform)) = pointer.cameras.single() else {
        return;
    };
    let buttons = &pointer.buttons;
    let keyboard = &pointer.keyboard;
    let cursor = window.cursor_position();

    // ---- A live drag. -------------------------------------------------------
    if interaction.drag.is_some() {
        if !buttons.pressed(MouseButton::Left) {
            // Release: final send.
            if let Some(drag) = interaction.drag.take()
                && drag.moved
            {
                send_drag_updates(&drag, &tool, &targets.motions, &mut targets.commands);
            }
            return;
        }
        let ray = cursor.and_then(|cursor| camera.viewport_to_world(camera_transform, cursor).ok());
        if let Some(ray) = ray {
            let now = time.elapsed_secs();
            // Take the drag out to appease the borrow checker, put it back after.
            if let Some(mut drag) = interaction.drag.take() {
                update_drag(
                    &mut drag,
                    ray,
                    &tool,
                    &targets.globals,
                    &mut targets.motions,
                    &mut targets.transforms,
                );
                // Shift-drag copy: on the first movement, queue a copy of the
                // selection to leave behind (the reference's `MASK_COPY`
                // translate branch); the original is dragged on. The copy is
                // dispatched — after a copy-permission check — by
                // [`dispatch_shift_drag_copy`]. Queued once per drag.
                if drag.duplicate && !drag.duplicate_sent && drag.moved {
                    drag.duplicate_sent = true;
                    let roots = duplicate_roots(&drag);
                    if !roots.is_empty() {
                        interaction.pending_copy = Some(roots);
                    }
                }
                // A stretch streams at the reference's 10 Hz.
                if matches!(
                    drag.part,
                    GizmoPart::ScaleFace(..) | GizmoPart::ScaleCorner(..)
                ) && drag.moved
                    && now - drag.last_stream >= SCALE_STREAM_INTERVAL
                {
                    drag.last_stream = now;
                    send_drag_updates(&drag, &tool, &targets.motions, &mut targets.commands);
                }
                interaction.drag = Some(drag);
            }
        }
        return;
    }

    // ---- Hover. -------------------------------------------------------------
    let alt = keyboard.pressed(KeyCode::AltLeft) || keyboard.pressed(KeyCode::AltRight);
    let over_ui =
        pointer_over_blocking_ui(&pointer.hover_map, &pointer.pickables, &pointer.node_sizes)
            || pointer
                .ui_claim
                .as_ref()
                .is_some_and(|claim| claim.is_claimed());
    interaction.hovered = None;
    let Some(cursor) = cursor else {
        return;
    };
    if over_ui || alt {
        return;
    }
    let Ok(ray) = camera.viewport_to_world(camera_transform, cursor) else {
        return;
    };
    let hovered = struck_handle(ray, &rig.handles, &mut rig.ray_cast);
    interaction.hovered = hovered;

    // ---- Press: begin a drag. -----------------------------------------------
    if let Some(part) = hovered
        && buttons.just_pressed(MouseButton::Left)
    {
        // Permission gate (the reference disables the manipulator): a stretch
        // needs **modify**; a move / rotate needs **move** (modify, or the
        // object's "anyone can move"). A denied press still claims the pointer
        // (the handle stays hovered, so it is not a selection click) but starts
        // no drag and queues a local-chat notice.
        let needed = if matches!(part, GizmoPart::ScaleFace(..) | GizmoPart::ScaleCorner(..)) {
            EditPerm::Modify
        } else {
            EditPerm::Move
        };
        if let Some(name) = selection_lacking(&targets.selection, &targets.state, needed) {
            interaction.pending_notice = Some(perm_notice(needed, &name));
            return;
        }
        let rig_scale = rig
            .rigs
            .single()
            .map_or(1.0, |transform| transform.scale.x.max(1.0e-3));
        // A held `Shift` on a move handle (whole-object mode) arms the
        // shift-drag copy (the reference's `MASK_COPY`).
        let shift = keyboard.pressed(KeyCode::ShiftLeft) || keyboard.pressed(KeyCode::ShiftRight);
        interaction.drag = begin_drag(
            &DragStart {
                part,
                ray,
                camera_transform,
                rig_scale,
                shift,
                now: time.elapsed_secs(),
            },
            &tool,
            &targets,
        );
        // A translate drag with snapping on shows the reference's white
        // snap-guide ruler; a ring drag its detent tick circle. Crossing
        // either with the cursor engages the grid.
        if let Some(drag) = &interaction.drag
            && tool.snap
        {
            match drag.part {
                GizmoPart::TranslateAxis(axis) => {
                    let axis_world = drag.frame.mul_vec3(axis.unit());
                    let perp = drag.plane_normal.cross(axis_world).normalize_or_zero();
                    if perp != Vec3::ZERO {
                        spawn_snap_guide(
                            &mut rig.commands,
                            &rig.assets,
                            &AxisRuler {
                                pivot_bevy: sl_to_bevy_vec(&vec3_sl(drag.pivot)),
                                pivot_sl: drag.pivot,
                                axis_world_sl: axis_world,
                                perp_world_sl: perp,
                                snap_offset: drag.snap_offset,
                                grid_unit: tool.grid_unit,
                            },
                        );
                    }
                }
                GizmoPart::RotateRing(axis) => {
                    let (axis_a, axis_b) = ring_axes(drag.frame, axis);
                    spawn_rotate_snap_guide(
                        &mut rig.commands,
                        &rig.assets,
                        sl_to_bevy_vec(&vec3_sl(drag.pivot)),
                        axis_a,
                        axis_b,
                        drag.snap_offset,
                        // Anchored so tick k sits where the MARKER lands when
                        // the object's absolute twist is k detents: the
                        // cardinals then mean the object standing at
                        // 0° / 90° / 180° / 270° in the grid frame.
                        drag.start_angle - drag.start_twist,
                    );
                }
                GizmoPart::ScaleFace(axis, positive) => {
                    let sign = if positive { 1.0 } else { -1.0 };
                    let dir = vscale(drag.frame.mul_vec3(axis.unit()), sign);
                    let camera_forward = sl_vec3(bevy_to_sl_vec(*camera_transform.forward()));
                    if let Some(normal) = manip_plane_normal(dir, camera_forward) {
                        let (_axis, p_extent, p_align) = primary_face_fold(&drag.objects, dir);
                        // Stretch-both-sides halves the cursor travel per
                        // unit of size, so the ruler compresses to match.
                        let per_size = if tool.stretch_both {
                            p_align * 0.5
                        } else {
                            p_align
                        };
                        let ticks =
                            face_scale_ticks(drag.start_param, p_extent, tool.grid_unit, per_size);
                        spawn_scale_snap_guide(
                            &mut rig.commands,
                            &rig.assets,
                            sl_to_bevy_vec(&vec3_sl(drag.pivot)),
                            dir,
                            normal.cross(dir).normalize_or_zero(),
                            drag.snap_offset,
                            &ticks,
                        );
                    }
                }
                GizmoPart::ScaleCorner(signs) => {
                    let dir = drag.corner_dir(signs);
                    let camera_forward = sl_vec3(bevy_to_sl_vec(*camera_transform.forward()));
                    if let Some(normal) = manip_plane_normal(dir, camera_forward) {
                        let ticks = corner_scale_ticks(drag.start_param, tool.stretch_both);
                        spawn_scale_snap_guide(
                            &mut rig.commands,
                            &rig.assets,
                            sl_to_bevy_vec(&vec3_sl(drag.pivot)),
                            dir,
                            normal.cross(dir).normalize_or_zero(),
                            drag.snap_offset,
                            &ticks,
                        );
                    }
                }
                _other => {}
            }
        }
    }
}

/// The handle a pointer ray strikes first — the rig's hit test, which the
/// hover (and so the press) makes.
fn struck_handle(
    ray: Ray3d,
    handles: &Query<(Entity, &GizmoHandle)>,
    ray_cast: &mut MeshRayCast,
) -> Option<GizmoPart> {
    let handle_entities: HashSet<Entity> = handles.iter().map(|(entity, _handle)| entity).collect();
    let handle_filter = |entity: Entity| handle_entities.contains(&entity);
    let settings = MeshRayCastSettings::default()
        // The rig is drawn by the overlay camera; the main camera's view
        // visibility for it reads false, so use inherited visibility.
        .with_visibility(bevy::picking::mesh_picking::ray_cast::RayCastVisibility::Visible)
        .with_filter(&handle_filter);
    ray_cast
        .cast_ray(ray, &settings)
        .first()
        .and_then(|(entity, _hit)| handles.get(*entity).ok())
        .map(|(_entity, handle)| handle.part)
}

/// Whether a press along `ray` lands on a handle — so the rig, not the
/// selection gesture, takes it.
pub(crate) fn ray_strikes_handle(
    ray: Ray3d,
    handles: &Query<(Entity, &GizmoHandle)>,
    ray_cast: &mut MeshRayCast,
) -> bool {
    struck_handle(ray, handles, ray_cast).is_some()
}

/// The press that starts a drag: which handle, the ray through the cursor, the
/// view it was cast from, and the three scalars the drag is parameterised by.
#[derive(Clone, Copy)]
struct DragStart<'a> {
    /// The handle pressed.
    part: GizmoPart,
    /// The pick ray through the cursor.
    ray: Ray3d,
    /// The camera the ray came from, whose forward picks the drag plane.
    camera_transform: &'a GlobalTransform,
    /// The rig root's scale — the screen-to-world ratio the drag works in.
    rig_scale: f32,
    /// Whether `Shift` was held, arming the shift-drag copy.
    shift: bool,
    /// The press time, which seeds the stream throttle.
    now: f32,
}

/// Snapshot the selection and the drag geometry at press.
fn begin_drag(start: &DragStart, tool: &EditToolState, targets: &DragTargets) -> Option<GizmoDrag> {
    let &DragStart {
        part,
        ray,
        camera_transform,
        rig_scale,
        shift,
        now,
    } = start;
    let selection = &targets.selection;
    let state = &targets.state;
    let globals = &targets.globals;
    let motions = &targets.motions;
    let pivot_bevy = selection_pivot_bevy(selection, globals)?;
    let pivot = sl_vec3(bevy_to_sl_vec(pivot_bevy));
    // The drag must run in the SAME frame as the drawn rig: stretch object-local,
    // move / rotate the grid frame ([`manipulation_frame`]).
    let frame = manipulation_frame(tool, selection, globals);
    let ray_origin = sl_vec3(bevy_to_sl_vec(ray.origin));
    let ray_dir = sl_vec3(bevy_to_sl_vec(*ray.direction));
    let camera_forward = sl_vec3(bevy_to_sl_vec(*camera_transform.forward()));

    // Per-object snapshots. A selected avatar is moved and turned, never
    // stretched: the reference's `LLManipScale` leaves every avatar out.
    let stretch = matches!(part, GizmoPart::ScaleFace(..) | GizmoPart::ScaleCorner(..));
    let mut objects = Vec::new();
    for node in selection.iter() {
        let Ok((motion, scene)) = motions.get(node.entity) else {
            continue;
        };
        let avatar = scene.category == ObjectCategory::Avatar;
        if avatar && stretch {
            continue;
        }
        let Ok(global) = globals.get(node.entity) else {
            continue;
        };
        let parent = state.parent_entity_of(&node.scoped);
        objects.push(DragObject {
            scoped: node.scoped,
            entity: node.entity,
            geometry: state.geometry_of(&node.scoped),
            is_root: motion.is_root,
            parent,
            start_scale: motion.scale.clone(),
            start_world_pos: sl_vec3(bevy_to_sl_vec(global.translation())),
            start_world_rot: sl_world_rotation(global.rotation()),
            avatar,
        });
    }
    if objects.is_empty() {
        return None;
    }
    // A stretch works on the selection BOUNDING BOX (the reference's
    // `getBBoxOfSelection`): its centre is the drag pivot and its extents
    // carry the corner diagonals, so the box the handles mount on genuinely
    // stretches along the grid axis dragged.
    let (pivot, bbox_ext) = if matches!(part, GizmoPart::ScaleFace(..) | GizmoPart::ScaleCorner(..))
    {
        bbox_from_snapshots(&objects, frame).unwrap_or((pivot, Vec3::ONE))
    } else {
        (pivot, Vec3::ONE)
    };

    let mut drag = GizmoDrag {
        part,
        pivot,
        frame,
        plane_normal: Vec3::Z,
        start_hit: pivot,
        start_param: 0.0,
        start_angle: 0.0,
        start_twist: 0.0,
        last_ring_angle: 0.0,
        accumulated_angle: 0.0,
        // The snap-guide ruler distance scales with the rig, so it sits at
        // the same on-screen spot whatever the camera range.
        snap_offset: rig_scale * SNAP_GUIDE_OFFSET_RIG,
        snap_progress: None,
        readout: String::new(),
        objects,
        moved: false,
        last_stream: now,
        bbox_ext,
        live_box: None,
        duplicate: arms_duplicate(part, shift, tool.edit_linked),
        duplicate_sent: false,
        avatar_poses: Vec::new(),
    };
    match part {
        GizmoPart::TranslateAxis(axis) => {
            let world_axis = frame.mul_vec3(axis.unit());
            let normal = manip_plane_normal(world_axis, camera_forward)?;
            drag.plane_normal = normal;
            drag.start_hit = ray_plane_intersect(ray_origin, ray_dir, pivot, normal)?;
        }
        GizmoPart::TranslatePlane(axis) => {
            let normal = frame.mul_vec3(axis.unit());
            drag.plane_normal = normal;
            drag.start_hit = ray_plane_intersect(ray_origin, ray_dir, pivot, normal)?;
        }
        GizmoPart::RotateRing(axis) => {
            let normal = frame.mul_vec3(axis.unit());
            drag.plane_normal = normal;
            let hit = ray_plane_intersect(ray_origin, ray_dir, pivot, normal)?;
            let (axis_a, axis_b) = ring_axes(frame, axis);
            drag.start_angle = ring_angle(vsub(hit, pivot), axis_a, axis_b);
            drag.last_ring_angle = drag.start_angle;
            // The primary's absolute twist about the axis: the repeatable
            // value the detents quantise.
            drag.start_twist = drag.objects.last().map_or(0.0, |object| {
                crate::edit_math::twist_about_axis(object.start_world_rot, normal)
            });
            // For a ring the snap boundary is the detent tick circle's radius.
            drag.snap_offset = rig_scale * ROTATE_SNAP_GUIDE_RADIUS_RIG;
        }
        GizmoPart::ScaleFace(axis, positive) => {
            // The handle direction follows the GRID frame (the rig's drawn
            // axes); each object folds it onto its own nearest local scale
            // axis when the stretch applies — the reference's `stretchFace`,
            // which is what makes world-frame and local-frame stretching
            // genuinely different modes.
            let sign = if positive { 1.0 } else { -1.0 };
            let dir = vscale(frame.mul_vec3(axis.unit()), sign);
            drag.start_param = closest_line_param(pivot, dir, ray_origin, ray_dir)?;
        }
        GizmoPart::ScaleCorner(signs) => {
            let dir = drag.corner_dir(signs);
            let param = closest_line_param(pivot, dir, ray_origin, ray_dir)?;
            if param.abs() < 1.0e-4 {
                return None;
            }
            drag.start_param = param;
        }
    }
    Some(drag)
}

/// The two in-plane orthonormal axes a ring's angle is measured against.
fn ring_axes(frame: Quat, axis: GizmoAxis) -> (Vec3, Vec3) {
    match axis {
        GizmoAxis::X => (frame.mul_vec3(Vec3::Y), frame.mul_vec3(Vec3::Z)),
        GizmoAxis::Y => (frame.mul_vec3(Vec3::Z), frame.mul_vec3(Vec3::X)),
        GizmoAxis::Z => (frame.mul_vec3(Vec3::X), frame.mul_vec3(Vec3::Y)),
    }
}

/// A `Vector` (Second Life wire type) as a glam [`Vec3`].
const fn sl_vec3(vector: Vector) -> Vec3 {
    Vec3::new(vector.x, vector.y, vector.z)
}

/// A glam [`Vec3`] as the wire `Vector`.
const fn vec3_sl(vector: Vec3) -> Vector {
    Vector {
        x: vector.x,
        y: vector.y,
        z: vector.z,
    }
}

/// Advance a drag from the current mouse ray: compute each object's new
/// transform, apply it locally (entity + `ObjectSlMotion` echo), and mark the
/// drag moved.
fn update_drag(
    drag: &mut GizmoDrag,
    ray: Ray3d,
    tool: &EditToolState,
    globals: &Query<&GlobalTransform>,
    motions: &mut Query<(&mut ObjectSlMotion, &SceneObject)>,
    transforms: &mut EditTransformQuery,
) {
    apply_drag_frame(drag, ray, tool, globals, motions, transforms);
    // Read the avatars' poses back while they are what this frame wrote.
    if drag.moved {
        drag.avatar_poses = drag
            .objects
            .iter()
            .filter(|object| object.avatar)
            .filter_map(|object| {
                let (motion, _scene) = motions.get(object.entity).ok()?;
                Some((
                    object.scoped,
                    motion.position.clone(),
                    motion.rotation.clone(),
                ))
            })
            .collect();
    }
}

/// One drag frame: intersect `ray` with the drag geometry and apply the
/// resulting move / turn / stretch to every dragged object (see
/// [`update_drag`], which wraps it).
fn apply_drag_frame(
    drag: &mut GizmoDrag,
    ray: Ray3d,
    tool: &EditToolState,
    globals: &Query<&GlobalTransform>,
    motions: &mut Query<(&mut ObjectSlMotion, &SceneObject)>,
    transforms: &mut EditTransformQuery,
) {
    let ray_origin = sl_vec3(bevy_to_sl_vec(ray.origin));
    let ray_dir = sl_vec3(bevy_to_sl_vec(*ray.direction));

    match drag.part {
        GizmoPart::TranslateAxis(axis) => {
            let world_axis = drag.frame.mul_vec3(axis.unit());
            let Some(hit) = ray_plane_intersect(ray_origin, ray_dir, drag.pivot, drag.plane_normal)
            else {
                return;
            };
            let mut distance = project_onto_axis(vsub(hit, drag.start_hit), world_axis);
            // The reference's snap regime: the grid engages only once the
            // cursor strays past the white snap-guide ruler (its off-axis
            // distance in the drag plane crosses `snap_offset`); near the
            // axis the drag stays free.
            let from_pivot = vsub(hit, drag.pivot);
            let off_axis = vsub(from_pivot, vscale(world_axis, from_pivot.dot(world_axis)));
            if tool.snap && off_axis.length() > drag.snap_offset {
                // Snap the moved coordinate (pivot + distance along the axis)
                // to the absolute grid along that axis.
                let coord =
                    project_onto_axis(vadd(drag.pivot, vscale(world_axis, distance)), world_axis);
                let snapped = snap_to_grid(coord, tool.grid_unit);
                distance += snapped - coord;
                // The guide highlights the grid mark being held.
                drag.snap_progress = Some(snapped - project_onto_axis(drag.pivot, world_axis));
            } else {
                drag.snap_progress = None;
            }
            let delta = vscale(world_axis, distance);
            let moved_pivot = vadd(drag.pivot, delta);
            drag.readout = format!(
                "X {:.3}  Y {:.3}  Z {:.3}",
                moved_pivot.x, moved_pivot.y, moved_pivot.z
            );
            apply_translate(drag, delta, globals, motions, transforms);
        }
        GizmoPart::TranslatePlane(_axis) => {
            let Some(hit) = ray_plane_intersect(ray_origin, ray_dir, drag.pivot, drag.plane_normal)
            else {
                return;
            };
            let mut delta = vsub(hit, drag.start_hit);
            if tool.snap {
                // Snap both in-plane coordinates to the grid.
                let target = vadd(drag.pivot, delta);
                let snapped = Vec3::new(
                    snap_to_grid(target.x, tool.grid_unit),
                    snap_to_grid(target.y, tool.grid_unit),
                    snap_to_grid(target.z, tool.grid_unit),
                );
                // Keep the snap inside the drag plane: project the snap
                // correction off the plane normal.
                let correction = vsub(snapped, target);
                let in_plane = vsub(
                    correction,
                    vscale(drag.plane_normal, correction.dot(drag.plane_normal)),
                );
                delta = vadd(delta, in_plane);
            }
            let moved_pivot = vadd(drag.pivot, delta);
            drag.readout = format!(
                "X {:.3}  Y {:.3}  Z {:.3}",
                moved_pivot.x, moved_pivot.y, moved_pivot.z
            );
            apply_translate(drag, delta, globals, motions, transforms);
        }
        GizmoPart::RotateRing(axis) => {
            let Some(hit) = ray_plane_intersect(ray_origin, ray_dir, drag.pivot, drag.plane_normal)
            else {
                return;
            };
            let (axis_a, axis_b) = ring_axes(drag.frame, axis);
            let angle = ring_angle(vsub(hit, drag.pivot), axis_a, axis_b);
            // Accumulate a continuous, wrap-free rotation: wrap only the
            // per-frame *step* into (-π, π], so crossing the atan2 seam never
            // jumps the total by a full turn (and multi-turn drags keep
            // counting).
            drag.accumulated_angle += crate::edit_math::wrap_angle(angle - drag.last_ring_angle);
            drag.last_ring_angle = angle;
            let mut delta_angle = drag.accumulated_angle;
            // The reference's rotate snap regime: the detents engage only
            // once the cursor is outside the tick circle; inside the ring
            // the rotation stays free.
            let from_pivot = vsub(hit, drag.pivot);
            let in_plane = vsub(
                from_pivot,
                vscale(drag.plane_normal, from_pivot.dot(drag.plane_normal)),
            );
            if tool.snap && in_plane.length() > drag.snap_offset {
                // Quantise the object's ABSOLUTE twist about the axis (not
                // the grab-relative delta), so snapped rotations land on
                // repeatable orientations — 0° / 90° / 180° / 270° in the
                // grid frame whatever the grab point.
                let snapped_total =
                    snap_angle(drag.start_twist + delta_angle, SNAP_ANGLE_DEG.to_radians());
                delta_angle = snapped_total - drag.start_twist;
                // The guide highlights the detent being held.
                drag.snap_progress = Some(drag.start_angle + delta_angle);
            } else {
                drag.snap_progress = None;
            }
            // The read-out shows the object's absolute angle about the axis
            // (matching the build floater's rotation fields), normalized to
            // [0°, 360°).
            drag.readout = format!(
                "{:.2}\u{b0}",
                (drag.start_twist + delta_angle)
                    .to_degrees()
                    .rem_euclid(360.0)
            );
            let delta = Quat::from_axis_angle(drag.plane_normal, delta_angle);
            apply_rotate(drag, delta, globals, motions, transforms);
        }
        GizmoPart::ScaleFace(axis, positive) => {
            let sign = if positive { 1.0 } else { -1.0 };
            let dir = vscale(drag.frame.mul_vec3(axis.unit()), sign);
            let Some(param) = closest_line_param(drag.pivot, dir, ray_origin, ray_dir) else {
                return;
            };
            let mut travel = param - drag.start_param;
            // The PRIMARY's fold of the (possibly world-frame) drag onto its
            // nearest local scale axis — what the snap ladder and read-out
            // are labelled in.
            let (_fold_axis, p_extent, p_align) = primary_face_fold(&drag.objects, dir);
            // Stretch-both-sides moves BOTH box faces equally, so the same
            // cursor travel produces twice the size change.
            let size_mult = if tool.stretch_both { 2.0 } else { 1.0 };
            // Cursor travel per unit of primary local size.
            let per_size = p_align / size_mult;
            // The scale snap regime, like translate: the size ruler engages
            // only once the cursor strays off the handle's line past the
            // guide. Snapping quantises the PRIMARY's local extent to the
            // absolute grid; the cursor travel follows through the mapping.
            if tool.snap
                && off_line_distance(ray_origin, ray_dir, drag.pivot, dir)
                    .is_some_and(|distance| distance > drag.snap_offset)
            {
                let snapped =
                    clamp_scale(snap_to_grid(p_extent + travel / per_size, tool.grid_unit));
                travel = (snapped - p_extent) * per_size;
                // The guide highlights the held size mark, in cursor
                // (line-param) space.
                drag.snap_progress = Some(drag.start_param + travel);
            } else {
                drag.snap_progress = None;
            }
            drag.readout = format!("{:.3} m", clamp_scale(p_extent + travel / per_size));
            // The display box changes on the dragged axis ALONE: the grabbed
            // side follows the cursor; with stretch-both-sides the opposite
            // face mirrors it (centre fixed), otherwise it stays pinned (the
            // centre shifts half the travel toward the grab).
            let ext_grow = if tool.stretch_both {
                travel
            } else {
                travel * 0.5
            };
            let mut ext = drag.bbox_ext;
            match axis {
                GizmoAxis::X => ext.x = (ext.x + ext_grow).max(0.01),
                GizmoAxis::Y => ext.y = (ext.y + ext_grow).max(0.01),
                GizmoAxis::Z => ext.z = (ext.z + ext_grow).max(0.01),
            }
            let center = if tool.stretch_both {
                drag.pivot
            } else {
                vadd(drag.pivot, vscale(dir, travel * 0.5))
            };
            drag.live_box = Some((center, ext));
            apply_face_scale(drag, dir, travel * size_mult, tool, motions, transforms);
        }
        GizmoPart::ScaleCorner(signs) => {
            let dir = drag.corner_dir(signs);
            let Some(param) = closest_line_param(drag.pivot, dir, ray_origin, ray_dir) else {
                return;
            };
            let ratio = (param / drag.start_param).clamp(0.01, 100.0);
            // With stretch-both-sides OFF the reference halves the cursor
            // mapping (`0.5 + t/2`, `dragCorner`): the box grows one way
            // only — about the opposite corner — so the dragged corner needs
            // twice the travel for the same factor.
            let mut factor = if tool.stretch_both {
                ratio
            } else {
                0.5 + ratio * 0.5
            };
            // The corner's snap regime quantises the uniform factor to
            // quarter steps (the guide's ×0.25 tick ladder, with the ×0.5
            // multiples and ×1.0 marked large).
            if tool.snap
                && off_line_distance(ray_origin, ray_dir, drag.pivot, dir)
                    .is_some_and(|distance| distance > drag.snap_offset)
            {
                factor = ((factor / CORNER_FACTOR_STEP).round() * CORNER_FACTOR_STEP)
                    .max(CORNER_FACTOR_STEP);
                // The guide highlights the held factor, back in cursor
                // (line-param) space through the same mapping.
                let marker_ratio = if tool.stretch_both {
                    factor
                } else {
                    (factor - 0.5) * 2.0
                };
                drag.snap_progress = Some(marker_ratio * drag.start_param);
            } else {
                drag.snap_progress = None;
            }
            // One SHARED factor clamp (the reference's): the whole selection
            // keeps its proportions when an object hits the prim size limits.
            factor = clamp_corner_factor(factor, &drag.objects);
            drag.readout = format!("\u{d7}{factor:.2}");
            // The display box scales by the factor about the mode's pivot
            // (centre, or the opposite corner without stretch-both-sides).
            let scale_about = if tool.stretch_both {
                drag.pivot
            } else {
                vsub(drag.pivot, vscale(dir, drag.start_param))
            };
            let center = vadd(scale_about, vscale(vsub(drag.pivot, scale_about), factor));
            drag.live_box = Some((center, vscale(drag.bbox_ext, factor).max(Vec3::splat(0.01))));
            apply_corner_scale(drag, factor, dir, tool, motions, transforms);
        }
    }
}

/// The primary (last-selected) object's fold of a face-stretch drag direction
/// onto its own nearest local scale axis: the axis, its start extent, and the
/// (guarded) alignment — the reference's `nearestAxis` half of `stretchFace`,
/// shared by the drag, the snap ladder, and the read-out.
///
/// It reads only the drag's objects (the primary is the last), which is all a
/// test needs to build.
fn primary_face_fold(objects: &[DragObject], world_dir: Vec3) -> (GizmoAxis, f32, f32) {
    let primary = objects.last();
    let primary_rot = primary.map_or(Quat::IDENTITY, |object| object.start_world_rot);
    let local_dir = primary_rot.inverse().mul_vec3(world_dir);
    let (index, _sign, alignment) = nearest_local_axis(local_dir);
    let axis = match index {
        0 => GizmoAxis::X,
        1 => GizmoAxis::Y,
        _other => GizmoAxis::Z,
    };
    let extent = primary.map_or(1.0, |object| axis_component(&object.start_scale, axis));
    (axis, extent, alignment.max(1.0e-4))
}

/// The shared corner-stretch factor range that keeps EVERY dragged object's
/// scale components inside the prim size limits — the reference's global
/// factor clamp, which preserves the selection's proportions instead of
/// distorting whichever object saturates first.
fn clamp_corner_factor(factor: f32, objects: &[DragObject]) -> f32 {
    let mut max_factor = MAX_PRIM_SCALE / MIN_PRIM_SCALE;
    let mut min_factor = MIN_PRIM_SCALE / MAX_PRIM_SCALE;
    for object in objects {
        for component in [
            object.start_scale.x,
            object.start_scale.y,
            object.start_scale.z,
        ] {
            let component = component.max(1.0e-4);
            max_factor = max_factor.min(MAX_PRIM_SCALE / component);
            min_factor = min_factor.max(MIN_PRIM_SCALE / component);
        }
    }
    factor.clamp(min_factor, max_factor.max(min_factor))
}

/// The perpendicular distance of the mouse ray from the drag line, measured in
/// the camera-facing plane through the line — the "how far off the handle's
/// axis is the cursor" the scale snap regime keys on. `None` when the view is
/// degenerate (line towards the camera).
fn off_line_distance(ray_origin: Vec3, ray_dir: Vec3, pivot: Vec3, dir: Vec3) -> Option<f32> {
    let normal = manip_plane_normal(dir, ray_dir)?;
    let hit = ray_plane_intersect(ray_origin, ray_dir, pivot, normal)?;
    let from_pivot = vsub(hit, pivot);
    Some(vsub(from_pivot, vscale(dir, from_pivot.dot(dir))).length())
}

/// Apply a world-space translation `delta` to every dragged object.
fn apply_translate(
    drag: &mut GizmoDrag,
    delta: Vec3,
    globals: &Query<&GlobalTransform>,
    motions: &mut Query<(&mut ObjectSlMotion, &SceneObject)>,
    transforms: &mut EditTransformQuery,
) {
    if delta.length_squared() > 1.0e-10 {
        drag.moved = true;
    } else if !drag.moved {
        return;
    }
    for object in &drag.objects {
        let new_world = vadd(object.start_world_pos, delta);
        let new_wire = if object.is_root {
            vec3_sl(new_world)
        } else {
            // A linked part's wire position is parent-relative: carry the new
            // world point into the parent's frame.
            match parent_local_point(object, new_world, globals) {
                Some(local) => vec3_sl(local),
                None => continue,
            }
        };
        write_object_edit(object, Some(new_wire), None, None, motions, transforms);
    }
}

/// Apply a world-space rotation `delta` about the pivot to every dragged
/// object.
fn apply_rotate(
    drag: &mut GizmoDrag,
    delta: Quat,
    globals: &Query<&GlobalTransform>,
    motions: &mut Query<(&mut ObjectSlMotion, &SceneObject)>,
    transforms: &mut EditTransformQuery,
) {
    if delta.angle_between(Quat::IDENTITY) > 1.0e-5 {
        drag.moved = true;
    } else if !drag.moved {
        return;
    }
    for object in &drag.objects {
        let new_world_rot = delta.mul_quat(object.start_world_rot).normalize();
        let new_world_pos = vadd(
            drag.pivot,
            delta.mul_vec3(vsub(object.start_world_pos, drag.pivot)),
        );
        let (new_pos, new_rot) = if object.is_root {
            (vec3_sl(new_world_pos), quat_to_rotation(new_world_rot))
        } else {
            let Some(local_pos) = parent_local_point(object, new_world_pos, globals) else {
                continue;
            };
            let Some(local_rot) = parent_local_rotation(object, new_world_rot, globals) else {
                continue;
            };
            (vec3_sl(local_pos), local_rot)
        };
        write_object_edit(
            object,
            Some(new_pos),
            Some(new_rot),
            None,
            motions,
            transforms,
        );
    }
}

/// Apply a face-handle stretch, the reference's `stretchFace`: each object
/// folds the world drag onto its own **nearest local scale axis** (delta
/// divided by the alignment, so its world extent along the drag grows by the
/// dragged amount), holding the opposite face (or the centre, with
/// stretch-both-sides) in place.
fn apply_face_scale(
    drag: &mut GizmoDrag,
    world_dir: Vec3,
    extent_delta: f32,
    tool: &EditToolState,
    motions: &mut Query<(&mut ObjectSlMotion, &SceneObject)>,
    transforms: &mut EditTransformQuery,
) {
    if extent_delta.abs() > 1.0e-6 {
        drag.moved = true;
    } else if !drag.moved {
        return;
    }
    for object in &drag.objects {
        // The drag direction in this object's own frame picks the affected
        // local axis; the delta divides by the alignment (`stretchFace`'s
        // `delta_local_mag / (axis · dir_local)`).
        let local_dir = object.start_world_rot.inverse().mul_vec3(world_dir);
        let (index, axis_sign, alignment) = nearest_local_axis(local_dir);
        if alignment < 1.0e-4 {
            continue;
        }
        let axis = match index {
            0 => GizmoAxis::X,
            1 => GizmoAxis::Y,
            _other => GizmoAxis::Z,
        };
        let start_extent = axis_component(&object.start_scale, axis);
        let new_extent = clamp_scale(start_extent + extent_delta / alignment);
        let actual_delta = new_extent - start_extent;
        let mut new_scale = object.start_scale.clone();
        set_axis_component(&mut new_scale, axis, new_extent);
        // Without stretch-both-sides the opposite face stays put: the centre
        // shifts half the growth along the object's own (world-ised) dragged
        // local axis — the reference's `axis * 0.5 * desired_delta_size`. A
        // linked part keeps its parent-relative position.
        let new_position = if tool.stretch_both || !object.is_root {
            None
        } else {
            let world_axis = vscale(object.start_world_rot.mul_vec3(axis.unit()), axis_sign);
            let shift = vscale(world_axis, actual_delta * 0.5);
            Some(vec3_sl(vadd(object.start_world_pos, shift)))
        };
        write_object_edit(
            object,
            new_position,
            None,
            Some(new_scale),
            motions,
            transforms,
        );
    }
}

/// Apply a corner-handle stretch: a uniform factor, about the selection
/// centre with stretch-both-sides on, or about the **opposite corner** (the
/// grab point mirrored through the pivot — the reference's
/// `mDragFarHitGlobal`) with it off, so the far corner stays put.
fn apply_corner_scale(
    drag: &mut GizmoDrag,
    factor: f32,
    world_dir: Vec3,
    tool: &EditToolState,
    motions: &mut Query<(&mut ObjectSlMotion, &SceneObject)>,
    transforms: &mut EditTransformQuery,
) {
    if (factor - 1.0).abs() > 1.0e-6 {
        drag.moved = true;
    } else if !drag.moved {
        return;
    }
    let scale_about = if tool.stretch_both {
        drag.pivot
    } else {
        vsub(drag.pivot, vscale(world_dir, drag.start_param))
    };
    for object in &drag.objects {
        // The shared factor is pre-clamped (`clamp_corner_factor`); the
        // per-component clamp is only a belt-and-braces guard.
        let new_scale = Vector {
            x: clamp_scale(object.start_scale.x * factor),
            y: clamp_scale(object.start_scale.y * factor),
            z: clamp_scale(object.start_scale.z * factor),
        };
        // Positions scale about the mode's pivot point.
        let new_world = vadd(
            scale_about,
            vscale(vsub(object.start_world_pos, scale_about), factor),
        );
        let new_position = object.is_root.then(|| vec3_sl(new_world));
        write_object_edit(
            object,
            new_position,
            None,
            Some(new_scale),
            motions,
            transforms,
        );
    }
}

/// One component of a `Vector` by axis.
const fn axis_component(vector: &Vector, axis: GizmoAxis) -> f32 {
    match axis {
        GizmoAxis::X => vector.x,
        GizmoAxis::Y => vector.y,
        GizmoAxis::Z => vector.z,
    }
}

/// Set one component of a `Vector` by axis.
const fn set_axis_component(vector: &mut Vector, axis: GizmoAxis, value: f32) {
    match axis {
        GizmoAxis::X => vector.x = value,
        GizmoAxis::Y => vector.y = value,
        GizmoAxis::Z => vector.z = value,
    }
}

/// Carry a Second Life **world** point into a linked part's parent frame (the
/// wire frame its position updates use), via the parent entity's global
/// transform.
fn parent_local_point(
    object: &DragObject,
    world: Vec3,
    globals: &Query<&GlobalTransform>,
) -> Option<Vec3> {
    let parent = object.parent?;
    let parent_global = globals.get(parent).ok()?;
    let world_bevy = sl_to_bevy_vec(&vec3_sl(world));
    Some(
        parent_global
            .affine()
            .inverse()
            .transform_point3(world_bevy),
    )
}

/// Carry a Second Life **world** rotation into a linked part's parent frame.
fn parent_local_rotation(
    object: &DragObject,
    world_rot: Quat,
    globals: &Query<&GlobalTransform>,
) -> Option<Rotation> {
    let parent = object.parent?;
    let parent_global = globals.get(parent).ok()?;
    let world_bevy = sl_to_bevy_rotation().mul_quat(world_rot);
    let local = parent_global.rotation().inverse().mul_quat(world_bevy);
    Some(quat_to_rotation(local.normalize()))
}

/// Apply one object's new wire-frame values to its `ObjectSlMotion` mirror and
/// its scene transforms — the local echo of an edit.
fn write_object_edit(
    object: &DragObject,
    position: Option<Vector>,
    rotation: Option<Rotation>,
    scale: Option<Vector>,
    motions: &mut Query<(&mut ObjectSlMotion, &SceneObject)>,
    transforms: &mut EditTransformQuery,
) {
    let Ok((mut motion, scene)) = motions.get_mut(object.entity) else {
        return;
    };
    if let Some(position) = position {
        motion.position = position;
    }
    if let Some(rotation) = rotation {
        motion.rotation = rotation;
    }
    if let Some(scale) = scale {
        motion.scale = scale;
    }
    let motion = motion.clone();
    write_back_motion(&motion, scene, object.entity, object.geometry, transforms);
}

/// Write an [`ObjectSlMotion`]'s values onto the scene: the object entity's
/// transform (position + rotation, the [`crate::objects`] frame conventions)
/// and — for the plainly scaled categories — the geometry holder's scale.
/// Shared by the gizmo drags and the build floater's numeric commits.
pub(crate) fn write_back_motion(
    motion: &ObjectSlMotion,
    scene: &SceneObject,
    entity: Entity,
    geometry: Option<Entity>,
    transforms: &mut EditTransformQuery,
) {
    if let Ok(mut transform) = transforms.get_mut(entity) {
        if motion.is_root {
            transform.translation = sl_to_bevy_vec(&motion.position);
            transform.rotation = sl_to_bevy_object_rotation(&motion.rotation);
        } else {
            transform.translation =
                Vec3::new(motion.position.x, motion.position.y, motion.position.z);
            transform.rotation = sl_rotation_to_quat(&motion.rotation);
        }
    }
    // Only the categories whose holder carries the plain anisotropic scale
    // get the live scale echo; trees / grass holders are special and are left
    // to the simulator's authoritative update. (A flexi prim's identity
    // holder is briefly overwritten here, then restored by the simulator's
    // echo re-running `holder_transform` — an accepted transient.)
    if matches!(
        scene.category,
        ObjectCategory::Prim | ObjectCategory::Sculpt | ObjectCategory::Mesh
    ) && let Some(geometry) = geometry
        && let Ok(mut holder) = transforms.get_mut(geometry)
    {
        holder.scale = Vec3::new(motion.scale.x, motion.scale.y, motion.scale.z);
    }
}

/// Whether a press arms the **Shift-drag copy**: a held `Shift` on a
/// **move** handle (translate axis or plane) in whole-object mode — the
/// reference's `MASK_COPY` translate branch, which it blocks while editing
/// linked parts (`!selectGetNoIndividual()`).
const fn arms_duplicate(part: GizmoPart, shift: bool, edit_linked: bool) -> bool {
    shift
        && !edit_linked
        && matches!(
            part,
            GizmoPart::TranslateAxis(_) | GizmoPart::TranslatePlane(_)
        )
}

/// The linkset roots a Shift-drag copy duplicates: the dragged objects that are
/// roots (whole-object mode — the only mode the copy arms in — selects roots),
/// deduplicated. Matches the reference's `SEND_ONLY_ROOTS`.
fn duplicate_roots(drag: &GizmoDrag) -> Vec<ScopedObjectId> {
    let mut roots: Vec<ScopedObjectId> = Vec::new();
    for object in &drag.objects {
        if object.is_root && !roots.contains(&object.scoped) {
            roots.push(object.scoped);
        }
    }
    roots
}

/// Dispatch the queued gizmo edit side-effects: emit any permission-denied
/// notice a blocked press left, then, for a Shift-drag copy, send one
/// `ObjectDuplicate` ([`Command::DuplicateObjects`]) at **zero** offset (the
/// reference's `selectDuplicate(zero, false)` — the simulator drops an
/// unselected copy in place, the original having been dragged on) when every
/// root is copy-permitted, else post the reference's `NoCopyPermsNoObject`
/// no-copy alert to local chat.
fn dispatch_shift_drag_copy(
    mut interaction: ResMut<GizmoInteraction>,
    selection: Res<SelectionSet>,
    state: Res<ObjectState>,
    mut commands: MessageWriter<SlCommand>,
    mut notices: MessageWriter<LocalChatNotice>,
    rlv: RlvGate,
) {
    // A manipulator press we lacked permission for queued a notice.
    if let Some(text) = interaction.pending_notice.take() {
        notices.write(LocalChatNotice::new(text));
    }
    let Some(roots) = interaction.pending_copy.take() else {
        return;
    };
    if roots.is_empty() {
        return;
    }
    // A copy is refused where a delete would be (`LLSelectMgr::
    // selectDuplicate` asks `rlvCanDeleteOrReturn`).
    if selection
        .iter()
        .any(|node| !rlv.allows_delete_or_return(node.scoped))
    {
        info!("gizmos: RLV forbids duplicating the selection");
        return;
    }
    if let Some(name) = selection_lacking(&selection, &state, EditPerm::Copy) {
        debug!("gizmos: shift-drag copy blocked, no copy permission on {name:?}");
        notices.write(LocalChatNotice::new(perm_notice(EditPerm::Copy, &name)));
        return;
    }
    debug!("gizmos: shift-drag copy of {} root(s)", roots.len());
    commands.write(SlCommand(Command::DuplicateObjects {
        local_ids: roots,
        offset: Vector {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        group_id: None,
    }));
}

/// The permission a build modification needs — read off the object's
/// agent-relative `update_flags` ([`ObjectState::agent_can_modify`] etc.), the
/// signal the reference viewer's `permModify` / `permMove` / `permCopy` use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EditPerm {
    /// Modify the object (scale / shape / texture / material / flags).
    Modify,
    /// Move the object (position / rotation) — modify, or the object's
    /// "anyone can move" flag.
    Move,
    /// Copy the object (a Shift-drag duplicate).
    Copy,
}

impl EditPerm {
    /// Whether `state` grants this permission on `scoped`.
    pub(crate) fn granted(self, state: &ObjectState, scoped: &ScopedObjectId) -> bool {
        match self {
            Self::Modify => state.agent_can_modify(scoped),
            Self::Move => state.agent_can_move(scoped),
            Self::Copy => state.agent_can_copy(scoped),
        }
    }

    /// The verb for the permission-denied notice.
    const fn verb(self) -> &'static str {
        match self {
            Self::Modify => "modify",
            Self::Move => "move",
            Self::Copy => "copy",
        }
    }
}

/// The first selected object the agent lacks `perm` on (by its name, for the
/// notice), or `None` when the whole selection is permitted. Reads the
/// agent-relative `update_flags`; an untracked object reads permitted, so a
/// transient tracking gap never false-blocks (the simulator arbitrates).
pub(crate) fn selection_lacking(
    selection: &SelectionSet,
    state: &ObjectState,
    perm: EditPerm,
) -> Option<String> {
    selection.iter().find_map(|node| {
        (!perm.granted(state, &node.scoped)).then(|| {
            node.properties
                .as_ref()
                .map_or_else(String::new, |properties| properties.name.clone())
        })
    })
}

/// The local-chat notice text for a build modification blocked for lack of
/// `perm` (the reference's `NoCopyPermsNoObject`-style alert).
pub(crate) fn perm_notice(perm: EditPerm, name: &str) -> String {
    let verb = perm.verb();
    if name.is_empty() {
        format!("Build Tools: you do not have permission to {verb} that object.")
    } else {
        format!("Build Tools: you do not have permission to {verb} \u{201c}{name}\u{201d}.")
    }
}

/// Send the drag's final (or streamed) `MultipleObjectUpdate`s: one per
/// dragged object, with the changed components and the linked-set / uniform
/// flags the reference sets.
fn send_drag_updates(
    drag: &GizmoDrag,
    tool: &EditToolState,
    motions: &Query<(&mut ObjectSlMotion, &SceneObject)>,
    commands: &mut MessageWriter<SlCommand>,
) {
    for object in &drag.objects {
        // An avatar's move is this viewer's alone: no grid moves an avatar
        // for an object update (the reference sends one, which is ignored).
        if object.avatar {
            continue;
        }
        let Ok((motion, _scene)) = motions.get(object.entity) else {
            continue;
        };
        let transform = match drag.part {
            GizmoPart::TranslateAxis(..) | GizmoPart::TranslatePlane(..) => ObjectTransform {
                position: Some(motion.position.clone()),
                group: !tool.edit_linked,
                ..Default::default()
            },
            GizmoPart::RotateRing(..) => ObjectTransform {
                // Rotation and position together: rotating about the
                // selection pivot moves every non-pivot object.
                position: Some(motion.position.clone()),
                rotation: Some(motion.rotation.clone()),
                group: !tool.edit_linked,
                ..Default::default()
            },
            GizmoPart::ScaleFace(..) | GizmoPart::ScaleCorner(..) => ObjectTransform {
                position: Some(motion.position.clone()),
                scale: Some(motion.scale.clone()),
                group: !tool.edit_linked,
                // The reference sets `UPD_UNIFORM` only on a CORNER drag with
                // stretch-both-sides — never on a face drag, where the sim
                // could take it as licence to scale every axis.
                uniform: matches!(drag.part, GizmoPart::ScaleCorner(..)) && tool.stretch_both,
                ..Default::default()
            },
        };
        debug!(
            "gizmos: sending {:?} update for {:?} (type byte {:#04x})",
            drag.part,
            object.scoped,
            transform.type_byte()
        );
        commands.write(SlCommand(Command::UpdateObject {
            local_id: object.scoped,
            transform,
        }));
    }
}

/// Tint the hovered / dragged handle with the highlight material, and restore
/// the part colour otherwise.
fn tint_gizmo_handles(
    interaction: Res<GizmoInteraction>,
    assets: Res<GizmoAssets>,
    mut handles: Query<(&GizmoHandle, &mut MeshMaterial3d<StandardMaterial>)>,
) {
    if !interaction.is_changed() {
        return;
    }
    let active = interaction
        .drag
        .as_ref()
        .map(|drag| drag.part)
        .or(interaction.hovered);
    for (handle, mut material) in &mut handles {
        let want = if Some(handle.part) == active {
            assets.hover.clone()
        } else {
            match handle.part {
                GizmoPart::TranslateAxis(axis)
                | GizmoPart::RotateRing(axis)
                | GizmoPart::ScaleFace(axis, _) => assets
                    .axis
                    .get(axis.index())
                    .unwrap_or(&assets.corner)
                    .clone(),
                GizmoPart::TranslatePlane(axis) => assets
                    .pad_axis
                    .get(axis.index())
                    .unwrap_or(&assets.corner)
                    .clone(),
                GizmoPart::ScaleCorner(..) => assets.corner.clone(),
            }
        };
        if material.0 != want {
            material.0 = want;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DragObject, EditPerm, GizmoAxis, GizmoPart, arms_duplicate, clamp_corner_factor,
        corner_direction, corner_scale_ticks, face_scale_ticks, off_line_distance,
        parent_local_point, parent_local_rotation, perm_notice, primary_face_fold, ring_axes,
        sl_world_rotation,
    };
    use crate::edit_math::{MAX_PRIM_SCALE, MIN_PRIM_SCALE, vadd, vsub};
    use bevy::math::{Quat, Vec3};
    use bevy::prelude::Entity;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{CircuitId, RegionLocalObjectId, ScopedObjectId, Vector};

    /// A dragged object with the given start scale and world rotation, parented
    /// to `parent` when one is given; the fields the pure helpers do not read are
    /// placeholders.
    fn drag_object(scale: [f32; 3], rotation: Quat, parent: Option<Entity>) -> DragObject {
        let [x, y, z] = scale;
        DragObject {
            scoped: ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId(7)),
            entity: Entity::PLACEHOLDER,
            geometry: None,
            is_root: parent.is_none(),
            parent,
            start_scale: Vector { x, y, z },
            start_world_pos: Vec3::ZERO,
            start_world_rot: rotation,
            avatar: false,
        }
    }

    /// Whether every scale component of `objects`, multiplied by `factor`, stays
    /// within the prim size limits (a hair of float slack at the bounds).
    fn all_within_limits(objects: &[DragObject], factor: f32) -> bool {
        objects.iter().all(|object| {
            [
                object.start_scale.x,
                object.start_scale.y,
                object.start_scale.z,
            ]
            .into_iter()
            .all(|component| {
                let scaled = component * factor;
                (MIN_PRIM_SCALE * 0.999..=MAX_PRIM_SCALE * 1.001).contains(&scaled)
            })
        })
    }

    /// The corner stretch's shared clamp: no object leaves the prim size limits,
    /// and one object reaching a limit stops the whole selection there, so the
    /// selection keeps its proportions instead of the saturating object
    /// flattening while the rest grow on.
    #[test]
    fn one_saturating_object_clamps_the_whole_corner_stretch() {
        let objects = [
            drag_object([1.0, 1.0, 1.0], Quat::IDENTITY, None),
            drag_object([128.0, 2.0, 0.5], Quat::IDENTITY, None),
        ];
        let grown = clamp_corner_factor(5.0, &objects);
        assert!(
            (grown - 2.0).abs() < 1.0e-5,
            "128 m reaches 256 m at x2, got {grown}"
        );
        assert!(all_within_limits(&objects, grown));

        let tiny = [
            drag_object([1.0, 1.0, 1.0], Quat::IDENTITY, None),
            drag_object([0.004, 3.0, 3.0], Quat::IDENTITY, None),
        ];
        let shrunk = clamp_corner_factor(0.01, &tiny);
        assert!(
            (shrunk - 0.25).abs() < 1.0e-5,
            "4 mm reaches 1 mm at x0.25, got {shrunk}"
        );
        assert!(all_within_limits(&tiny, shrunk));

        assert!(
            (clamp_corner_factor(1.5, &objects) - 1.5).abs() < f32::EPSILON,
            "a factor inside the range is left alone"
        );
        let unclampable = [drag_object([0.0005, 300.0, 1.0], Quat::IDENTITY, None)];
        let factor = clamp_corner_factor(3.0, &unclampable);
        assert!(
            factor.is_finite() && factor > 0.0,
            "an object outside the limits from the start still yields a usable factor, got {factor}"
        );
    }

    /// The face stretch folds the drag direction onto the primary's nearest local
    /// axis: the primary is the **last** object, its rotation decides the axis,
    /// and the extent is that axis of its start scale.
    #[test]
    fn a_face_stretch_folds_onto_the_primary_objects_own_axis() {
        let turned = Quat::from_rotation_z(core::f32::consts::FRAC_PI_2);
        let objects = [
            drag_object([9.0, 9.0, 9.0], Quat::IDENTITY, None),
            drag_object([1.0, 2.0, 3.0], turned, None),
        ];
        // World +X is the primary's local -Y after its quarter turn.
        let (axis, extent, alignment) = primary_face_fold(&objects, Vec3::X);
        assert_eq!(axis, GizmoAxis::Y);
        assert!(
            (extent - 2.0).abs() < 1.0e-6,
            "the primary's Y size, got {extent}"
        );
        assert!(
            (alignment - 1.0).abs() < 1.0e-5,
            "fully aligned, got {alignment}"
        );

        let (axis, extent, _alignment) = primary_face_fold(&objects, Vec3::Z);
        assert_eq!(axis, GizmoAxis::Z);
        assert!((extent - 3.0).abs() < 1.0e-6);

        let (axis, extent, alignment) = primary_face_fold(&[], Vec3::ONE.normalize());
        assert_eq!(axis, GizmoAxis::X, "no objects: the identity frame");
        assert!((extent - 1.0).abs() < f32::EPSILON, "and a unit extent");
        assert!(
            alignment > 0.5 && alignment < 0.6,
            "a diagonal is 1/sqrt(3) aligned"
        );
    }

    /// The cursor's distance off a drag line, measured in the camera-facing plane
    /// through it; a line pointing at the camera has no such plane.
    #[test]
    fn off_line_distance_measures_in_the_camera_facing_plane() {
        let looking_down = Vec3::NEG_Z;
        let distance =
            off_line_distance(Vec3::new(3.0, 2.0, 10.0), looking_down, Vec3::ZERO, Vec3::X);
        assert!(
            distance.is_some_and(|distance| (distance - 2.0).abs() < 1.0e-5),
            "2 m off the X axis, got {distance:?}"
        );
        let on_line = off_line_distance(
            Vec3::new(-4.0, 0.0, 10.0),
            looking_down,
            Vec3::ZERO,
            Vec3::X,
        );
        assert!(
            on_line.is_some_and(|distance| distance.abs() < 1.0e-5),
            "on the line, whatever the along-line offset, got {on_line:?}"
        );
        assert_eq!(
            off_line_distance(Vec3::new(0.0, 0.0, 10.0), looking_down, Vec3::ZERO, Vec3::Z),
            None,
            "a line straight at the camera"
        );
    }

    /// A face stretch's ruler: the original size carries the largest mark, at the
    /// start of the drag; the x0.5 marks sit where those sizes are reached through
    /// the alignment; and the absolute grid marks every 10th unit longer.
    #[test]
    fn face_scale_ticks_place_the_size_grid_and_the_factor_marks() {
        let at = |ticks: &[super::ScaleTick], along: f32, length: f32| {
            ticks.iter().any(|tick| {
                (tick.along - along).abs() < 1.0e-4 && (tick.length - length).abs() < 1.0e-4
            })
        };
        let ticks = face_scale_ticks(1.0, 2.0, 0.5, 1.0);
        assert!(at(&ticks, 1.0, 0.30), "x1.0 at the start param");
        assert!(at(&ticks, 0.0, 0.20), "x0.5 (1 m) one metre back");
        assert!(at(&ticks, 2.0, 0.20), "x1.5 (3 m) one metre on");
        assert!(
            at(&ticks, 4.0, 0.17),
            "the 5 m grid line (10 x 0.5) is a long tick"
        );
        assert!(
            at(&ticks, 1.5, 0.12),
            "the 2.5 m grid line (5 x 0.5) a medium one"
        );
        assert!(at(&ticks, -0.5, 0.07), "the 0.5 m one a short one");
        assert!(
            ticks
                .iter()
                .all(|tick| tick.along >= 1.0 - 2.0 + 0.5 - 1.0e-4),
            "no grid tick below the smallest size, one step"
        );

        let stretched = face_scale_ticks(1.0, 2.0, 0.5, 2.0);
        assert!(
            at(&stretched, -1.0, 0.20),
            "a metre of size is two of cursor travel"
        );

        let degenerate = face_scale_ticks(0.0, 1.0, 0.0, 0.0);
        assert!(
            !degenerate.is_empty() && degenerate.len() <= 408,
            "a zero grid and alignment are guarded, and the ladder is bounded: {}",
            degenerate.len()
        );
    }

    /// A corner stretch's ruler in factor space: twelve quarter steps when both
    /// sides stretch; with the halved mapping the steps at or below x0.5 would sit
    /// behind the pivot, so they are left out, and x1.0 still lands on the start.
    #[test]
    fn corner_scale_ticks_follow_the_stretch_mapping() {
        let both = corner_scale_ticks(2.0, true);
        assert_eq!(both.len(), 12);
        let length_at = |ticks: &[super::ScaleTick], along: f32| {
            ticks
                .iter()
                .find(|tick| (tick.along - along).abs() < 1.0e-4)
                .map(|tick| tick.length)
        };
        assert_eq!(length_at(&both, 2.0), Some(0.30), "x1.0");
        assert_eq!(length_at(&both, 4.0), Some(0.22), "x2.0");
        assert_eq!(length_at(&both, 1.0), Some(0.13), "x0.5");
        assert_eq!(length_at(&both, 0.5), Some(0.07), "x0.25");

        let one_side = corner_scale_ticks(2.0, false);
        assert_eq!(one_side.len(), 10, "x0.25 and x0.5 dropped");
        assert_eq!(
            length_at(&one_side, 2.0),
            Some(0.30),
            "x1.0 still at the start"
        );
        assert_eq!(
            length_at(&one_side, 6.0),
            Some(0.22),
            "x2.0 at (2 - 0.5) * 2 * 2"
        );
        assert!(one_side.iter().all(|tick| tick.along > 0.0));
    }

    /// Carry a world point and rotation into a linked part's parent frame through
    /// a hand-built hierarchy shaped the way the object spawn builds it: the root
    /// carries the one Second Life to Bevy basis change, a link below it is pure
    /// Second Life space. Returns the (point, rotation) a part parented to the root
    /// gets, then the same for a part parented to the link.
    fn into_parent_frames(
        root_position: Vec3,
        root_rotation: Quat,
        link_offset: Vec3,
        link_rotation: Quat,
        world_point: Vec3,
        world_rotation: Quat,
    ) -> Result<[(Vec3, Quat); 2], Box<dyn core::error::Error>> {
        use crate::coords::{sl_rotation_to_quat, sl_to_bevy_rotation, sl_to_bevy_vec};
        use bevy::ecs::system::RunSystemOnce as _;
        use bevy::ecs::world::World;
        use bevy::prelude::{GlobalTransform, Query, Transform};

        let root = Transform {
            translation: sl_to_bevy_vec(&super::vec3_sl(root_position)),
            rotation: sl_to_bevy_rotation().mul_quat(root_rotation),
            scale: Vec3::ONE,
        };
        let link = Transform {
            translation: link_offset,
            rotation: link_rotation,
            scale: Vec3::ONE,
        };
        let mut world = World::new();
        let root_entity = world.spawn(GlobalTransform::from(root)).id();
        let link_entity = world
            .spawn(GlobalTransform::from(root).mul_transform(link))
            .id();
        let answer = world.run_system_once(move |globals: Query<&GlobalTransform>| {
            [root_entity, link_entity].map(|parent| {
                let part = drag_object([1.0; 3], Quat::IDENTITY, Some(parent));
                let point = parent_local_point(&part, world_point, &globals);
                let rotation = parent_local_rotation(&part, world_rotation, &globals);
                point.zip(rotation.map(|rotation| sl_rotation_to_quat(&rotation)))
            })
        });
        let answer = answer.map_err(|error| -> Box<dyn core::error::Error> {
            format!("reading the parent frames: {error}").into()
        })?;
        let [Some(on_root), Some(on_link)] = answer else {
            return Err("a part with a parent always has a parent frame".into());
        };
        Ok([on_root, on_link])
    }

    /// Whether two rotations are the same orientation (`q` and `-q` are).
    fn same_rotation(a: Quat, b: Quat) -> bool {
        a.dot(b).abs() > 1.0 - 1.0e-5
    }

    /// A linked part's drag lands in its parent's **Second Life** frame. The two
    /// functions get there only because the basis change the conversion applies
    /// cancels against the one the root's `GlobalTransform` carries, which holds
    /// while the root is the one entity of the chain that converts; this pins the
    /// answer for a part on the root and one a level further down.
    #[test]
    fn a_linked_part_edit_lands_in_its_parents_second_life_frame()
    -> Result<(), Box<dyn core::error::Error>> {
        let root_position = Vec3::new(10.0, 20.0, 30.0);
        let root_rotation = Quat::from_euler(bevy::math::EulerRot::ZYX, 0.6, 0.2, -0.3);
        let link_offset = Vec3::new(1.0, -2.0, 0.5);
        let link_rotation = Quat::from_rotation_x(0.9);
        let world_point = Vec3::new(13.0, 18.0, 31.0);
        let world_rotation = Quat::from_rotation_y(0.4).mul_quat(Quat::from_rotation_z(1.1));

        let [(on_root, on_root_rot), (on_link, on_link_rot)] = into_parent_frames(
            root_position,
            root_rotation,
            link_offset,
            link_rotation,
            world_point,
            world_rotation,
        )?;

        let expected_on_root = root_rotation
            .inverse()
            .mul_vec3(vsub(world_point, root_position));
        assert!(
            on_root.abs_diff_eq(expected_on_root, 1.0e-4),
            "{on_root:?} should be {expected_on_root:?}"
        );
        assert!(same_rotation(
            on_root_rot,
            root_rotation.inverse().mul_quat(world_rotation)
        ));

        let link_world_position = vadd(root_position, root_rotation.mul_vec3(link_offset));
        let link_world_rotation = root_rotation.mul_quat(link_rotation);
        let expected_on_link = link_world_rotation
            .inverse()
            .mul_vec3(vsub(world_point, link_world_position));
        assert!(
            on_link.abs_diff_eq(expected_on_link, 1.0e-4),
            "{on_link:?} should be {expected_on_link:?}"
        );
        assert!(same_rotation(
            on_link_rot,
            link_world_rotation.inverse().mul_quat(world_rotation)
        ));
        Ok(())
    }

    /// The axis units and indices line up.
    #[test]
    fn axis_units() {
        assert_eq!(GizmoAxis::X.unit(), Vec3::X);
        assert_eq!(GizmoAxis::Y.unit(), Vec3::Y);
        assert_eq!(GizmoAxis::Z.unit(), Vec3::Z);
        assert_eq!(GizmoAxis::X.index(), 0);
        assert_eq!(GizmoAxis::Z.index(), 2);
    }

    /// Corner directions are unit length and signed per axis.
    #[test]
    fn corner_directions() {
        let corner = corner_direction([true, false, true]);
        assert!((corner.length() - 1.0).abs() < 1.0e-6);
        assert!(corner.x > 0.0 && corner.y < 0.0 && corner.z > 0.0);
    }

    /// Ring axes are the two in-plane axes, right-handed about the ring
    /// normal: a × b = normal.
    #[test]
    fn ring_axes_are_right_handed() {
        for axis in GizmoAxis::ALL {
            let (a, b) = ring_axes(Quat::IDENTITY, axis);
            let normal = axis.unit();
            assert!(a.cross(b).abs_diff_eq(normal, 1.0e-6), "{axis:?}");
        }
    }

    /// The Shift-drag copy arms only with `Shift` held, on a **move** handle,
    /// in whole-object mode — the reference's `MASK_COPY` translate branch,
    /// blocked for rotate / stretch handles and while editing linked parts.
    #[test]
    fn duplicate_arms_only_for_shift_move_whole_object() {
        // A move handle with Shift in whole-object mode: armed.
        assert!(arms_duplicate(
            GizmoPart::TranslateAxis(GizmoAxis::X),
            true,
            false
        ));
        assert!(arms_duplicate(
            GizmoPart::TranslatePlane(GizmoAxis::Z),
            true,
            false
        ));
        // No Shift: never.
        assert!(!arms_duplicate(
            GizmoPart::TranslateAxis(GizmoAxis::X),
            false,
            false
        ));
        // Editing linked parts: blocked (the reference plays an invalid sound).
        assert!(!arms_duplicate(
            GizmoPart::TranslateAxis(GizmoAxis::X),
            true,
            true
        ));
        // Rotate / stretch handles never arm the copy (translate-only).
        assert!(!arms_duplicate(
            GizmoPart::RotateRing(GizmoAxis::Y),
            true,
            false
        ));
        assert!(!arms_duplicate(
            GizmoPart::ScaleFace(GizmoAxis::Z, true),
            true,
            false
        ));
        assert!(!arms_duplicate(
            GizmoPart::ScaleCorner([true, false, true]),
            true,
            false
        ));
    }

    /// The permission-denied notice carries the right verb and names the object
    /// when known, reading generically otherwise.
    #[test]
    fn perm_notice_verb_and_object() {
        assert!(perm_notice(EditPerm::Copy, "Fancy Chair").contains("copy"));
        assert!(perm_notice(EditPerm::Copy, "Fancy Chair").contains("Fancy Chair"));
        assert!(perm_notice(EditPerm::Modify, "Box").contains("modify"));
        assert!(perm_notice(EditPerm::Move, "Box").contains("move"));
        assert!(perm_notice(EditPerm::Modify, "").contains("that object"));
    }

    /// Stripping the basis change off a Bevy world rotation recovers the
    /// Second Life world rotation.
    #[test]
    fn world_rotation_strips_the_basis() {
        let sl_rot = Quat::from_rotation_z(0.7);
        let bevy_rot = crate::coords::sl_to_bevy_rotation().mul_quat(sl_rot);
        assert!(sl_world_rotation(bevy_rot).abs_diff_eq(sl_rot, 1.0e-6));
    }
}
