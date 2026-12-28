//! Object selection core (`viewer-object-selection-core`): the maintained
//! **selection set** every object-editing operation plugs into, with click and
//! drag-rectangle selection, a highlight on the selected objects, and the
//! object-select / deselect / object-properties wire protocol behind it.
//!
//! # Model
//!
//! - [`SelectionSet`] is the shared state: the ordered list of selected
//!   objects (the **primary** — the one the numeric fields and local-frame
//!   gizmos follow — is the most recently added), each carrying the
//!   `ObjectProperties` the simulator returned for it (permission masks,
//!   names, owner), plus the tentative set a rubber-band drag is sweeping.
//! - While the build tool ([`crate::edit_tool`]) is active, a **left click**
//!   in the world selects the object under the cursor — the whole linkset by
//!   default, the picked prim alone in edit-linked-parts mode — with
//!   Shift / Ctrl toggling membership (the reference's `LLToolSelect` extend
//!   semantics, applied on mouse-up with a drag slop). A click on nothing
//!   deselects all; `Escape` does too.
//! - A **left drag** that starts on empty world sweeps a rubber-band
//!   rectangle ([`crate::edit_math::rect_selects`]): objects whose projected
//!   bounds overlap it are tentatively highlighted and committed on release
//!   (the reference's `LLToolSelectRect` with its default inclusive test).
//!   Only in-world volume objects (prims / sculpts / meshes) are swept —
//!   avatars, trees, grass, and worn attachments are not rubber-band
//!   selectable, matching the reference.
//! - The **wire side** (`sync_selection_wire`): every object added to the
//!   set is sent in an `ObjectSelect` ([`Command::RequestObjectProperties`]),
//!   whose `ObjectProperties` reply is folded back onto the node; every
//!   object removed is sent in an `ObjectDeselect`. A simulator's
//!   `ForceObjectSelect` (About Land's Show) deselects on a reset and then
//!   only **highlights** its objects' linksets, as the reference does, and an
//!   object killed out of the scene is pruned from both.
//! - The **highlight** (`apply_selection_highlight`): every face mesh of a
//!   selected object (and its linkset children) gets a translucent unlit
//!   overlay child. Which overlay follows the reference's own split by object
//!   kind: a face of an uploaded **mesh** object (`isMesh()`, rigged or not)
//!   wears a wireframe of its geometry — posed with it when it is rigged —
//!   as `renderMeshSelection_f` draws, see the `selection_wireframe` module;
//!   every other face (prim, sculpt, tree, grass) wears the **silhouette
//!   ribbon** its view-dependent edges are widened into, the port of
//!   `generateSilhouetteVertices` + `renderOneSilhouette` — see the
//!   `selection_silhouette` module.
//!
//! Reference (Firestorm, read-only): `llselectmgr`, `lltoolselect`,
//! `lltoolselectrect`.

use std::collections::{HashMap, HashSet};

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::RenderLayers;
use bevy::ecs::system::SystemParam;
use bevy::image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor};
use bevy::input_focus::InputFocus;
use bevy::light::NotShadowCaster;
use bevy::mesh::skinning::SkinnedMesh;
use bevy::picking::hover::HoverMap;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::window::PrimaryWindow;
use sl_client_bevy::{
    AgentKey, Command, DeRezDestination, FolderType, ObjectKey, PrimFaceId, ScopedObjectId,
    SlCommand, SlEvent, SlSessionEvent, TransactionId, Uuid, texture_face_uv_transform,
};

use crate::edit_math::rect_selects;
use crate::face_material::{FaceMaterial, inert_face_material};
use crate::gizmos::GizmoInteraction;
use crate::intents::DragHoverHighlight;
use crate::inventory::InventoryModel;
use crate::objects::ObjectPicker;
use crate::objects::{
    FaceTextureDebug, ObjectCategory, ObjectSlMotion, PrimFaceEntity, SceneObject, WornPickTarget,
};
use crate::ui::UiRoot;
use crate::world_api::AvatarPickTarget;
use crate::world_api::InputContext;
use crate::world_api::ObjectState;
use crate::world_api::SkinPoseTwin;
use crate::world_api::ViewerCamera;
use crate::world_api::on_hud_layer;
use crate::world_api::pointer_over_blocking_ui;
use crate::world_api::rlv_gate::RlvGate;
use crate::world_api::{
    EditTool, EditToolState, PressOutcome, SelectionAnswer, SelectionProbes, SelectionQuery,
};
use crate::world_api::{SelectedNode, SelectionSet};

/// How far (logical pixels) the cursor may wander between press and release
/// and still count as a **click**; any further and the gesture is a
/// rubber-band drag — the reference's `SLOP_RADIUS`.
const CLICK_SLOP: f32 = 5.0;

/// The rubber-band rectangle's border colour (the reference draws the sweep in
/// the focus colour).
const RUBBER_BAND_BORDER: Color = Color::srgba(0.4, 0.75, 1.0, 0.9);

/// The rubber-band rectangle's fill.
const RUBBER_BAND_FILL: Color = Color::srgba(0.4, 0.75, 1.0, 0.10);

/// The selected **root**'s outline colour — the reference's
/// `SilhouetteParentColor` (`Yellow`, `1 1 0`).
const ROOT_OUTLINE: Color = Color::srgba(1.0, 1.0, 0.0, 0.85);

/// The **primary** selection's root outline — the last-selected object, the one
/// the numeric fields / gizmo follow and the one that becomes the linkset root
/// on a link. A bright near-white, deliberately distinct from the parent-yellow
/// of the other selected roots so it reads as "the active one" when several
/// objects are selected. (The reference draws every root the same yellow and
/// distinguishes the primary only in the floater; a distinct 3D colour is a
/// small addition on top, so a builder can see which prim will win a link.)
const PRIMARY_OUTLINE: Color = Color::srgba(1.0, 1.0, 1.0, 0.95);

/// A selected linkset **child**'s outline colour — the reference's
/// `SilhouetteChildColor` (`SL-MidBlue`, `0.3 0.6 0.9`).
const CHILD_OUTLINE: Color = Color::srgba(0.3, 0.6, 0.9, 0.85);

/// The tentative (mid-rubber-band) outline tint — the reference's hover
/// highlight colour family.
const PENDING_OUTLINE: Color = Color::srgba(0.35, 0.7, 1.0, 0.6);

/// The drag-drop hover outline for an object you may edit (own / modify) — a
/// green "accept" glow while an inventory item is dragged over it.
const DROP_ACCEPT_OUTLINE: Color = Color::srgba(0.3, 1.0, 0.45, 0.85);

/// The drag-drop hover outline for an object you do **not** own but which still
/// accepts the drop (its "allow anyone to add inventory" flag) — **red**, the
/// reference's no-modify silhouette colour, so a drop into someone else's object
/// is unmistakable.
const DROP_FOREIGN_OUTLINE: Color = Color::srgba(1.0, 0.25, 0.2, 0.9);

/// The silhouette ribbon's width as a fraction of the **view distance** — the
/// reference's `SelectionHighlightThickness` (`settings.xml` default `0.01`),
/// which makes the outline a constant width on screen rather than in the world.
const HIGHLIGHT_THICKNESS: f32 = 0.01;

/// The largest turn (in radians, between the directions from the face to the
/// camera) an existing silhouette is kept across before it is rebuilt. The edge
/// set is view-dependent, so it goes stale as the camera swings around a curved
/// surface; the reference regenerates only when the *object* moves, which is
/// staler still.
const SILHOUETTE_REBUILD_ANGLE: f32 = 0.05;

/// The largest relative change in ribbon width kept without a rebuild — the
/// thickness follows the view distance, so this is a rebuild on approach.
const SILHOUETTE_REBUILD_WIDTH: f32 = 0.1;

/// How many silhouettes may be rebuilt in one frame, the reference's
/// `MAX_SILS_PER_FRAME`. A rubber-band sweep can select hundreds of faces at
/// once; the stalest are rebuilt first and the rest keep last frame's edges for a
/// frame or two, which is invisible next to rebuilding all of them at once.
const MAX_SILHOUETTES_PER_FRAME: usize = 50;

/// The visibility every face overlay this module parents onto a face entity is
/// spawned with — [`Visibility::Visible`], which in Bevy shows the entity
/// **regardless of its ancestors**, rather than the inherited default.
///
/// A fully transparent face is built hidden (the reference's alpha-pool gate,
/// `sl_viewer_world_objects::objects`), and an invisible root box is exactly the
/// prim a builder selects. The reference draws its selection silhouette from the
/// object's volume in `LLSelectMgr::renderSilhouettes`, entirely outside the draw
/// pools the gate keeps it out of, so the outline shows there whether or not the
/// face itself draws — inheriting the face's visibility here would lose it.
const OUTLINE_VISIBILITY: Visibility = Visibility::Visible;

/// The in-flight left-button gesture of the selection tool: where it pressed,
/// what it pressed on, and whether it has grown past the click slop into a
/// rubber-band sweep.
#[derive(Resource, Debug, Default)]
pub(crate) struct SelectGesture {
    /// The live gesture, or `None` outside a press.
    state: Option<GestureState>,
}

/// See [`SelectGesture`].
#[derive(Debug)]
struct GestureState {
    /// The cursor position at press, in logical pixels.
    anchor: Vec2,
    /// Whether Shift / Ctrl was held at press (extend / toggle semantics).
    extend: bool,
    /// Whether the press landed on an object (a click selects it) rather than
    /// empty world (a drag sweeps a rectangle, a click deselects all).
    pressed_object: Option<(ScopedObjectId, ObjectKey, Entity)>,
    /// Whether the gesture has crossed [`CLICK_SLOP`] and become a
    /// rubber-band sweep (only ever set for an empty-world press).
    banding: bool,
}

/// The rubber-band rectangle's UI node, spawned lazily on the first sweep and
/// hidden between sweeps.
#[derive(Resource, Debug, Default)]
struct RubberBandNode {
    /// The `bevy_ui` node drawing the rectangle, once spawned.
    node: Option<Entity>,
}

/// Which outline a highlight overlay carries — the reference's silhouette
/// colour split (parent yellow, child mid-blue) plus the tentative
/// rubber-band tint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HighlightKind {
    /// The **primary** selection's root — the last-selected object, which the
    /// numeric fields / gizmo follow and which becomes the linkset root on a
    /// link. Drawn distinct from the other selected roots.
    Primary,
    /// A (non-primary) selected object's root prim (or the picked part in
    /// edit-linked-parts mode).
    Root,
    /// A linkset child riding along with its selected root.
    Child,
    /// Tentatively swept by the live rubber band.
    Pending,
    /// An inventory drag is hovering an object you may add to (own / modify) — a
    /// green "accept" outline ([`DragHoverHighlight`]).
    DropAccept,
    /// An inventory drag is hovering an object you do not own but which accepts
    /// the drop — a **red** outline.
    DropForeign,
}

/// Every editor overlay the selection core hangs off a face mesh — the
/// selection outline, the drag-hover outline, the Select Face grid cursor.
///
/// It is a **pick exclusion**, and that is why the three share a marker. Each
/// overlay sits on or just off the face it decorates: an outline stands a
/// millimetre or two out along the surface normal and the grid cursor is exactly
/// coplanar with it. A world ray therefore strikes an overlay before — or
/// indistinguishably from — the surface it decorates, and an overlay carries no
/// [`PrimFaceEntity`], so the resolved hit loses its **face index**. That is
/// invisible to whole-object selection (the walk up to the [`SceneObject`]
/// finds the same object either way) and fatal to the Select Face tool, whose
/// second click on a face resolved to "no face" and did nothing at all.
#[derive(Component, Debug, Clone, Copy)]
struct EditorOverlay;

/// An outline overlay child on one selected (or tentatively swept) face mesh —
/// the selection highlight.
#[derive(Component, Debug)]
struct SelectionHighlightOverlay {
    /// Which outline this overlay carries, so a change swaps the material.
    kind: HighlightKind,
}

/// The shared outline materials, one per [`HighlightKind`].
#[derive(Resource, Debug)]
struct HighlightAssets {
    /// The primary selection's root outline material.
    primary: Handle<FaceMaterial>,
    /// A (non-primary) selected root's outline material.
    root: Handle<FaceMaterial>,
    /// A linkset child's outline material.
    child: Handle<FaceMaterial>,
    /// The tentative rubber-band outline material.
    pending: Handle<FaceMaterial>,
    /// The drag-drop accept (own / modify) outline material.
    drop_accept: Handle<FaceMaterial>,
    /// The drag-drop foreign (not-owned, allow-drop) outline material.
    drop_foreign: Handle<FaceMaterial>,
}

impl HighlightAssets {
    /// The material for `kind`.
    fn material(&self, kind: HighlightKind) -> Handle<FaceMaterial> {
        match kind {
            HighlightKind::Primary => self.primary.clone(),
            HighlightKind::Root => self.root.clone(),
            HighlightKind::Child => self.child.clone(),
            HighlightKind::Pending => self.pending.clone(),
            HighlightKind::DropAccept => self.drop_accept.clone(),
            HighlightKind::DropForeign => self.drop_foreign.clone(),
        }
    }
}

impl FromWorld for HighlightAssets {
    /// Build the outline materials once: unlit, translucent and **double-sided**
    /// — a silhouette ribbon stands out of the surface it outlines and is seen
    /// from either side, and a wireframe's lines have no sides at all.
    fn from_world(world: &mut World) -> Self {
        let mut materials = world.resource_mut::<Assets<FaceMaterial>>();
        let mut outline = |color: Color| {
            // An inert `FaceMaterial` (bit-identical to the bare `StandardMaterial`)
            // so `SlFaceExt`'s `specialize` keeps this translucent outline's coverage
            // out of the glow mask — an editor overlay must not bloom under the glow
            // pass.
            materials.add(inert_face_material(StandardMaterial {
                base_color: color,
                unlit: true,
                alpha_mode: AlphaMode::Blend,
                cull_mode: None,
                ..Default::default()
            }))
        };
        let primary = outline(PRIMARY_OUTLINE);
        let root = outline(ROOT_OUTLINE);
        let child = outline(CHILD_OUTLINE);
        let pending = outline(PENDING_OUTLINE);
        let drop_accept = outline(DROP_ACCEPT_OUTLINE);
        let drop_foreign = outline(DROP_FOREIGN_OUTLINE);
        Self {
            primary,
            root,
            child,
            pending,
            drop_accept,
            drop_foreign,
        }
    }
}

/// A drag-drop hover outline overlay, kept apart from the selection's
/// [`SelectionHighlightOverlay`] so the two reconcilers never fight.
#[derive(Component, Debug)]
struct DragHoverOverlay {
    /// Which outline this overlay carries, so a change swaps the material.
    kind: HighlightKind,
}

/// The wire-side bookkeeping: which objects have been sent as selected
/// (`ObjectSelect`) and not yet deselected, so set changes are diffed into
/// select / deselect messages exactly once.
#[derive(Resource, Debug, Default)]
struct WireSelection {
    /// The scoped ids currently selected on the wire.
    synced: HashSet<ScopedObjectId>,
}

/// The plugin wiring the selection core into the viewer.
#[derive(Debug, Clone, Copy, Default)]
pub struct EditSelectionPlugin;

impl Plugin for EditSelectionPlugin {
    /// Register the selection state and its systems. The pointer gesture runs
    /// after the gizmo interaction ([`crate::gizmos`]) so a press on a
    /// manipulator handle never doubles as a selection click.
    fn build(&self, app: &mut App) {
        app.init_resource::<SelectionSet>()
            .init_resource::<SelectGesture>()
            .init_resource::<SelectionProbes>()
            .init_resource::<RubberBandNode>()
            .init_resource::<WireSelection>()
            .init_resource::<HighlightAssets>()
            .init_resource::<FaceCursorAssets>()
            .init_resource::<DragHoverHighlight>()
            // The selection pipeline is gated on build mode. The input systems
            // already bailed on `!active`; the wire-diff / highlight / face-cursor
            // systems are the teardown reconcilers that must run on the
            // active→inactive edge (send the deselects, despawn the outline /
            // face-cursor overlays) — the settling window covers that edge.
            .add_systems(
                Update,
                (
                    handle_select_pointer.after(crate::gizmos::drive_gizmo_interaction),
                    answer_selection_probes,
                    clear_selection_on_escape,
                    delete_selected_objects,
                    prune_rlv_uneditable,
                    sync_selection_wire,
                    apply_face_cursor_highlight,
                )
                    .chain()
                    .run_if(crate::edit_tool::edit_tool_active_or_settling),
            )
            // Not gated: a simulator's highlight (About Land's Show) arrives and
            // is drawn with the Build window closed, as the reference draws its
            // highlighted objects whatever the tool. Out of build mode the
            // selection is empty, so the intake has only the highlights to fold
            // and the reconcile only them to draw — and nothing at all to walk
            // when there are none.
            .add_systems(
                Update,
                (ingest_selection_events, apply_selection_highlight)
                    .chain()
                    .after(delete_selected_objects)
                    .before(sync_selection_wire)
                    .before(apply_face_cursor_highlight),
            )
            // The inventory drag-drop hover outline is NOT build-mode work — you
            // can drop an item onto an in-world object without opening the Build
            // floater — so it stays ungated. It owns its own `DragHoverOverlay`
            // component, distinct from the selection outline, so dropping it out
            // of the chain above changes no behaviour.
            .add_systems(Update, apply_drag_hover_highlight)
            // The silhouette derivation serves both outlines, so it is ungated
            // like the hover one and merely ordered after both — a face outlined
            // this frame is drawn outlined in the same frame.
            .add_systems(
                Update,
                update_selection_silhouettes
                    .after(apply_selection_highlight)
                    .after(apply_drag_hover_highlight),
            );
    }
}

/// The pointer / camera / occlusion inputs the selection gesture reads,
/// bundled as one [`SystemParam`] to stay inside Bevy's system-parameter
/// limit.
#[derive(SystemParam)]
struct SelectPointer<'w, 's> {
    /// The mouse buttons.
    buttons: Res<'w, ButtonInput<MouseButton>>,
    /// The keyboard, for the Shift / Ctrl extend modifiers and Alt (camera).
    keyboard: Res<'w, ButtonInput<KeyCode>>,
    /// The `bevy_ui` hover map, for the UI-occlusion guard.
    hover_map: Res<'w, HoverMap>,
    /// Pickability, for the UI-occlusion guard.
    pickables: Query<'w, 's, &'static Pickable>,
    /// Node sizes, for the UI-occlusion guard.
    node_sizes: Query<'w, 's, &'static ComputedNode>,
    /// The per-frame UI-claim flag: a widget that consumes a press (a combo
    /// dropdown closing on a pick) sets this, and the world pick then skips it —
    /// the reliable path where the despawning widget leaves a stale hover-map
    /// entry the occlusion guard alone would miss.
    ui_claim: Res<'w, crate::ui::UiPointerClaim>,
    /// The window, for the cursor position.
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    /// The world camera, to build pick rays and project candidate bounds.
    camera: Query<'w, 's, (&'static Camera, &'static GlobalTransform), With<ViewerCamera>>,
    /// Render layers, to exclude HUD / gizmo geometry from world picks.
    layers: Query<'w, 's, (Entity, &'static RenderLayers)>,
    /// The editor's own overlays, to exclude them too — see
    /// [`EditorOverlay`].
    overlays: Query<'w, 's, Entity, With<EditorOverlay>>,
}

impl SelectPointer<'_, '_> {
    /// The entities a world pick must not strike: HUD and gizmo geometry (by
    /// render layer, exactly as the touch pick excludes them) and the editor's
    /// own overlays ([`EditorOverlay`]).
    fn pick_exclusions(&self) -> HashSet<Entity> {
        self.layers
            .iter()
            .filter(|(_entity, layers)| {
                on_hud_layer(Some(layers)) || crate::gizmos::on_gizmo_layer(Some(layers))
            })
            .map(|(entity, _layers)| entity)
            .chain(self.overlays.iter())
            .collect()
    }
}

/// The pick machinery a selection gesture resolves through, bundled as one
/// [`SystemParam`].
#[derive(bevy::ecs::system::SystemParam)]
struct SelectTargets<'w, 's> {
    /// The shared object picker: linkset roots, face indices, HUD exclusions.
    picker: ObjectPicker<'w, 's>,
    /// The ray cast it runs.
    ray_cast: MeshRayCast<'w, 's>,
    /// The object model, to resolve a hit's scoped id back to its entity.
    state: Res<'w, ObjectState>,
    /// Every selectable in-world volume object, swept by the rubber band.
    candidates: Query<
        'w,
        's,
        (
            Entity,
            &'static SceneObject,
            &'static ObjectSlMotion,
            &'static GlobalTransform,
        ),
    >,
    /// The avatars a click may select while `AllowSelectAvatar` is on.
    avatars: AvatarSelectTargets<'w, 's>,
}

/// What a click needs to select an avatar ([`crate::edit_avatar`]): the
/// switch, and the avatar pieces a ray can strike.
#[derive(bevy::ecs::system::SystemParam)]
struct AvatarSelectTargets<'w, 's> {
    /// `AllowSelectAvatar`, read from the settings.
    settings: Option<Res<'w, sl_viewer_settings::ViewerSettings>>,
    /// Every pickable piece of an avatar — the body, its parts, a worn
    /// rigged mesh — and the avatar it belongs to.
    pieces: Query<'w, 's, &'static AvatarPickTarget>,
    /// Visibility, so a hidden piece is not struck.
    visible: Query<'w, 's, &'static InheritedVisibility>,
}

impl AvatarSelectTargets<'_, '_> {
    /// The avatar `ray` strikes first, when the switch is on and nothing
    /// stands in front of it: `Some(agent)` for an avatar, `None` for
    /// anything else (which the object pick then resolves). A worn rigged
    /// mesh selects its wearer, since on a mesh body it is all of the avatar
    /// there is to click.
    fn struck_avatar(
        &self,
        ray: Ray3d,
        ray_cast: &mut MeshRayCast,
        exclude: &HashSet<Entity>,
    ) -> Option<AgentKey> {
        if !crate::edit_avatar::avatars_selectable(self.settings.as_deref()) {
            return None;
        }
        let filter = |entity: Entity| {
            !exclude.contains(&entity)
                && self
                    .visible
                    .get(entity)
                    .is_ok_and(|inherited| inherited.get())
        };
        let settings = MeshRayCastSettings::default()
            .with_visibility(bevy::picking::mesh_picking::ray_cast::RayCastVisibility::Any)
            .with_filter(&filter);
        let (entity, _hit) = ray_cast.cast_ray(ray, &settings).first()?;
        self.pieces.get(*entity).ok().map(AvatarPickTarget::agent)
    }
}

/// The rubber-band rectangle's own `bevy_ui` node, bundled as one
/// [`SystemParam`].
#[derive(bevy::ecs::system::SystemParam)]
struct RubberBand<'w, 's> {
    /// The spawned node, once there is one.
    band: ResMut<'w, RubberBandNode>,
    /// The UI root it hangs under (absent before the UI exists).
    ui_root: Option<Res<'w, UiRoot>>,
    /// Its layout and visibility.
    nodes: Query<'w, 's, (&'static mut Node, &'static mut Visibility)>,
    /// What spawns it.
    commands: Commands<'w, 's>,
}

impl RubberBand<'_, '_> {
    /// Show (spawning on first use) the band over the screen rectangle
    /// `min`..`max` ([`show_rubber_band`]).
    fn show(&mut self, min: Vec2, max: Vec2) {
        show_rubber_band(
            min,
            max,
            &mut self.band,
            self.ui_root.as_deref(),
            &mut self.nodes,
            &mut self.commands,
        );
    }

    /// Hide the band, if it has been spawned ([`hide_rubber_band`]).
    fn hide(&mut self) {
        hide_rubber_band(&self.band, &mut self.nodes);
    }
}

/// What a left press along `ray` would select: the linkset root under it, or
/// the prim itself with edit-linked-parts on — `None` for empty world, which
/// a worn attachment counts as (the attachment alignment tools are their own
/// task). The gesture's own classification, shared with the
/// [`SelectionProbes`] answer so an aimed press is judged by it.
fn pressed_object(
    ray: Ray3d,
    tool: &EditToolState,
    targets: &mut SelectTargets,
    exclude: &HashSet<Entity>,
) -> Option<(ScopedObjectId, ObjectKey, Entity)> {
    // An avatar, while `AllowSelectAvatar` lets one be selected: the
    // reference's `LLToolSelect` forcing the selection past "can't select
    // avatars". Its object is the avatar's own, found by its key.
    if let Some(agent) = targets
        .avatars
        .struck_avatar(ray, &mut targets.ray_cast, exclude)
    {
        return targets
            .state
            .scoped_by_full_id(agent.uuid())
            .into_iter()
            .find_map(|scoped| {
                Some((
                    scoped,
                    targets.state.full_key(&scoped)?,
                    targets.state.entity_by_scoped(&scoped)?,
                ))
            });
    }
    let hit = targets.picker.pick(ray, &mut targets.ray_cast, exclude)?;
    if hit.summary.attachment {
        return None;
    }
    let (scoped, full) = if tool.edit_linked {
        (hit.summary.picked_scoped, hit.summary.picked_full)
    } else {
        (hit.summary.root_scoped, hit.summary.root_full)
    };
    Some((scoped, full, targets.state.entity_by_scoped(&scoped)?))
}

/// Answer every waiting [`SelectionProbes`] query with the gesture's own
/// resolvers: a press is a handle drag when the rig's hit test takes it, else
/// what [`pressed_object`] selects; a band is what `sweep_candidates` selects.
/// Left queued while no camera stands.
fn answer_selection_probes(
    mut probes: ResMut<SelectionProbes>,
    tool: Res<EditToolState>,
    pointer: SelectPointer,
    mut targets: SelectTargets,
    handles: Query<(Entity, &crate::gizmos::GizmoHandle)>,
) {
    if !probes.has_requests() {
        return;
    }
    let Ok((camera, camera_transform)) = pointer.camera.single() else {
        return;
    };
    let exclude = pointer.pick_exclusions();
    for (ticket, query) in probes.take_requests() {
        let answer = match query {
            SelectionQuery::Press(at) => {
                let outcome = match camera.viewport_to_world(camera_transform, at) {
                    Err(_behind) => PressOutcome::EmptyWorld,
                    Ok(ray) => {
                        if crate::gizmos::ray_strikes_handle(ray, &handles, &mut targets.ray_cast) {
                            PressOutcome::Handle
                        } else {
                            pressed_object(ray, &tool, &mut targets, &exclude)
                                .map_or(PressOutcome::EmptyWorld, |(scoped, _full, _entity)| {
                                    PressOutcome::Object(scoped)
                                })
                        }
                    }
                };
                SelectionAnswer::Press(outcome)
            }
            SelectionQuery::Sweep { from, to } => {
                let (min, max) = crate::edit_math::rect_from_corners(from, to);
                SelectionAnswer::Sweep(
                    sweep_candidates(min, max, camera, camera_transform, &targets.candidates)
                        .into_iter()
                        .map(|(scoped, _entity)| scoped)
                        .collect(),
                )
            }
        };
        probes.answer(ticket, answer);
    }
}

/// The click / rubber-band pointer gesture of the selection tool. See the
/// [module documentation](self) for the semantics.
fn handle_select_pointer(
    tool: Res<EditToolState>,
    gizmo: Res<GizmoInteraction>,
    pointer: SelectPointer,
    mut targets: SelectTargets,
    mut gesture: ResMut<SelectGesture>,
    mut selection: ResMut<SelectionSet>,
    mut band: RubberBand,
) {
    // The Land tool works on the ground, never on objects: its own drag builds a
    // land rectangle ([`crate::edit_land`]), so the object gesture must not also
    // claim the press — the reference likewise captures the mouse in
    // `LLToolSelectLand` / `LLToolBrushLand` and never reaches object selection.
    if !tool.active || tool.tool == EditTool::SelectLand {
        // Leaving edit mode (or switching to Land) cancels any live gesture and
        // hides the band.
        if gesture.state.take().is_some() {
            band.hide();
        }
        return;
    }
    let Ok(window) = pointer.windows.single() else {
        return;
    };
    let Ok((camera, camera_transform)) = pointer.camera.single() else {
        return;
    };
    let keyboard = &pointer.keyboard;
    let buttons = &pointer.buttons;
    let alt = keyboard.pressed(KeyCode::AltLeft) || keyboard.pressed(KeyCode::AltRight);

    // -- Create tool: a plain click places, it does not select. ---------------
    // The reference's `LLToolCompCreate::handleMouseDown` hands a plain press to
    // the placer and picks (selects) only on a Shift / Ctrl press. Without this
    // a click that rezzed on an object also selected the object it landed on.
    let modified = keyboard.any_pressed([
        KeyCode::ShiftLeft,
        KeyCode::ShiftRight,
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
    ]);
    if tool.tool == EditTool::Create && !modified && gesture.state.is_none() {
        return;
    }

    // -- Select Face tool: pick a per-face texture-entry selection. -----------
    // A distinct mode (the reference's `LLToolFace`): a click resolves to one
    // prim face rather than sweeping a rubber band or driving a gizmo, so it
    // bypasses the object-selection gesture machinery entirely.
    if tool.tool == EditTool::SelectFace {
        if buttons.just_pressed(MouseButton::Left) && !alt {
            let over_ui = pointer_over_blocking_ui(
                &pointer.hover_map,
                &pointer.pickables,
                &pointer.node_sizes,
            );
            if gizmo.claims_pointer() || over_ui || pointer.ui_claim.is_claimed() {
                return;
            }
            let Some(cursor) = window.cursor_position() else {
                return;
            };
            let Ok(ray) = camera.viewport_to_world(camera_transform, cursor) else {
                return;
            };
            let exclude = pointer.pick_exclusions();
            let shift =
                keyboard.pressed(KeyCode::ShiftLeft) || keyboard.pressed(KeyCode::ShiftRight);
            handle_face_pick(ray, shift, &mut targets, &exclude, &mut selection);
        }
        return;
    }

    // -- Press: classify what the gesture starts on. --------------------------
    if buttons.just_pressed(MouseButton::Left) && !alt {
        // A press over UI, over a gizmo handle, or with no cursor is not a
        // selection gesture.
        let over_ui =
            pointer_over_blocking_ui(&pointer.hover_map, &pointer.pickables, &pointer.node_sizes);
        if gizmo.claims_pointer() || over_ui || pointer.ui_claim.is_claimed() {
            return;
        }
        let Some(cursor) = window.cursor_position() else {
            return;
        };
        let Ok(ray) = camera.viewport_to_world(camera_transform, cursor) else {
            return;
        };
        // The world pick, excluding HUD geometry exactly as the touch pick does.
        let exclude = pointer.pick_exclusions();
        let pressed_object = pressed_object(ray, &tool, &mut targets, &exclude);
        gesture.state = Some(GestureState {
            anchor: cursor,
            extend: keyboard.pressed(KeyCode::ShiftLeft)
                || keyboard.pressed(KeyCode::ShiftRight)
                || keyboard.pressed(KeyCode::ControlLeft)
                || keyboard.pressed(KeyCode::ControlRight),
            pressed_object,
            banding: false,
        });
        return;
    }

    let Some(active) = gesture.state.as_mut() else {
        return;
    };

    // -- Drag: grow an empty-world press into a rubber-band sweep. ------------
    if buttons.pressed(MouseButton::Left) {
        let cursor = window.cursor_position().unwrap_or(active.anchor);
        let moved = cursor.distance(active.anchor);
        if active.pressed_object.is_none() && (active.banding || moved > CLICK_SLOP) {
            active.banding = true;
            let (min, max) = crate::edit_math::rect_from_corners(active.anchor, cursor);
            band.show(min, max);
            *selection.rect_pending_mut() =
                sweep_candidates(min, max, camera, camera_transform, &targets.candidates);
        }
        return;
    }

    // -- Release: commit the gesture. -----------------------------------------
    let Some(finished) = gesture.state.take() else {
        return;
    };
    band.hide();
    if finished.banding {
        // Commit the sweep: extend keeps the existing selection, plain replaces.
        // The sweep is taken **before** the replace, because `clear` empties the
        // tentative set along with the committed one — clearing first left every
        // plain (non-extend) rubber band committing an empty vector, so the
        // gesture selected nothing at all and only a Shift-sweep ever worked.
        let pending = core::mem::take(selection.rect_pending_mut());
        if !finished.extend {
            selection.clear();
        }
        for (scoped, entity) in pending {
            if let Some(full) = targets.state.full_key(&scoped) {
                selection.insert(scoped, full, entity);
            }
        }
        return;
    }
    // A click (within slop).
    match finished.pressed_object {
        Some((scoped, full, entity)) => {
            if finished.extend {
                if selection.is_selected(scoped) {
                    selection.remove(scoped);
                } else {
                    selection.insert(scoped, full, entity);
                }
            } else {
                selection.select_only(scoped, full, entity);
            }
        }
        None => {
            // A click on empty world deselects (plain click only; an extend
            // click on nothing leaves the selection alone, as the reference
            // does).
            if !finished.extend {
                selection.clear();
            }
        }
    }
}

/// The Select Face tool's click resolution (the reference's `LLToolFace`
/// `pickCallback`): pick the prim face under `ray` and fold it into the per-face
/// selection — plain click replaces the whole selection with that one face,
/// `shift` extends / toggles it. A click on empty world deselects (plain click
/// only). A worn attachment or a hit with no face index is ignored. The picked
/// **prim** (not its linkset root) is what carries the face, matching the
/// reference, whose face selection is always per-object.
fn handle_face_pick(
    ray: Ray3d,
    shift: bool,
    targets: &mut SelectTargets,
    exclude: &HashSet<Entity>,
    selection: &mut SelectionSet,
) {
    let Some(hit) = targets.picker.pick(ray, &mut targets.ray_cast, exclude) else {
        // Empty world: a plain click clears the selection; shift leaves it.
        if !shift {
            selection.clear();
        }
        return;
    };
    if hit.summary.attachment {
        return;
    }
    // A negative face index is the reference's "no face" sentinel.
    let Ok(face_index) = u16::try_from(hit.surface.face_index) else {
        return;
    };
    let face = PrimFaceId::new(face_index);
    let scoped = hit.summary.picked_scoped;
    let full = hit.summary.picked_full;
    let Some(entity) = targets.state.entity_by_scoped(&scoped) else {
        return;
    };
    if shift {
        selection.toggle_face(scoped, full, entity, face);
    } else {
        selection.select_only_face(scoped, full, entity, face);
    }
}

/// Sweep every selectable in-world volume object against the rubber-band
/// rectangle: project the corners of each object's scale box and apply the
/// inclusive overlap test.
fn sweep_candidates(
    min: Vec2,
    max: Vec2,
    camera: &Camera,
    camera_transform: &GlobalTransform,
    candidates: &Query<(Entity, &SceneObject, &ObjectSlMotion, &GlobalTransform)>,
) -> Vec<(ScopedObjectId, Entity)> {
    let mut swept = Vec::new();
    for (entity, scene, motion, global) in candidates.iter() {
        if !motion.is_root || motion.attachment {
            continue;
        }
        if !matches!(
            scene.category,
            ObjectCategory::Prim | ObjectCategory::Sculpt | ObjectCategory::Mesh
        ) {
            continue;
        }
        // The eight corners of the object's own scale box, projected to the
        // viewport (corners behind the camera project to nothing).
        let half = Vec3::new(
            motion.scale.x * 0.5,
            motion.scale.y * 0.5,
            motion.scale.z * 0.5,
        );
        let corners = (0_u8..8_u8).filter_map(|index| {
            let corner = Vec3::new(
                if index & 1 == 0 { -half.x } else { half.x },
                if index & 2 == 0 { -half.y } else { half.y },
                if index & 4 == 0 { -half.z } else { half.z },
            );
            let world = global.transform_point(corner);
            camera.world_to_viewport(camera_transform, world).ok()
        });
        if rect_selects(min, max, corners, true) {
            swept.push((scene.scoped_id, entity));
        }
    }
    swept
}

/// Show (spawning on first use) and place the rubber-band rectangle node.
fn show_rubber_band(
    min: Vec2,
    max: Vec2,
    band: &mut RubberBandNode,
    ui_root: Option<&UiRoot>,
    band_nodes: &mut Query<(&mut Node, &mut Visibility)>,
    commands: &mut Commands,
) {
    let rect_node = Node {
        position_type: PositionType::Absolute,
        left: Val::Px(min.x),
        top: Val::Px(min.y),
        width: Val::Px(max.x - min.x),
        height: Val::Px(max.y - min.y),
        border: UiRect::all(Val::Px(1.0)),
        ..Default::default()
    };
    if let Some(node) = band.node
        && let Ok((mut layout, mut visibility)) = band_nodes.get_mut(node)
    {
        *layout = rect_node;
        *visibility = Visibility::Visible;
        return;
    }
    let Some(root) = ui_root.map(|root| root.0) else {
        return;
    };
    let node = commands
        .spawn((
            rect_node,
            BorderColor::all(RUBBER_BAND_BORDER),
            BackgroundColor(RUBBER_BAND_FILL),
            // Draw over floaters' base layer but never intercept the pointer.
            Pickable::IGNORE,
            Visibility::Visible,
            Name::new("edit-selection:rubber-band"),
            ChildOf(root),
        ))
        .id();
    band.node = Some(node);
}

/// Hide the rubber-band rectangle between sweeps.
fn hide_rubber_band(band: &RubberBandNode, band_nodes: &mut Query<(&mut Node, &mut Visibility)>) {
    if let Some(node) = band.node
        && let Ok((_layout, mut visibility)) = band_nodes.get_mut(node)
    {
        *visibility = Visibility::Hidden;
    }
}

/// `Escape` (in the world, with the build tool active) deselects everything —
/// the reference's escape-out of an edit selection.
pub(crate) fn clear_selection_on_escape(
    tool: Res<EditToolState>,
    context: Res<crate::world_api::InputContext>,
    focus: Res<InputFocus>,
    keyboard: Res<ButtonInput<KeyCode>>,
    mut selection: ResMut<SelectionSet>,
) {
    if !tool.active || !context.is_world() || focus.get().is_some() {
        return;
    }
    if keyboard.just_pressed(KeyCode::Escape) && !selection.is_empty() {
        selection.clear();
    }
}

/// **Delete** derezzes the selected in-world objects to the Trash while the build
/// tool is active and the **world** owns input (the reference's build-mode Delete
/// accelerator). Gated on [`InputContext::is_world`], so a focused inventory /
/// contents list (which makes the context `UiWidget`) keeps `Delete` for *its*
/// selection instead — the three delete handlers never fight over the key. Each
/// selected part is resolved to its linkset **root** and deduplicated, matching
/// the object pie's Delete; the simulator arbitrates the permission.
///
/// A press that deletes nothing says why in the log — at debug where the key
/// was simply not the selection's, and as a warning where it was and there is
/// no Trash to send anything to yet. It used to return without a word either
/// way, which left a prim that "would not delete" with nothing to read.
fn delete_selected_objects(
    (tool, context): (Res<EditToolState>, Res<InputContext>),
    keyboard: Res<ButtonInput<KeyCode>>,
    selection: Res<SelectionSet>,
    objects: Res<ObjectState>,
    inventory: Res<InventoryModel>,
    mut commands: MessageWriter<SlCommand>,
    rlv: RlvGate,
) {
    if !keyboard.just_pressed(KeyCode::Delete) {
        return;
    }
    if !tool.active {
        debug!("build-tools: Delete with the build tool off; not the selection's");
        return;
    }
    if !context.is_world() {
        debug!(
            context = ?*context,
            "build-tools: Delete while the UI has the keyboard; not the selection's"
        );
        return;
    }
    if selection.is_empty() {
        debug!("build-tools: Delete with nothing selected");
        return;
    }
    // A delete goes to the Trash, and the Trash comes with the inventory's
    // skeleton: in the moments after a login there is none to name.
    let Some(trash) = inventory.folder_by_type(FolderType::Trash) else {
        warn!(
            "build-tools: Delete with {} object(s) selected and no Trash folder known yet; \
             nothing was deleted",
            selection.iter().count()
        );
        return;
    };
    // The selected parts resolved to their linkset roots, deduplicated (derez
    // acts on whole objects, as the object pie's Delete does).
    let mut roots: Vec<ScopedObjectId> = Vec::new();
    for node in selection.iter() {
        let root = objects.linkset_root_of(&node.scoped).unwrap_or(node.scoped);
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    if roots.is_empty() {
        return;
    }
    // `rlvCanDeleteOrReturn`, as the reference's `enable_object_delete` asks.
    if let Some(root) = roots
        .iter()
        .find(|root| !rlv.allows_delete_or_return(**root))
    {
        info!("build-tools: RLV forbids deleting {root:?}; nothing was deleted");
        return;
    }
    commands.write(SlCommand(Command::DerezObjects {
        local_ids: roots,
        destination: DeRezDestination::Trash(trash),
        transaction_id: TransactionId::from(Uuid::new_v4()),
        group_id: None,
    }));
}

/// Fold the session's selection-related events into the set: `ObjectProperties`
/// replies onto their nodes, a simulator's `ForceObjectSelect` into the
/// highlights, and a killed object out of both.
fn ingest_selection_events(
    mut events: MessageReader<SlEvent>,
    state: Res<ObjectState>,
    mut selection: ResMut<SelectionSet>,
    mut wire: ResMut<WireSelection>,
) {
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::ObjectProperties(properties) => {
                // `bypass_change_detection` is deliberately NOT used: a
                // properties arrival is a real change the floater re-reads.
                if !selection.apply_properties(properties.clone()) {
                    debug!(
                        "edit-selection: ObjectProperties for unselected object {:?}",
                        properties.object_id
                    );
                }
            }
            // The simulator's answer to About Land's Show (`ParcelSelectObjects`):
            // despite the name it **highlights** — the reference's
            // `processForceObjectSelect` deselects everything on a reset, then
            // `highlightObjectAndFamily`s each object ("Don't select, just
            // highlight"). Selecting them instead opened them for editing and
            // took the resident's own selection away. The deselect goes out on
            // the wire as any deselect does (`sync_selection_wire`): nothing on
            // the simulator's side was deselected by its message.
            SlSessionEvent::ForceObjectSelect {
                reset_list,
                objects,
            } => {
                if *reset_list {
                    selection.clear();
                }
                for scoped in objects {
                    let root = state.linkset_root_of(scoped).unwrap_or(*scoped);
                    if let Some(entity) = state.entity_by_scoped(&root) {
                        selection.highlight(root, entity);
                    }
                }
            }
            SlSessionEvent::ObjectRemoved { local_id, .. } => {
                if selection.is_selected(*local_id) {
                    selection.remove(*local_id);
                }
                selection.unhighlight(*local_id);
                selection
                    .rect_pending_mut()
                    .retain(|(scoped, _entity)| scoped != local_id);
                // Gone from the region — nothing to deselect on the wire.
                wire.synced.remove(local_id);
            }
            _other => {}
        }
    }
}

/// Keep what RLV's `@edit` family forbids editing out of the selection, before
/// the wire hears of it — the one gate every way of selecting goes through (a
/// click, a rubber band, Edit from a pie, Select All), as the reference's
/// `LLSelectMgr` drops a node `RlvActions::canEdit` refuses.
fn prune_rlv_uneditable(mut selection: ResMut<SelectionSet>, rlv: RlvGate) {
    if rlv.is_unrestricted() {
        return;
    }
    let refused: Vec<ScopedObjectId> = selection
        .iter()
        .map(|node| node.scoped)
        .filter(|scoped| {
            !rlv.allows(|actions| {
                rlv.object(*scoped)
                    .is_none_or(|object| actions.can_edit_object(&object))
            })
        })
        .collect();
    for scoped in refused {
        info!("selection: RLV forbids editing {scoped:?}; deselected");
        selection.remove(scoped);
    }
}

/// Diff the selection set against what has been sent on the wire, sending
/// `ObjectSelect` for additions (which also subscribes the `ObjectProperties`
/// reply) and `ObjectDeselect` for removals.
fn sync_selection_wire(
    selection: Res<SelectionSet>,
    mut wire: ResMut<WireSelection>,
    mut commands: MessageWriter<SlCommand>,
) {
    if !selection.is_changed() {
        return;
    }
    let current: HashSet<ScopedObjectId> = selection.iter().map(|node| node.scoped).collect();
    let added: Vec<ScopedObjectId> = current
        .iter()
        .filter(|scoped| !wire.synced.contains(scoped))
        .copied()
        .collect();
    let removed: Vec<ScopedObjectId> = wire
        .synced
        .iter()
        .filter(|scoped| !current.contains(scoped))
        .copied()
        .collect();
    if !added.is_empty() {
        commands.write(SlCommand(Command::RequestObjectProperties {
            local_ids: added.clone(),
        }));
    }
    if !removed.is_empty() {
        commands.write(SlCommand(Command::DeselectObjects {
            local_ids: removed.clone(),
        }));
    }
    wire.synced = current;
}

/// Keep the selection highlight overlays in step with the set: every face mesh
/// under a selected object (or one tentatively swept by the rubber band, or one
/// the simulator asked to have highlighted) gets a translucent overlay child
/// sharing its mesh; stale overlays are despawned.
///
/// Runs its reconciliation every frame — the face sets are small and the walk
/// is cheap — so a face rebuilt by an LOD swap (which despawns the old face
/// entities, taking their overlays with them) regains its overlay without any
/// extra bookkeeping.
fn apply_selection_highlight(
    tool: Res<EditToolState>,
    selection: Res<SelectionSet>,
    mut overlays: Query<(
        Entity,
        &ChildOf,
        &mut SelectionHighlightOverlay,
        &mut MeshMaterial3d<FaceMaterial>,
    )>,
    mut world: HighlightWorld,
) {
    // The desired overlay set: face entity → the outline it should wear. A
    // committed outline (primary, then root, then child) wins over a tentative one
    // when both apply.
    let mut desired: HashMap<Entity, DesiredOutline> = HashMap::new();
    // The same set by scoped id, for the worn rigged faces the hierarchy walk
    // cannot reach ([`collect_worn_faces`]).
    let mut objects: HashMap<ScopedObjectId, HighlightKind> = HashMap::new();
    // In Select Face mode the per-face grid cursor ([`apply_face_cursor_highlight`])
    // is the highlight; the whole-object silhouette outline is suppressed so the
    // two do not stack.
    if tool.active && tool.tool != EditTool::SelectFace {
        let primary_entity = selection.primary().map(|node| node.entity);
        for node in selection.iter() {
            // The last-selected object's own root prim reads as the primary
            // (the one the fields / gizmo follow and the future link root); the
            // other selected roots stay parent-yellow.
            let root_kind = if Some(node.entity) == primary_entity {
                HighlightKind::Primary
            } else {
                HighlightKind::Root
            };
            world.collect_faces(
                node.entity,
                root_kind,
                HighlightKind::Child,
                &mut desired,
                &mut objects,
            );
        }
        for (_scoped, entity) in selection.rect_pending() {
            world.collect_faces(
                *entity,
                HighlightKind::Pending,
                HighlightKind::Pending,
                &mut desired,
                &mut objects,
            );
        }
    }
    // The simulator's highlight is drawn whatever the tool, in the tentative
    // colour: the reference draws its highlighted objects in the same
    // highlight colours a rubber band's sweep takes.
    for (_scoped, entity) in selection.highlighted() {
        world.collect_faces(
            *entity,
            HighlightKind::Pending,
            HighlightKind::Pending,
            &mut desired,
            &mut objects,
        );
    }
    collect_worn_faces(&objects, &world.worn, &mut desired);
    // Despawn stale overlays; an overlay whose face is still highlighted stays,
    // taking the new colour in place rather than being rebuilt. That matters for
    // a mesh face, whose overlay is a derived wireframe mesh: promoting one
    // selection to primary re-colours a whole linkset, and rebuilding a body's
    // worth of edges to change a tint would be a visible hitch.
    for (overlay, child_of, mut marker, mut material) in &mut overlays {
        match desired.remove(&child_of.parent()) {
            Some(outline) => {
                if outline.kind != marker.kind {
                    marker.kind = outline.kind;
                    material.0 = world.assets.material(outline.kind);
                }
            }
            None => world.commands.entity(overlay).despawn(),
        }
    }
    // Spawn the missing ones: a wireframe of the face's mesh for a mesh object (or
    // a rigged face), a silhouette ribbon otherwise — see
    // [`HighlightWorld::spawn_outline_overlay`].
    for (face, outline) in desired {
        world.spawn_outline_overlay(
            face,
            outline,
            SelectionHighlightOverlay { kind: outline.kind },
        );
    }
}

/// The face-mesh query both highlight reconcilers walk: a face's mesh and, when
/// it is rigged, the skin its overlay has to be drawn with.
type HighlightFaceQuery<'w, 's> =
    Query<'w, 's, (&'static Mesh3d, Option<&'static SkinnedMesh>), With<PrimFaceEntity>>;

/// The worn-rigged-face query both reconcilers walk once the hierarchy walk is
/// done: a face and the worn object it renders. These faces hang off their
/// **wearer's** body root, so nothing under the selected object's entity leads to
/// them — see [`collect_worn_faces`].
type WornFaceQuery<'w, 's> = Query<'w, 's, (Entity, &'static WornPickTarget), With<PrimFaceEntity>>;

/// Everything an outline reconciler walks and writes through, bundled as one
/// [`SystemParam`].
///
/// [`apply_selection_highlight`] and [`apply_drag_hover_highlight`] are the same
/// reconcile in two colours under two markers, so they take the same eight
/// things; what differs between them — which overlay marker, which trigger — is
/// what stays in each system's own signature.
#[derive(bevy::ecs::system::SystemParam)]
struct HighlightWorld<'w, 's> {
    /// The shared outline materials, one per [`HighlightKind`].
    assets: Res<'w, HighlightAssets>,
    /// Parent → children: the walk's edges.
    children: Query<'w, 's, &'static Children>,
    /// Scene identities, to tell a linkset child from its root.
    scene: Query<'w, 's, &'static SceneObject>,
    /// Local transforms, to accumulate the face-space → metres scale.
    transforms: Query<'w, 's, &'static Transform>,
    /// The faces and the skins that pose them.
    faces: HighlightFaceQuery<'w, 's>,
    /// The worn rigged faces the hierarchy walk cannot reach.
    worn: WornFaceQuery<'w, 's>,
    /// The mesh store a wireframe overlay is derived into.
    meshes: ResMut<'w, Assets<Mesh>>,
    /// What spawns and despawns the overlays.
    commands: Commands<'w, 's>,
}

impl HighlightWorld<'_, '_> {
    /// Collect every face-mesh entity under `root` (the object's own faces and its
    /// linkset children's) into `desired`, colouring the selected object's own root
    /// faces as `root_kind` and any linkset child's (a descendant carrying its own
    /// [`SceneObject`]) as `child_kind` — the reference's parent / child silhouette
    /// split, with the primary root distinguished. A stronger outline (primary,
    /// then root, then child) wins over a tentative ([`HighlightKind::Pending`])
    /// one when both apply.
    ///
    /// The walk also carries down the two things [`spawn_outline_overlay`] cannot
    /// read off a face entity: which of the two highlights that face's **object**
    /// takes ([`ObjectCategory::Mesh`] — the reference's `isMesh()`), and the scale
    /// accumulated from the selection root down to the face, which is the object's
    /// Second Life size (it sits on the object's geometry holder, not on the object
    /// entity). Accumulating the local `Transform`s rather than reading the face's
    /// `GlobalTransform` keeps this correct on the frame a face is rebuilt, before
    /// transform propagation has run for it.
    fn collect_faces(
        &self,
        root: Entity,
        root_kind: HighlightKind,
        child_kind: HighlightKind,
        desired: &mut HashMap<Entity, DesiredOutline>,
        worn: &mut HashMap<ScopedObjectId, HighlightKind>,
    ) {
        let scale_of = |entity: Entity| {
            self.transforms
                .get(entity)
                .map_or(Vec3::ONE, |transform| transform.scale)
        };
        let mut stack = vec![(
            root,
            false,
            self.scene.get(root).ok().map(|object| object.category),
            scale_of(root),
        )];
        while let Some((entity, mut is_child, mut category, mut scale)) = stack.pop() {
            // Crossing into a descendant that is its own scene object means the
            // subtree below belongs to a linkset child, whose own kind decides its
            // own highlight.
            if entity != root
                && let Ok(object) = self.scene.get(entity)
            {
                is_child = true;
                category = Some(object.category);
            }
            // Every object the walk crosses is noted by scoped id, because its
            // **rigged** faces are not in this subtree at all — a worn rigged submesh
            // hangs off its wearer's body root, not its own object entity, and is
            // reached through [`WornPickTarget`] after the walk.
            if let Ok(object) = self.scene.get(entity) {
                let kind = if is_child { child_kind } else { root_kind };
                merge_kind(worn, object.scoped_id, kind);
            }
            if entity != root {
                // Component-wise: the glam `Vec3` operators trip the workspace
                // `arithmetic_side_effects` lint.
                let step = scale_of(entity);
                scale = Vec3::new(scale.x * step.x, scale.y * step.y, scale.z * step.z);
            }
            if self.faces.contains(entity) {
                let kind = if is_child { child_kind } else { root_kind };
                merge_outline(
                    desired,
                    entity,
                    DesiredOutline {
                        kind,
                        mesh_object: category == Some(ObjectCategory::Mesh),
                        scale,
                    },
                );
            }
            if let Ok(list) = self.children.get(entity) {
                for child in list.iter() {
                    stack.push((child, is_child, category, scale));
                }
            }
        }
    }

    /// Spawn one outline overlay on `face` — the shared body of the selection
    /// highlight and the drag-drop hover highlight, which draw the same two
    /// highlights in different colours under different markers.
    ///
    /// The reference splits by **object kind**: `LLSelectMgr::renderSilhouettes`
    /// sends every object whose volume `isMesh()` — an uploaded mesh asset, rigged or
    /// not — to `renderMeshSelection_f`, which wireframes its selected faces, and
    /// only prims, sculpts, trees and grass reach `renderOneSilhouette`. So a face of
    /// an [`ObjectCategory::Mesh`] object (`outline.mesh_object`) gets
    /// [`crate::selection_wireframe`]'s line-list derivation of its mesh, and every
    /// other face wears the **silhouette ribbon**
    /// ([`crate::selection_silhouette`]): its view-dependent silhouette edges,
    /// widened into quads standing off the surface.
    ///
    /// A silhouette depends on where the camera is, which this spawn does not know —
    /// it is [`update_selection_silhouettes`] that derives the geometry and inserts
    /// the [`Mesh3d`], every frame the view has moved enough to matter. So the
    /// overlay is spawned here with the marker component alone; a face is outlined
    /// from the same frame, because that system runs after both reconcilers.
    ///
    /// A **rigged** face takes the wireframe whatever its object says, because a
    /// silhouette derived from its mesh asset would be the *bind pose's* edge set:
    /// the drawn geometry exists only in the GPU joint palette. It additionally
    /// carries the skin that poses it and the [`SkinPoseTwin`] that earns that skin
    /// the same GPU palette as the face. See that module for the details.
    ///
    /// A face whose mesh is not loaded (or is not an indexed triangle list) gets no
    /// wireframe this frame; the reconciler runs every frame, so it gains one as soon
    /// as the mesh is there.
    fn spawn_outline_overlay(
        &mut self,
        face: Entity,
        outline: DesiredOutline,
        marker: impl Bundle,
    ) {
        let Ok((mesh, skin)) = self.faces.get(face) else {
            return;
        };
        let material = self.assets.material(outline.kind);
        if skin.is_none() && !outline.mesh_object {
            self.commands.spawn((
                MeshMaterial3d(material),
                // The ribbon is built in the face's own space, so the overlay adds no
                // transform of its own — as the wireframe does not either.
                Transform::IDENTITY,
                NotShadowCaster,
                marker,
                EditorOverlay,
                SilhouetteOverlay::default(),
                ChildOf(face),
                OUTLINE_VISIBILITY,
            ));
            return;
        }
        // A rigged face's geometry is already in metres and its entity transform is
        // ignored by the skinned draw; an unrigged mesh object's is in the asset's
        // normalized space, with the object's Second Life size on the geometry holder
        // above it. Only the latter has a scale for the lift to compensate for.
        let scale = if skin.is_some() {
            Vec3::ONE
        } else {
            outline.scale
        };
        let Some(wireframe) = self
            .meshes
            .get(&mesh.0)
            .and_then(|source| crate::selection_wireframe::wireframe_mesh(source, scale))
        else {
            return;
        };
        let mut overlay = self.commands.spawn((
            Mesh3d(self.meshes.add(wireframe)),
            MeshMaterial3d(material),
            // No inflate: the wireframe hugs the face it outlines, carrying its lift
            // off the surface in the geometry — which is also the only lever left on a
            // skinned draw, whose vertices come from the joint palette.
            Transform::IDENTITY,
            NotShadowCaster,
            marker,
            EditorOverlay,
            ChildOf(face),
            OUTLINE_VISIBILITY,
        ));
        if let Some(skin) = skin {
            overlay.insert((skin.clone(), SkinPoseTwin { source: face }));
        }
    }
}

/// What one face's outline overlay should be, as [`collect_faces`] works it out
/// from the object the face hangs under: its colour, whether that object is an
/// uploaded **mesh** (which the reference wireframes rather than silhouettes),
/// and the scale between the face mesh's own space and metres.
#[derive(Clone, Copy, Debug)]
struct DesiredOutline {
    /// The outline colour — parent, child, primary, tentative, or a drop target's.
    kind: HighlightKind,
    /// Whether the face's object is an uploaded mesh asset
    /// ([`ObjectCategory::Mesh`], the reference's `LLVOVolume::isMesh`).
    mesh_object: bool,
    /// Metres per unit of the face mesh's own space, from the transforms between
    /// the selection root and the face. Only the wireframe path uses it, to keep
    /// its lift a world distance.
    scale: Vec3,
}

/// An outline overlay drawing a [`crate::selection_silhouette`] ribbon, and what
/// the ribbon it currently holds was derived from — so the derivation is redone
/// when, and only when, one of those inputs has moved enough to show.
#[derive(Component, Debug, Default)]
struct SilhouetteOverlay {
    /// The face mesh the ribbon was derived from, or [`None`] before the first
    /// build. A face whose mesh asset is swapped or rewritten in place (an LOD
    /// change, a flexi's per-frame reshape) is rebuilt from the new geometry.
    source: Option<AssetId<Mesh>>,
    /// Where the camera stood, in the face's own space, when the edge set was
    /// derived. The silhouette is view-dependent, so this is what goes stale.
    view: Vec3,
    /// The ribbon's width in metres at that build.
    thickness: f32,
    /// Metres per unit of the face mesh's own space at that build — a resized
    /// object changes what a world distance is worth locally.
    scale: Vec3,
}

/// Derive the silhouette ribbon of every outlined prim / sculpt / tree / grass
/// face, and re-derive it as the view moves — the port of the reference's
/// `LLSelectMgr::updateSilhouettes`, which regenerates a node's silhouette
/// through `LLVOVolume::generateSilhouette(node, camera_origin)`.
///
/// The reference regenerates only when the **object** is flagged moved or its
/// silhouette missing, which leaves the edge set stale while the camera swings
/// around a stationary prim. This rebuilds on the camera's own movement too
/// ([`SILHOUETTE_REBUILD_ANGLE`], [`SILHOUETTE_REBUILD_WIDTH`]), under the same
/// per-frame budget the reference works to ([`MAX_SILHOUETTES_PER_FRAME`],
/// its `MAX_SILS_PER_FRAME`), stalest first.
///
/// Runs after both highlight reconcilers, so a face outlined this frame is
/// outlined *in* this frame rather than the next.
fn update_selection_silhouettes(
    camera: Query<(&GlobalTransform, &Projection), With<ViewerCamera>>,
    faces: Query<(&Mesh3d, &GlobalTransform)>,
    mut overlays: Query<(Entity, &ChildOf, &mut SilhouetteOverlay, Option<&Mesh3d>)>,
    mut mesh_events: MessageReader<AssetEvent<Mesh>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut commands: Commands,
) {
    // A face mesh rewritten in place this frame (a flexi reshaping, an LOD block
    // arriving into the same asset) has to be re-walked whatever the camera did.
    let mut rewritten: HashSet<AssetId<Mesh>> = HashSet::new();
    for event in mesh_events.read() {
        if let AssetEvent::Modified { id } = *event {
            rewritten.insert(id);
        }
    }
    let Ok((eye, projection)) = camera.single() else {
        return;
    };
    let fov = match projection {
        Projection::Perspective(perspective) => perspective.fov,
        _other => crate::viewer_camera::DEFAULT_FIELD_OF_VIEW,
    };
    let eye = eye.translation();
    // The stale overlays and how stale each is, so a budget that cannot cover them
    // all spends itself on the ones furthest from what they should be drawing.
    let mut stale: Vec<(f32, Entity, SilhouetteInputs)> = Vec::new();
    for (entity, child_of, overlay, mesh) in &overlays {
        let Ok((face_mesh, face)) = faces.get(child_of.parent()) else {
            continue;
        };
        let inputs = SilhouetteInputs::of(face_mesh, face, eye, fov);
        // An overlay with no ribbon at all (just spawned), one whose face swapped
        // mesh, and one whose mesh was rewritten under it are all outlining the
        // wrong thing outright, so they outrank any amount of drift.
        let unbuilt = mesh.is_none()
            || overlay.source != Some(inputs.source)
            || rewritten.contains(&inputs.source);
        let staleness = if unbuilt {
            f32::INFINITY
        } else {
            inputs.staleness(overlay)
        };
        if staleness > 0.0 {
            stale.push((staleness, entity, inputs));
        }
    }
    stale.sort_by(|(first, _, _), (second, _, _)| second.total_cmp(first));
    stale.truncate(MAX_SILHOUETTES_PER_FRAME);
    for (_staleness, entity, inputs) in stale {
        let Ok((_entity, _child_of, mut overlay, mesh)) = overlays.get_mut(entity) else {
            continue;
        };
        // Scoped so the borrow of the mesh store ends before the derived ribbon is
        // written back into it.
        let ribbon = {
            let Some(source) = meshes.get(inputs.source) else {
                continue;
            };
            crate::selection_silhouette::silhouette_mesh(
                source,
                inputs.scale,
                inputs.view,
                inputs.thickness,
            )
        };
        let Some(ribbon) = ribbon else {
            // No silhouette edges (a face whose geometry this frame is degenerate,
            // or one that is not an indexed triangle list at all): leave whatever
            // the overlay draws and try again next frame, as the reconciler does
            // for a face whose mesh has not loaded.
            continue;
        };
        match mesh {
            // Written back into the mesh the overlay already draws, so a rebuild
            // costs a vertex upload rather than an asset handle's whole lifecycle.
            Some(handle) => {
                if let Err(error) = meshes.insert(&handle.0, ribbon) {
                    // Only reachable if the overlay's own handle has been
                    // invalidated under it, which nothing here does; next frame's
                    // "no mesh" test rebuilds it from scratch, so this state is
                    // reported rather than silently carried.
                    warn!("edit-selection: silhouette ribbon not stored: {error:?}");
                    continue;
                }
            }
            None => {
                commands.entity(entity).insert(Mesh3d(meshes.add(ribbon)));
            }
        }
        overlay.source = Some(inputs.source);
        overlay.view = inputs.view;
        overlay.thickness = inputs.thickness;
        overlay.scale = inputs.scale;
    }
}

/// What one face's silhouette is derived from this frame: the mesh it walks and
/// the view it is walked for.
#[derive(Clone, Copy, Debug)]
struct SilhouetteInputs {
    /// The face's mesh asset.
    source: AssetId<Mesh>,
    /// The camera, in the face mesh's own space.
    view: Vec3,
    /// The ribbon's width in metres — the reference's `silhouette_thickness`:
    /// the view distance scaled by [`HIGHLIGHT_THICKNESS`] and by how far the
    /// field of view is from the default, so it is a constant width on screen.
    thickness: f32,
    /// Metres per unit of the face mesh's own space, on each axis.
    scale: Vec3,
}

impl SilhouetteInputs {
    /// The inputs for `face` (drawing `mesh`) as seen from `eye` through a
    /// vertical field of view of `fov` radians.
    ///
    /// The reference's matching special case for a **HUD** attachment — whose
    /// geometry is drawn through an orthographic projection, so a view distance
    /// means nothing for it and `renderOneSilhouette` substitutes the HUD zoom —
    /// is not ported, because a HUD face cannot reach this: the world pick
    /// excludes the HUD render layer outright ([`SelectPointer::pick_exclusions`]).
    fn of(mesh: &Mesh3d, face: &GlobalTransform, eye: Vec3, fov: f32) -> Self {
        let distance = eye.distance(face.translation());
        Self {
            source: mesh.0.id(),
            view: face.affine().inverse().transform_point3(eye),
            thickness: distance
                * HIGHLIGHT_THICKNESS
                * (fov / crate::viewer_camera::DEFAULT_FIELD_OF_VIEW),
            scale: face.scale(),
        }
    }

    /// How far past its rebuild thresholds the ribbon `overlay` holds has drifted
    /// — `0.0` when it is still good, and larger the worse it is, so a budgeted
    /// frame can spend itself on the worst first.
    ///
    /// The two drifts are measured against their own thresholds and the larger
    /// wins, which is what makes them comparable: a turn of twice the angle
    /// budget and an approach of twice the width budget are equally overdue.
    fn staleness(&self, overlay: &SilhouetteOverlay) -> f32 {
        let turn = overlay
            .view
            .normalize_or_zero()
            .dot(self.view.normalize_or_zero());
        let turn = turn.clamp(-1.0, 1.0).acos() / SILHOUETTE_REBUILD_ANGLE;
        let widest = self.thickness.abs().max(overlay.thickness.abs());
        let width = if widest <= f32::EPSILON {
            0.0
        } else {
            ((self.thickness - overlay.thickness).abs() / widest) / SILHOUETTE_REBUILD_WIDTH
        };
        let resized = if overlay.scale.distance(self.scale) > f32::EPSILON {
            f32::INFINITY
        } else {
            0.0
        };
        let drift = turn.max(width).max(resized);
        if drift > 1.0 { drift } else { 0.0 }
    }
}

/// Draw the drag-drop hover outline: while an inventory drag hovers an object
/// that accepts the drop ([`DragHoverHighlight`]), every face of that object (and
/// its linkset family) gets an outline overlay — green when you may edit it, red
/// when it is foreign (the reference's `highlightObjectAndFamily` during a drag).
/// A separate overlay from the selection's, so the two reconcilers never fight.
fn apply_drag_hover_highlight(
    hover: Res<DragHoverHighlight>,
    mut overlays: Query<(
        Entity,
        &ChildOf,
        &mut DragHoverOverlay,
        &mut MeshMaterial3d<FaceMaterial>,
    )>,
    mut last_target: Local<Option<Entity>>,
    mut world: HighlightWorld,
) {
    let mut desired: HashMap<Entity, DesiredOutline> = HashMap::new();
    if let Some(target) = hover.hover {
        let kind = if target.foreign {
            HighlightKind::DropForeign
        } else {
            HighlightKind::DropAccept
        };
        // One colour for the whole family (the drop targets this object) — pass
        // the same kind for the root and its children.
        let mut objects: HashMap<ScopedObjectId, HighlightKind> = HashMap::new();
        world.collect_faces(target.root, kind, kind, &mut desired, &mut objects);
        collect_worn_faces(&objects, &world.worn, &mut desired);
    }
    // The draw half of the same diagnostic the hover driver writes
    // (`sl_viewer::drag_hover`): with a target published, this says how many faces
    // of it the outline actually found. A target with **no** faces is the one
    // failure the driver cannot see — an object whose render entity is not the one
    // its faces hang under.
    let target = hover.hover.map(|target| target.root);
    if *last_target != target {
        *last_target = target;
        debug!(
            target: crate::inventory_drag::DRAG_HOVER_LOG_TARGET,
            "drag hover outline: target {target:?}, {} face(s) to outline",
            desired.len()
        );
    }
    // Despawn stale overlays; one still hovered stays and takes the new colour in
    // place (a drop target that flips own → foreign), as the selection outline does.
    for (overlay, child_of, mut marker, mut material) in &mut overlays {
        match desired.remove(&child_of.parent()) {
            Some(outline) => {
                if outline.kind != marker.kind {
                    marker.kind = outline.kind;
                    material.0 = world.assets.material(outline.kind);
                }
            }
            None => world.commands.entity(overlay).despawn(),
        }
    }
    // Spawn the missing ones (the same overlay the selection outline draws —
    // a silhouette ribbon on a prim face, a wireframe on a mesh object's or a
    // rigged one).
    for (face, outline) in desired {
        world.spawn_outline_overlay(face, outline, DragHoverOverlay { kind: outline.kind });
    }
}

/// How strongly one outline claims a face: a committed selection beats a
/// tentative one, and within a selection the primary beats another root, which
/// beats a linkset child. Used to settle a face (or an object) reached twice —
/// selected outright *and* swept by the rubber band, or a linkset child that is
/// also a selected root.
const fn outline_rank(kind: HighlightKind) -> u8 {
    match kind {
        HighlightKind::Primary => 0_u8,
        HighlightKind::Root => 1_u8,
        HighlightKind::Child => 2_u8,
        HighlightKind::Pending => 3_u8,
        // Drag-hover kinds never merge with the selection kinds (they are
        // reconciled by a separate system over their own overlay), so their
        // relative rank is immaterial.
        HighlightKind::DropAccept => 4_u8,
        HighlightKind::DropForeign => 5_u8,
    }
}

/// Claim `face` for `outline`, keeping the stronger colour if something already
/// claimed it. Only the colour merges: the other fields describe the face's own
/// object, so every claim on one face carries the same ones.
fn merge_outline(
    desired: &mut HashMap<Entity, DesiredOutline>,
    face: Entity,
    outline: DesiredOutline,
) {
    desired
        .entry(face)
        .and_modify(|existing| {
            if outline_rank(outline.kind) < outline_rank(existing.kind) {
                existing.kind = outline.kind;
            }
        })
        .or_insert(outline);
}

/// The same merge for the by-scoped-id ledger of objects whose rigged faces are
/// collected after the walk.
fn merge_kind(
    objects: &mut HashMap<ScopedObjectId, HighlightKind>,
    scoped: ScopedObjectId,
    kind: HighlightKind,
) {
    objects
        .entry(scoped)
        .and_modify(|existing| {
            if outline_rank(kind) < outline_rank(*existing) {
                *existing = kind;
            }
        })
        .or_insert(kind);
}

/// Add the outline for every **worn rigged** face of the objects the walk
/// crossed. Such a face is parented under its wearer's body root rather than its
/// own object entity (the skinned vertices are placed by the joint palette, so
/// the entity only carries lifecycle and visibility), which is why
/// [`collect_faces`] cannot reach it and why it carries its
/// [`WornPickTarget`] identity instead — the same handle the GPU pick uses to
/// route a click on a worn mesh to the attachment pies.
///
/// A rigged face always wears the wireframe, so the object-kind and scale fields
/// the silhouette path reads are not consulted for it.
fn collect_worn_faces(
    objects: &HashMap<ScopedObjectId, HighlightKind>,
    worn: &WornFaceQuery,
    desired: &mut HashMap<Entity, DesiredOutline>,
) {
    if objects.is_empty() {
        return;
    }
    for (face, target) in worn {
        let Some(kind) = objects.get(&target.scoped) else {
            continue;
        };
        merge_outline(
            desired,
            face,
            DesiredOutline {
                kind: *kind,
                mesh_object: true,
                scale: Vec3::ONE,
            },
        );
    }
}

// ---------------------------------------------------------------------------
// The Select Face tool's per-face grid cursor.
// ---------------------------------------------------------------------------

/// The face-cursor grid texture's size, in texels (one crisp cell — it is drawn
/// at the face's own texture repeats, so one tile is enough).
const FACE_CURSOR_TEXELS: u32 = 128;

/// Half the width, in texels, of the cursor's white lines (border frame, circle
/// ring, and crosshair). The border sits at the tile edges, so adjacent repeats'
/// borders meet at each integer UV as one hairline.
const FACE_CURSOR_LINE: f32 = 1.5;

/// The face cursor's depth bias, pulling the coplanar grid overlay in front of
/// the face it sits on so it never z-fights the surface it marks.
const FACE_CURSOR_DEPTH_BIAS: f32 = 8.0;

/// The shared face-cursor grid texture — a white cell marker (a border frame, an
/// inscribed circle, and a centred crosshair) on a transparent tile, wrapped
/// `Repeat` so, drawn with a face's own UV transform, it marks every texture
/// repeat: the reference's white "select face" overlay, whose circle and cross
/// make it obvious when a face shows only part of a texture (the cell centre and
/// bounds shift with the placement).
#[derive(Resource, Debug)]
struct FaceCursorAssets {
    /// The repeat-wrapped marker image.
    grid: Handle<Image>,
}

impl FromWorld for FaceCursorAssets {
    /// Build the marker tile once: an opaque-white border frame, inscribed circle
    /// ring, and centred crosshair on a transparent field, with a `Repeat`
    /// sampler.
    fn from_world(world: &mut World) -> Self {
        let size = FACE_CURSOR_TEXELS;
        #[expect(
            clippy::as_conversions,
            clippy::cast_precision_loss,
            reason = "the tile size is a small power of two, exact as f32"
        )]
        let dim = size as f32;
        let half = dim * 0.5;
        // The circle sits just inside the border, its ring the same width as the
        // other lines.
        let radius = half - FACE_CURSOR_LINE * 3.0;
        let texels = usize::try_from(size).unwrap_or(0);
        let mut data = Vec::with_capacity(texels.saturating_mul(texels).saturating_mul(4));
        for y in 0..size {
            for x in 0..size {
                #[expect(
                    clippy::as_conversions,
                    clippy::cast_precision_loss,
                    reason = "texel coordinates are small non-negative integers, exact as f32"
                )]
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                // The border frame: within a line-width of any tile edge.
                let edge = fx < FACE_CURSOR_LINE
                    || fy < FACE_CURSOR_LINE
                    || fx > dim - FACE_CURSOR_LINE
                    || fy > dim - FACE_CURSOR_LINE;
                // The centred crosshair: a horizontal and a vertical line.
                let cross =
                    (fx - half).abs() < FACE_CURSOR_LINE || (fy - half).abs() < FACE_CURSOR_LINE;
                // The inscribed circle ring.
                let dist = ((fx - half).powi(2) + (fy - half).powi(2)).sqrt();
                let circle = (dist - radius).abs() < FACE_CURSOR_LINE;
                // White line texels are opaque; elsewhere transparent so the face's
                // own texture shows through inside each repeat cell.
                let alpha = if edge || cross || circle { 255 } else { 0 };
                data.extend_from_slice(&[255, 255, 255, alpha]);
            }
        }
        let mut image = Image::new(
            Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            data,
            // Encoded bytes, like every texture a face samples: the face shader
            // decodes its base colour after filtering (`TextureUpload::WORLD_COLOR`).
            TextureFormat::Rgba8Unorm,
            RenderAssetUsages::RENDER_WORLD,
        );
        // Wrap the tile so a face's repeat count draws that many grid cells.
        image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: ImageAddressMode::Repeat,
            address_mode_v: ImageAddressMode::Repeat,
            ..ImageSamplerDescriptor::linear()
        });
        let grid = world.resource_mut::<Assets<Image>>().add(image);
        Self { grid }
    }
}

/// A per-face grid-cursor overlay child on a selected face (Select Face tool):
/// the face's own mesh drawn with the white repeat grid.
#[derive(Component, Debug)]
struct FaceCursorOverlay {
    /// The face's texture placement the grid material was built with. A
    /// texture-entry edit (repeats / offset / rotation) changes it on the
    /// *same* face entity, so the reconciler compares and redraws — without it
    /// the grid kept the placement of the moment it was spawned.
    uv: bevy::math::Affine2,
}

/// The face-mesh data the cursor overlay reads: the shared mesh handle, the
/// face's Linden index (to test membership in the selected-face set), and its
/// decoded texture placement (whose UV transform the grid follows so the grid
/// lines land on the texture's repeat boundaries).
type CursorFaceQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Mesh3d,
        &'static PrimFaceEntity,
        &'static FaceTextureDebug,
        Option<&'static SkinnedMesh>,
    ),
>;

/// Everything the face-cursor reconciler walks and writes through, bundled as
/// one [`SystemParam`].
#[derive(bevy::ecs::system::SystemParam)]
struct FaceCursorWorld<'w, 's> {
    /// The shared grid texture the cursor is drawn with.
    assets: Res<'w, FaceCursorAssets>,
    /// Parent → children: the walk's edges.
    children: Query<'w, 's, &'static Children>,
    /// Scene identities, to stop the walk at a linkset child object.
    scene: Query<'w, 's, (), With<SceneObject>>,
    /// The faces, their Linden indices and their texture placements.
    faces: CursorFaceQuery<'w, 's>,
    /// The material store one cursor's grid material is added to.
    materials: ResMut<'w, Assets<FaceMaterial>>,
    /// What spawns and despawns the cursors.
    commands: Commands<'w, 's>,
}

/// Draw the white repeat-grid cursor on the selected faces while the Select Face
/// tool is active: each chosen face gets an overlay child sharing its mesh, drawn
/// with the grid texture under the face's own UV transform so the grid outlines
/// every texture repeat. A node with no explicit face set (`faces == None`)
/// cursors all of its own faces. Reconciled every frame like the silhouette
/// overlays, so a face rebuilt by a texture edit / LOD swap regains its cursor.
fn apply_face_cursor_highlight(
    tool: Res<EditToolState>,
    selection: Res<SelectionSet>,
    overlays: Query<(Entity, &ChildOf, &FaceCursorOverlay)>,
    mut cursor: FaceCursorWorld,
) {
    // The desired cursor set: face entity → its texture placement.
    let mut desired: HashMap<Entity, FaceTextureDebug> = HashMap::new();
    if tool.active && tool.tool == EditTool::SelectFace {
        for node in selection.iter() {
            collect_own_face_ids(
                node.entity,
                node.faces.as_ref(),
                &cursor.children,
                &cursor.scene,
                &cursor.faces,
                &mut desired,
            );
        }
    }
    // Despawn cursors whose face left the set or whose placement changed under
    // them (they are respawned below with the new one), keep the rest.
    for (overlay, child_of, drawn) in overlays.iter() {
        let current = desired
            .get(&child_of.parent())
            .map(|FaceTextureDebug(face)| texture_face_uv_transform(face));
        match current {
            Some(uv) if uv == drawn.uv => {
                desired.remove(&child_of.parent());
            }
            Some(_changed) => {
                cursor.commands.entity(overlay).despawn();
            }
            None => {
                cursor.commands.entity(overlay).despawn();
            }
        }
    }
    // Spawn the missing cursors: the face's mesh, the grid material carrying the
    // face's own UV transform, pulled in front of the face by a depth bias.
    for (face, FaceTextureDebug(texture_face)) in desired {
        let Ok((mesh, _marker, _debug, skin)) = cursor.faces.get(face) else {
            continue;
        };
        let uv_transform = texture_face_uv_transform(&texture_face);
        // An inert `FaceMaterial` (bit-identical to the bare `StandardMaterial`) so
        // `SlFaceExt`'s `specialize` keeps this translucent grid cursor's coverage out
        // of the glow mask — an editor overlay must not bloom under the glow pass.
        let material = cursor.materials.add(inert_face_material(StandardMaterial {
            base_color: Color::WHITE,
            base_color_texture: Some(cursor.assets.grid.clone()),
            unlit: true,
            alpha_mode: AlphaMode::Blend,
            // The grid follows the face's texture placement (repeats / offset /
            // rotation), so its lines fall on each repeat's boundary.
            uv_transform,
            // The face is single-sided; the cursor shows on either side so it is
            // visible however the face is wound.
            cull_mode: None,
            double_sided: true,
            depth_bias: FACE_CURSOR_DEPTH_BIAS,
            ..Default::default()
        }));
        let mut overlay = cursor.commands.spawn((
            Mesh3d(mesh.0.clone()),
            MeshMaterial3d(material),
            NotShadowCaster,
            FaceCursorOverlay { uv: uv_transform },
            EditorOverlay,
            ChildOf(face),
            OUTLINE_VISIBILITY,
        ));
        // A rigged face's cursor shares its **mesh**, which carries the skin
        // attributes — so Bevy specializes it into the skinned pipeline and would
        // then hand this entity a model-only bind group, a wgpu validation error
        // the viewer quits on. It needs the skin, and the pose that goes with it
        // ([`SkinPoseTwin`]); the cursor is coplanar with the face, so skinning it
        // identically is also exactly where it belongs.
        if let Some(skin) = skin {
            overlay.insert((skin.clone(), SkinPoseTwin { source: face }));
        }
    }
}

/// Collect the object's **own** face entities (not its linkset children's) whose
/// Linden index is in `wanted` — or all of them when `wanted` is `None` (the
/// whole object) — into `desired`, each with its decoded texture placement. The
/// walk stops at any descendant carrying its own [`SceneObject`], so a
/// face-selected prim never cursors a sibling prim's faces.
fn collect_own_face_ids(
    root: Entity,
    wanted: Option<&HashSet<PrimFaceId>>,
    children: &Query<&Children>,
    scene: &Query<(), With<SceneObject>>,
    cursor_faces: &CursorFaceQuery,
    desired: &mut HashMap<Entity, FaceTextureDebug>,
) {
    let mut stack = vec![root];
    while let Some(entity) = stack.pop() {
        // Do not descend into a linkset child object.
        if entity != root && scene.contains(entity) {
            continue;
        }
        if let Ok((_mesh, marker, debug, _skin)) = cursor_faces.get(entity)
            && wanted.is_none_or(|set| set.contains(&marker.face_id))
        {
            desired.insert(entity, *debug);
        }
        if let Ok(list) = children.get(entity) {
            for child in list.iter() {
                stack.push(child);
            }
        }
    }
}

/// Promote every selected linked part to its linkset **root** — whole-linkset
/// mode's invariant, the reference's `promoteSelectionToRoot`, run when
/// *Edit Linked Parts* is switched off. Each node is resolved to its root
/// (via [`ObjectState::linkset_root_of`]); duplicates collapse (two parts of
/// one linkset become the single root); and selection order — hence the
/// primary = last — is preserved, the last-selected part's root becoming the
/// primary root. A root the viewer cannot resolve is kept as-is. Returns
/// whether anything changed.
///
/// A promoted node drops its part's `ObjectProperties`; the wire diff
/// (`sync_selection_wire`) then selects the root and re-requests them.
///
/// Public because the child→root jump needs a *populated* [`ObjectState`] — a
/// real linkset in a real world — which only the viewer's fixture world can
/// stand up ([[viewer-edit-selection-interaction-tests]]); the unit test below
/// can reach no further than the all-roots no-op.
pub fn promote_selection_to_roots(selection: &mut SelectionSet, objects: &ObjectState) -> bool {
    let mut promoted: Vec<SelectedNode> = Vec::new();
    for node in selection.nodes() {
        let root_scoped = objects.linkset_root_of(&node.scoped).unwrap_or(node.scoped);
        let promoted_node = if root_scoped == node.scoped {
            // Already a root (or unresolvable): keep it, properties intact.
            node.clone()
        } else if let (Some(full), Some(entity)) = (
            objects.full_key(&root_scoped),
            objects.entity_by_scoped(&root_scoped),
        ) {
            SelectedNode {
                scoped: root_scoped,
                full,
                entity,
                properties: None,
                // Promoting to the whole linkset drops any per-face selection.
                faces: None,
                last_face: crate::world_api::FIRST_FACE,
            }
        } else {
            // Root known but not resolvable to a scene entity: leave as-is.
            node.clone()
        };
        // Dedupe with move-to-end, so the last-selected part's root wins the
        // primary slot (mirrors `insert`'s promote-on-reselect).
        if let Some(pos) = promoted
            .iter()
            .position(|existing| existing.scoped == promoted_node.scoped)
        {
            let existing = promoted.remove(pos);
            promoted.push(existing);
        } else {
            promoted.push(promoted_node);
        }
    }
    let changed = promoted.len() != selection.nodes().len()
        || promoted
            .iter()
            .zip(selection.nodes())
            .any(|(new, old)| new.scoped != old.scoped);
    if changed {
        selection.replace_nodes(promoted);
    }
    changed
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::expect_used,
        clippy::panic,
        reason = "a failed expectation is the intended failure signal in a unit test"
    )]

    use super::{HighlightAssets, SelectionSet, WireSelection, promote_selection_to_roots};
    use crate::face_material::FaceMaterial;
    use crate::objects::ObjectCategory;
    use bevy::app::{App, TaskPoolPlugin};
    use bevy::asset::{AssetApp as _, AssetPlugin};
    use bevy::math::Vec3;
    use bevy::prelude::Entity;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{CircuitId, ObjectKey, RegionLocalObjectId, ScopedObjectId, Uuid};

    /// The Second Life scale on the fixture object's geometry holder — big enough
    /// that a lift taken in the mesh's own units would be visibly wrong, and not a
    /// round power of two so a dropped factor cannot pass by luck.
    const HOLDER_SCALE: Vec3 = Vec3::new(6.0, 6.0, 6.0);

    /// How far the fixture camera stands from the face, in metres. The silhouette
    /// ribbon's width is a fraction of this, so it is far enough that the ribbon
    /// is not a rounding error and near enough that it stays a rim.
    const CAMERA_DISTANCE: f32 = 5.0;

    /// A scoped id for tests.
    fn scoped(id: u32) -> ScopedObjectId {
        ScopedObjectId {
            circuit: CircuitId::new(1),
            id: RegionLocalObjectId(id),
        }
    }

    /// A full key for tests.
    fn full(id: u128) -> ObjectKey {
        ObjectKey::from(Uuid::from_u128(id))
    }

    /// A click on an avatar's body selects the avatar's object while
    /// `AllowSelectAvatar` is on, and nothing while it is off (the reference's
    /// "can't select avatars").
    #[test]
    fn a_click_on_an_avatar_selects_it_only_while_allowed() {
        use bevy::camera::primitives::Aabb;
        use bevy::ecs::system::RunSystemOnce as _;
        use bevy::prelude::*;
        use sl_client_bevy::{AgentKey, pcode};
        use std::collections::HashSet;

        use crate::edit_avatar::tests::{scoped as avatar_scoped, tracked};
        use crate::objects::SceneObject;
        use crate::world_api::avatar_pose_override::SETTING_ALLOW_SELECT_AVATAR;
        use crate::world_api::{AvatarPickTarget, EditToolState, ObjectState};

        /// The avatar's key.
        const AVATAR: u128 = 0xA1;

        let pick = |allowed: bool| {
            let mut app = App::new();
            app.add_plugins((TaskPoolPlugin::default(), AssetPlugin::default()));
            app.init_asset::<Mesh>();
            let mut settings = sl_viewer_settings::ViewerSettings::declared_for_test(&[
                crate::edit_avatar::register_settings,
            ]);
            settings.set(
                sl_settings::Scope::Global,
                SETTING_ALLOW_SELECT_AVATAR,
                sl_settings::SettingValue::Bool(allowed),
            );
            app.insert_resource(settings)
                .init_resource::<EditToolState>();
            let node = app
                .world_mut()
                .spawn((
                    SceneObject {
                        scoped_id: avatar_scoped(AVATAR),
                        category: ObjectCategory::Avatar,
                    },
                    Transform::IDENTITY,
                ))
                .id();
            let mut objects = ObjectState::default();
            let _previous =
                objects.insert_tracked(avatar_scoped(AVATAR), tracked(AVATAR, node, pcode::AVATAR));
            app.insert_resource(objects);
            // A piece of the avatar's body, in the plane z = 0.
            let mesh = app
                .world_mut()
                .resource_mut::<Assets<Mesh>>()
                .add(triangle_mesh(false));
            app.world_mut().spawn((
                Mesh3d(mesh),
                AvatarPickTarget::new(AgentKey::from(Uuid::from_u128(AVATAR))),
                Transform::IDENTITY,
                GlobalTransform::IDENTITY,
                InheritedVisibility::VISIBLE,
                ViewVisibility::default(),
                Aabb::from_min_max(Vec3::ZERO, Vec3::new(1.0, 1.0, 0.01)),
            ));
            let ray = Ray3d::new(Vec3::new(0.25, 0.25, 5.0), Dir3::NEG_Z);
            let picked = app.world_mut().run_system_once(
                move |tool: Res<EditToolState>, mut targets: super::SelectTargets| {
                    super::pressed_object(ray, &tool, &mut targets, &HashSet::new())
                        .map(|(scoped, _full, entity)| (scoped, entity))
                },
            );
            (picked.ok().flatten(), node)
        };
        let (picked, node) = pick(true);
        assert_eq!(picked, Some((avatar_scoped(AVATAR), node)));
        let (picked, _node) = pick(false);
        assert_eq!(picked, None);
    }

    /// Insert / remove / primary semantics: the most recent selection is
    /// primary, re-selecting promotes, removing forgets.
    #[test]
    fn selection_set_semantics() {
        let mut set = SelectionSet::default();
        assert!(set.is_empty());
        set.insert(scoped(1), full(1), Entity::PLACEHOLDER);
        set.insert(scoped(2), full(2), Entity::PLACEHOLDER);
        assert_eq!(set.len(), 2);
        assert!(set.is_selected(scoped(1)));
        assert_eq!(set.primary().map(|node| node.scoped), Some(scoped(2)));
        // Re-selecting an existing object promotes it to primary without
        // growing the set.
        set.insert(scoped(1), full(1), Entity::PLACEHOLDER);
        assert_eq!(set.len(), 2);
        assert_eq!(set.primary().map(|node| node.scoped), Some(scoped(1)));
        set.remove(scoped(1));
        assert!(!set.is_selected(scoped(1)));
        assert_eq!(set.len(), 1);
        set.clear();
        assert!(set.is_empty());
    }

    /// The wire diff bookkeeping starts empty.
    #[test]
    fn wire_selection_starts_empty() {
        let wire = WireSelection::default();
        assert!(wire.synced.is_empty());
    }

    /// Promoting a selection of already-root (or untracked) objects is a no-op:
    /// nothing to jump, so the set and its primary are unchanged. (The
    /// child→root jump needs a populated `ObjectState` and is exercised live.)
    #[test]
    fn promote_to_roots_is_a_noop_when_all_roots() {
        let objects = crate::world_api::ObjectState::default();
        let mut set = SelectionSet::default();
        set.insert(scoped(1), full(1), Entity::PLACEHOLDER);
        set.insert(scoped(2), full(2), Entity::PLACEHOLDER);
        assert!(
            !promote_selection_to_roots(&mut set, &objects),
            "no linked parts to promote"
        );
        assert_eq!(set.len(), 2);
        assert_eq!(set.primary().map(|node| node.scoped), Some(scoped(2)));
    }

    /// `HighlightAssets::from_world` builds the selection-outline materials from
    /// `Assets<FaceMaterial>`, so that asset MUST be registered before this
    /// resource is initialised. This guards the plugin-ordering regression where
    /// `EditSelectionPlugin` (which `init_resource`s `HighlightAssets` at build
    /// time) ran *before* `SlFaceMaterialPlugin`, panicking at every startup — the
    /// editor overlays were switched from `StandardMaterial` to `FaceMaterial` for
    /// the glow pass, so they no longer piggy-back on Bevy's always-present
    /// `Assets<StandardMaterial>`. See the plugin ordering in `lib.rs`.
    #[test]
    fn highlight_assets_build_from_face_material_asset() {
        let mut app = App::new();
        app.add_plugins((TaskPoolPlugin::default(), AssetPlugin::default()));
        // Register `Assets<FaceMaterial>` first (as `SlFaceMaterialPlugin` does),
        // then build the resource — it must not panic.
        app.init_asset::<FaceMaterial>();
        app.init_resource::<HighlightAssets>();
        assert!(
            app.world().get_resource::<HighlightAssets>().is_some(),
            "HighlightAssets should build once Assets<FaceMaterial> is registered"
        );
    }

    /// The fixture face geometry: a single triangle, with the skin attributes when
    /// the face is rigged — the wireframe derivation walks the real geometry.
    fn triangle_mesh(skinned: bool) -> bevy::mesh::Mesh {
        use bevy::asset::RenderAssetUsages;
        use bevy::mesh::{Indices, Mesh, PrimitiveTopology, VertexAttributeValues};

        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        );
        mesh.insert_attribute(
            Mesh::ATTRIBUTE_POSITION,
            vec![[0.0_f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0_f32, 0.0, 1.0]; 3]);
        if skinned {
            mesh.insert_attribute(
                Mesh::ATTRIBUTE_JOINT_INDEX,
                VertexAttributeValues::Uint16x4(vec![[0_u16; 4]; 3]),
            );
            mesh.insert_attribute(
                Mesh::ATTRIBUTE_JOINT_WEIGHT,
                vec![[1.0_f32, 0.0, 0.0, 0.0]; 3],
            );
        }
        mesh.insert_indices(Indices::U32(vec![0, 1, 2]));
        mesh
    }

    /// A world holding one object with a single face, and the assets both
    /// highlight reconcilers need: the app, the object's root, and its face.
    /// `skinned` gives the face the skin (and skin vertex attributes) a rigged one
    /// carries; `category` is the object's render kind, which decides between the
    /// silhouette ribbon and the wireframe for an unrigged face.
    ///
    /// The face hangs under a geometry holder carrying the object's Second Life
    /// scale, as the object builder spawns it — the shape the outline's lift reads
    /// to keep itself a world distance.
    fn face_app(skinned: bool, category: ObjectCategory) -> (App, Entity, Entity) {
        use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
        use bevy::prelude::*;
        use sl_client_bevy::PrimFaceId;

        use crate::objects::{PrimFaceEntity, SceneObject};
        use crate::world_api::EditToolState;

        let mut app = App::new();
        app.add_plugins((
            TaskPoolPlugin::default(),
            AssetPlugin::default(),
            // The silhouette derivation reads the face's `GlobalTransform` (for
            // the camera in its own space) and the camera's, so the fixture has
            // to propagate transforms like the viewer does.
            bevy::transform::TransformPlugin,
        ));
        app.init_asset::<FaceMaterial>();
        app.init_asset::<Mesh>();
        app.init_asset::<SkinnedMeshInverseBindposes>();
        app.init_resource::<HighlightAssets>();
        app.insert_resource(EditToolState {
            active: true,
            ..EditToolState::default()
        });
        app.world_mut().spawn((
            crate::world_api::ViewerCamera,
            Transform::from_xyz(0.0, 0.0, CAMERA_DISTANCE),
            GlobalTransform::from_xyz(0.0, 0.0, CAMERA_DISTANCE),
            Projection::Perspective(bevy::camera::PerspectiveProjection {
                fov: crate::viewer_camera::DEFAULT_FIELD_OF_VIEW,
                ..bevy::camera::PerspectiveProjection::default()
            }),
        ));

        let mesh = app
            .world_mut()
            .resource_mut::<Assets<Mesh>>()
            .add(triangle_mesh(skinned));

        let root = app
            .world_mut()
            .spawn((
                SceneObject {
                    scoped_id: scoped(1),
                    category,
                },
                Transform::IDENTITY,
            ))
            .id();
        let holder = app
            .world_mut()
            .spawn((Transform::from_scale(HOLDER_SCALE), ChildOf(root)))
            .id();
        let mut face = app.world_mut().spawn((
            Mesh3d(mesh),
            PrimFaceEntity {
                face_id: PrimFaceId::new(0),
            },
            ChildOf(holder),
        ));
        if skinned {
            let bindposes = face.world_scope(|world| {
                world
                    .resource_mut::<Assets<SkinnedMeshInverseBindposes>>()
                    .add(SkinnedMeshInverseBindposes::from(vec![Mat4::IDENTITY]))
            });
            let joint = face.world_scope(|world| world.spawn(Transform::default()).id());
            face.insert(SkinnedMesh {
                inverse_bindposes: bindposes,
                joints: vec![joint],
            });
        }
        let face = face.id();
        (app, root, face)
    }

    /// [`face_app`] with the object **selected** and the selection reconciler
    /// running: the app and the face.
    ///
    /// Two frames, because the silhouette derivation reads a `GlobalTransform`
    /// that `TransformPlugin` computes in `PostUpdate`: the first frame spawns the
    /// overlay against an identity transform, the second derives its ribbon
    /// against the propagated one — the viewer's own steady state, where the
    /// transform was propagated by the previous frame.
    fn selected_face_app(skinned: bool, category: ObjectCategory) -> (App, Entity) {
        let (mut app, root, face) = face_app(skinned, category);
        app.add_systems(
            bevy::app::Update,
            (
                super::apply_selection_highlight,
                super::update_selection_silhouettes,
            ),
        );
        let mut selection = SelectionSet::default();
        selection.insert(scoped(1), full(1), root);
        app.insert_resource(selection);
        app.update();
        app.update();
        (app, face)
    }

    /// The **drag-drop hover** outline draws the same overlay as the selection's,
    /// off its own state: publishing a hover target outlines that object's faces.
    /// It shares one spawn path with the selection outline and had no coverage of
    /// its own, which is how it kept the crash-on-a-rigged-face the selection
    /// outline was given a mitigation for in 2026-08-05.
    #[test]
    fn a_drag_hover_target_outlines_the_object() {
        use bevy::prelude::*;

        use crate::intents::{DragHover, DragHoverHighlight};

        let (mut app, root, face) = face_app(false, ObjectCategory::Prim);
        app.add_systems(bevy::app::Update, super::apply_drag_hover_highlight);
        app.insert_resource(DragHoverHighlight {
            hover: Some(DragHover {
                root,
                foreign: false,
            }),
        });
        app.update();
        let overlay = app
            .world_mut()
            .query_filtered::<&ChildOf, With<super::DragHoverOverlay>>()
            .iter(app.world())
            .any(|child_of| child_of.parent() == face);
        assert!(
            overlay,
            "a published drop target outlines the face of the object it names"
        );

        // Dropping the target takes the outline with it.
        app.world_mut().resource_mut::<DragHoverHighlight>().hover = None;
        app.update();
        assert_eq!(
            app.world_mut()
                .query_filtered::<Entity, With<super::DragHoverOverlay>>()
                .iter(app.world())
                .count(),
            0,
            "the outline goes when the drag leaves the object"
        );
    }

    /// **A simulator's highlight is drawn with the Build window closed**, in the
    /// tentative colour, and goes when it is dropped — About Land's Show is
    /// pressed with no build tool up, and the reference draws its highlighted
    /// objects whatever the tool.
    #[test]
    fn a_highlight_is_drawn_outside_build_mode() {
        use bevy::prelude::*;

        use super::HighlightKind;
        use crate::world_api::EditToolState;

        let (mut app, root, face) = face_app(false, ObjectCategory::Prim);
        app.insert_resource(EditToolState::default());
        app.add_systems(bevy::app::Update, super::apply_selection_highlight);
        let mut selection = SelectionSet::default();
        selection.highlight(scoped(1), root);
        app.insert_resource(selection);
        app.update();
        let kinds: Vec<HighlightKind> = app
            .world_mut()
            .query::<(&ChildOf, &super::SelectionHighlightOverlay)>()
            .iter(app.world())
            .filter(|(child_of, _overlay)| child_of.parent() == face)
            .map(|(_child_of, overlay)| overlay.kind)
            .collect();
        assert_eq!(kinds, vec![HighlightKind::Pending]);

        app.world_mut()
            .resource_mut::<SelectionSet>()
            .unhighlight_all();
        app.update();
        assert_eq!(
            app.world_mut()
                .query_filtered::<Entity, With<super::SelectionHighlightOverlay>>()
                .iter(app.world())
                .count(),
            0,
            "the outline stayed after the highlight was dropped"
        );
    }

    /// The split is by **object kind**, not by rigging: the reference sends every
    /// object whose volume `isMesh()` to `renderMeshSelection_f`, so an ordinary
    /// (unrigged) uploaded mesh is wireframed exactly like an animesh — no skin
    /// and no pose twin, since there is no pose to follow.
    ///
    /// Its lift is a world distance, so the geometry holder's Second Life scale
    /// divides the offset the wireframe carries in its own normalized units: a
    /// six-metre object lifted by the local extent would stand a hand's width off
    /// its own surface.
    #[test]
    fn an_unrigged_mesh_object_wears_the_wireframe() {
        use bevy::mesh::skinning::SkinnedMesh;
        use bevy::mesh::{Mesh, PrimitiveTopology, VertexAttributeValues};
        use bevy::prelude::*;

        use crate::world_api::SkinPoseTwin;

        let (mut app, face) = selected_face_app(false, ObjectCategory::Mesh);
        let overlay = app
            .world_mut()
            .query::<(Entity, &ChildOf)>()
            .iter(app.world())
            .find(|(_entity, child_of)| child_of.parent() == face)
            .map(|(entity, _child_of)| entity)
            .expect("the selected mesh face gets a highlight overlay");
        let world = app.world();
        let handle = world
            .get::<Mesh3d>(overlay)
            .expect("the overlay draws a mesh");
        let asset = world
            .resource::<Assets<Mesh>>()
            .get(&handle.0)
            .expect("its mesh is loaded");
        assert_eq!(
            asset.primitive_topology(),
            PrimitiveTopology::LineList,
            "the reference wireframes every mesh object, rigged or not"
        );
        assert!(
            world.get::<SkinnedMesh>(overlay).is_none()
                && world.get::<SkinPoseTwin>(overlay).is_none(),
            "an unrigged wireframe has no pose to follow"
        );
        assert_eq!(
            world.get::<Transform>(overlay).map(Transform::to_matrix),
            Some(Transform::IDENTITY.to_matrix()),
            "the wireframe hugs the face; its lift lives in the geometry"
        );

        // The holder's scale reaches the lift: with the object six metres to a
        // side, the same offset in world metres is six times smaller in the mesh's
        // own units than it would be at unit scale.
        let Some(VertexAttributeValues::Float32x3(lifted)) =
            asset.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("the wireframe carries positions");
        };
        let source = world
            .resource::<Assets<Mesh>>()
            .get(&world.get::<Mesh3d>(face).expect("the face draws a mesh").0)
            .expect("the face's mesh is loaded");
        let unscaled = crate::selection_wireframe::wireframe_mesh(source, Vec3::ONE)
            .expect("the fixture mesh is an indexed triangle list");
        let Some(VertexAttributeValues::Float32x3(unscaled)) =
            unscaled.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("the unscaled wireframe carries positions");
        };
        let lift_of = |positions: &[[f32; 3]]| {
            positions
                .first()
                .and_then(|position| position.get(2).copied())
                .expect("a three-component position")
        };
        assert!(
            lift_of(lifted) < lift_of(unscaled),
            "the holder's {HOLDER_SCALE:?} must shrink the local lift, got {} against {}",
            lift_of(lifted),
            lift_of(unscaled)
        );
    }

    /// A worn **rigged attachment** is outlined too, even though none of its
    /// faces are in the subtree the walk covers: a skinned submesh hangs off its
    /// wearer's body root, not its own object entity, so the hierarchy walk
    /// reaches nothing. It is found by the [`WornPickTarget`] identity it carries
    /// for exactly this reason (the GPU pick routes a click on a worn mesh the
    /// same way), and wears the posed wireframe like any other rigged face.
    ///
    /// This is what "selecting my shoes highlights nothing" was.
    #[test]
    fn a_worn_rigged_attachment_is_outlined_through_its_wearer() {
        use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
        use bevy::mesh::{Mesh, PrimitiveTopology};
        use bevy::prelude::*;
        use sl_client_bevy::PrimFaceId;

        use crate::objects::{PrimFaceEntity, SceneObject, WornPickTarget};
        use crate::world_api::{EditToolState, SkinPoseTwin};

        let mut app = App::new();
        app.add_plugins((TaskPoolPlugin::default(), AssetPlugin::default()));
        app.init_asset::<FaceMaterial>();
        app.init_asset::<Mesh>();
        app.init_asset::<SkinnedMeshInverseBindposes>();
        app.init_resource::<HighlightAssets>();
        app.insert_resource(EditToolState {
            active: true,
            ..EditToolState::default()
        });
        app.add_systems(bevy::app::Update, super::apply_selection_highlight);

        // The attachment's own object entity: a mesh object with a geometry holder
        // and **no** faces under it, which is what a rigged attachment looks like.
        let root = app
            .world_mut()
            .spawn((
                SceneObject {
                    scoped_id: scoped(1),
                    category: ObjectCategory::Mesh,
                },
                Transform::IDENTITY,
            ))
            .id();
        app.world_mut()
            .spawn((Transform::from_scale(HOLDER_SCALE), ChildOf(root)));

        // Its drawn geometry, parented under the wearer instead.
        let mesh = app
            .world_mut()
            .resource_mut::<Assets<Mesh>>()
            .add(triangle_mesh(true));
        let bindposes = app
            .world_mut()
            .resource_mut::<Assets<SkinnedMeshInverseBindposes>>()
            .add(SkinnedMeshInverseBindposes::from(vec![Mat4::IDENTITY]));
        let wearer = app.world_mut().spawn(Transform::default()).id();
        let joint = app.world_mut().spawn(Transform::default()).id();
        let worn = app
            .world_mut()
            .spawn((
                Mesh3d(mesh),
                PrimFaceEntity {
                    face_id: PrimFaceId::new(0),
                },
                SkinnedMesh {
                    inverse_bindposes: bindposes,
                    joints: vec![joint],
                },
                WornPickTarget { scoped: scoped(1) },
                ChildOf(wearer),
            ))
            .id();

        let mut selection = SelectionSet::default();
        selection.insert(scoped(1), full(1), root);
        app.insert_resource(selection);
        app.update();

        let overlay = app
            .world_mut()
            .query::<(Entity, &ChildOf)>()
            .iter(app.world())
            .find(|(_entity, child_of)| child_of.parent() == worn)
            .map(|(entity, _child_of)| entity)
            .expect("selecting the attachment outlines the submesh its wearer carries");
        let world = app.world();
        let handle = world
            .get::<Mesh3d>(overlay)
            .expect("the overlay draws a mesh");
        assert_eq!(
            world
                .resource::<Assets<Mesh>>()
                .get(&handle.0)
                .expect("its mesh is loaded")
                .primitive_topology(),
            PrimitiveTopology::LineList,
            "a worn rigged submesh wears the wireframe like any other rigged face"
        );
        assert_eq!(
            world.get::<SkinPoseTwin>(overlay),
            Some(&SkinPoseTwin { source: worn }),
            "and follows the submesh's own GPU palette binding"
        );
    }

    /// A prim face wears the **silhouette ribbon** instead — prims, sculpts,
    /// trees and grass are what the reference leaves on the silhouette path — and
    /// the overlay adds no transform of its own, because the ribbon is built in
    /// the face's own space.
    ///
    /// It also pins the shape of the ribbon the outline used to be: an
    /// inverted-hull shell scaled 3.5 % about the entity origin, which on a
    /// thin-walled prim moved one surface further out than the next one stood and
    /// painted the whole prim white
    /// (`viewer-outline-swallows-thin-hollow-prim`). Every ribbon vertex here
    /// lies on the fixture triangle's own plane offset along its `+Z` normal, and
    /// none of them is displaced sideways at all — which is the property that
    /// makes that failure impossible rather than merely unlikely.
    #[test]
    fn an_unrigged_face_wears_the_silhouette_ribbon() {
        use bevy::mesh::{Mesh, PrimitiveTopology, VertexAttributeValues};
        use bevy::prelude::*;

        let (mut app, face) = selected_face_app(false, ObjectCategory::Prim);
        let overlay = app
            .world_mut()
            .query::<(Entity, &ChildOf)>()
            .iter(app.world())
            .find(|(_entity, child_of)| child_of.parent() == face)
            .map(|(entity, _child_of)| entity)
            .expect("the selected face gets a highlight overlay");
        let world = app.world();
        assert_eq!(
            world.get::<Transform>(overlay).map(Transform::to_matrix),
            Some(Transform::IDENTITY.to_matrix()),
            "the ribbon is built in the face's own space, so the overlay adds no \
             transform — the entity-scale inflate is what this replaces"
        );
        assert!(
            world
                .get::<bevy::mesh::skinning::SkinnedMesh>(overlay)
                .is_none(),
            "an unrigged outline carries no skin"
        );
        let handle = world
            .get::<Mesh3d>(overlay)
            .expect("the derivation gave the overlay its ribbon");
        let asset = world
            .resource::<Assets<Mesh>>()
            .get(&handle.0)
            .expect("its mesh is loaded");
        assert_eq!(
            asset.primitive_topology(),
            PrimitiveTopology::TriangleList,
            "a silhouette edge is drawn as a quad, not a line"
        );
        let Some(VertexAttributeValues::Float32x3(positions)) =
            asset.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("the ribbon carries positions");
        };
        // The fixture face is the triangle `(0,0,0) (1,0,0) (0,1,0)` with `+Z`
        // normals: every ribbon vertex stands over one of those three corners.
        let corners = [[0.0_f32, 0.0], [1.0, 0.0], [0.0, 1.0]];
        for position in positions {
            let (Some(&x), Some(&y), Some(&z)) =
                (position.first(), position.get(1), position.get(2))
            else {
                panic!("a three-component position");
            };
            assert!(
                corners.iter().any(|corner| corner
                    .first()
                    .is_some_and(|&cx| (cx - x).abs() < 1e-6)
                    && corner.get(1).is_some_and(|&cy| (cy - y).abs() < 1e-6)),
                "the ribbon moves along the normal only, never sideways: {position:?}"
            );
            assert!(
                z > 0.0,
                "and stands off the surface it outlines, not in it: {position:?}"
            );
        }
    }

    /// A rigged face wears a **wireframe** of its posed geometry instead: the
    /// shell is impossible on a skinned draw (the entity scale is ignored, and a
    /// shell without the skin is the wgpu validation error that quits the
    /// viewer), and a wireframe is what the reference draws for a mesh object.
    /// The overlay carries the skin *and* the pose marker, which is what makes it
    /// land on the same posed vertices as the face.
    #[test]
    fn a_rigged_face_wears_a_posed_wireframe() {
        use bevy::mesh::skinning::SkinnedMesh;
        use bevy::mesh::{Mesh, PrimitiveTopology};
        use bevy::prelude::*;

        use crate::world_api::SkinPoseTwin;

        let (mut app, face) = selected_face_app(true, ObjectCategory::Mesh);
        let overlay = app
            .world_mut()
            .query::<(Entity, &ChildOf)>()
            .iter(app.world())
            .find(|(_entity, child_of)| child_of.parent() == face)
            .map(|(entity, _child_of)| entity)
            .expect("the selected rigged face gets a highlight overlay");
        let world = app.world();
        let mesh = world
            .get::<Mesh3d>(overlay)
            .expect("the overlay draws a mesh");
        let asset = world
            .resource::<Assets<Mesh>>()
            .get(&mesh.0)
            .expect("its mesh is loaded");
        assert_eq!(
            asset.primitive_topology(),
            PrimitiveTopology::LineList,
            "a rigged face is outlined by a wireframe, not a hull"
        );
        assert!(
            asset.contains_attribute(Mesh::ATTRIBUTE_JOINT_INDEX),
            "the wireframe skins with the face it outlines"
        );
        assert!(
            world.get::<SkinnedMesh>(overlay).is_some(),
            "without the skin the shared skinned pipeline gets a model-only bind group"
        );
        assert_eq!(
            world.get::<SkinPoseTwin>(overlay),
            Some(&SkinPoseTwin { source: face }),
            "the overlay is posed from the face's own GPU palette binding"
        );
    }
}
