//! What the build tool has selected and how it is editing it.
//!
//! The selection set, the active tool, the material / PBR channel the texture
//! tab is showing and the grid the handles snap to. `sl-viewer-edit` drives
//! all of it; the world layer reads it to draw the highlight, the beam and the
//! handles, and the menus read it to grey their entries.

use std::collections::HashSet;

use bevy::prelude::*;
use sl_client_bevy::{ObjectKey, ObjectProperties, PrimFaceId, ScopedObjectId, Uuid};

/// The Linden face a whole-object selection counts as last-touched — the
/// reference's `LLSelectNode::selectAllTEs` resetting `mLastTESelected` to `0`.
pub const FIRST_FACE: PrimFaceId = PrimFaceId::new(0);

/// One selected object in the [`SelectionSet`].
#[derive(Debug, Clone)]
pub struct SelectedNode {
    /// The object's region-scoped id — what the select / deselect / update
    /// commands address.
    pub scoped: ScopedObjectId,
    /// The object's grid-wide key — what the `ObjectProperties` reply is
    /// matched back by.
    pub full: ObjectKey,
    /// The object's scene entity (the linkset root when whole-linkset
    /// selection put it here).
    pub entity: Entity,
    /// The extended properties the simulator returned for the selection —
    /// permission masks, owner, creator, names — or `None` until the
    /// `ObjectProperties` reply lands.
    pub properties: Option<Box<ObjectProperties>>,
    /// The **selected faces** of this object, for the Select Face tool
    /// ([`EditTool::SelectFace`]) and the Texture tab that edits them: `None`
    /// means the whole object (every face) — the default for an ordinary
    /// object selection — and `Some(set)` means exactly those Linden face
    /// indices (the reference's per-`LLSelectNode` texture-entry flags).
    pub faces: Option<HashSet<PrimFaceId>>,
    /// The **last face this node's selection touched** — the reference's
    /// `LLSelectNode::mLastTESelected`, set by every per-face select *and*
    /// deselect and reset to face `0` whenever the whole object is selected.
    ///
    /// It is the anchor the Texture tab's planar align measures from
    /// (`LLSelectedTE::getFace`, via `getLastSelectedTE`), which is why a
    /// deselect moves it too: the reference only asks whether the face it names
    /// is *still* selected, and falls back to the first face of the selection
    /// walk when it is not.
    pub last_face: PrimFaceId,
}

impl SelectedNode {
    /// This node's region-scoped id — what the link / unlink commands address.
    #[must_use]
    pub const fn scoped(&self) -> ScopedObjectId {
        self.scoped
    }

    /// The extended properties the simulator returned for this node, or `None`
    /// until its `ObjectProperties` reply lands.
    #[must_use]
    pub fn properties(&self) -> Option<&ObjectProperties> {
        self.properties.as_deref()
    }
}

/// The maintained selection set — the shared state the edit floater, the
/// numeric fields, the transform gizmos, and the future linking / per-aspect
/// editors all read. See the [module documentation](self).
#[derive(Resource, Debug, Default)]
pub struct SelectionSet {
    /// The selected objects, in selection order; the **primary** is the last.
    selected: Vec<SelectedNode>,
    /// The objects a live rubber-band drag currently sweeps (tentative,
    /// highlight-only until the drag commits).
    rect_pending: Vec<(ScopedObjectId, Entity)>,
    /// The linkset roots the simulator asked the viewer to **highlight**
    /// (`ForceObjectSelect`, the answer to About Land's Show) — drawn, never
    /// selected, as the reference's `highlightObjectAndFamily` does.
    highlighted: Vec<(ScopedObjectId, Entity)>,
}

impl SelectionSet {
    /// Whether `scoped` is in the selection.
    #[must_use]
    pub fn is_selected(&self, scoped: ScopedObjectId) -> bool {
        self.selected.iter().any(|node| node.scoped == scoped)
    }

    /// Add an object to the selection (a no-op if already present), making it
    /// the primary.
    pub fn insert(&mut self, scoped: ScopedObjectId, full: ObjectKey, entity: Entity) {
        if let Some(index) = self.selected.iter().position(|node| node.scoped == scoped) {
            // Re-selecting an already-selected object promotes it to primary.
            let node = self.selected.remove(index);
            self.selected.push(node);
            return;
        }
        self.selected.push(SelectedNode {
            scoped,
            full,
            entity,
            properties: None,
            faces: None,
            last_face: FIRST_FACE,
        });
    }

    /// The Select Face tool's **plain click**: replace the whole selection with
    /// exactly this one object and its one face (the reference's
    /// `deselectAll()` + `selectObjectOnly(obj, face)`).
    pub fn select_only_face(
        &mut self,
        scoped: ScopedObjectId,
        full: ObjectKey,
        entity: Entity,
        face: PrimFaceId,
    ) {
        let mut faces = HashSet::new();
        faces.insert(face);
        // Keep the object's existing node (its `ObjectProperties` intact) when it
        // was already selected — only its face set changes — so re-picking a face
        // on the same object does not blank the floater (see [`select_only`]).
        if let Some(index) = self.selected.iter().position(|node| node.scoped == scoped) {
            let mut node = self.selected.remove(index);
            node.faces = Some(faces);
            node.last_face = face;
            self.selected.clear();
            self.selected.push(node);
        } else {
            self.selected.clear();
            self.selected.push(SelectedNode {
                scoped,
                full,
                entity,
                properties: None,
                faces: Some(faces),
                last_face: face,
            });
        }
    }

    /// Select exactly `scoped`, dropping every other object — the plain-click
    /// replace of the object-selection tool. Crucially, if the object was
    /// **already** selected it keeps its existing node (its `ObjectProperties`
    /// name / owner / permissions intact), so re-clicking the same object does
    /// not blank the build floater; a re-select of an already-synced object is
    /// not re-requested on the wire, so a fresh `properties: None` node would
    /// stay blank forever.
    pub fn select_only(&mut self, scoped: ScopedObjectId, full: ObjectKey, entity: Entity) {
        if let Some(index) = self.selected.iter().position(|node| node.scoped == scoped) {
            let node = self.selected.remove(index);
            self.selected.clear();
            self.selected.push(node);
        } else {
            self.selected.clear();
            self.insert(scoped, full, entity);
        }
    }

    /// The Select Face tool's **Shift-click**: extend / toggle a face in the set
    /// (the reference's `addAsIndividual` / `remove`). If the object is not
    /// selected it is added with just this face; if the object is selected but
    /// this face is not in its set the face is added; if the face is already in
    /// the set it is removed — and if that empties the set the object drops out
    /// of the selection (cleaner than the reference's known no-op-on-last bug).
    pub fn toggle_face(
        &mut self,
        scoped: ScopedObjectId,
        full: ObjectKey,
        entity: Entity,
        face: PrimFaceId,
    ) {
        if let Some(index) = self.selected.iter().position(|node| node.scoped == scoped) {
            let emptied = {
                let Some(node) = self.selected.get_mut(index) else {
                    return;
                };
                let set = node.faces.get_or_insert_with(HashSet::new);
                if !set.remove(&face) {
                    set.insert(face);
                }
                // The reference's `selectTE` moves `mLastTESelected` on a
                // deselect too; `getLastSelectedTE` then rejects it because the
                // face is no longer selected.
                node.last_face = face;
                set.is_empty()
            };
            if emptied {
                self.selected.remove(index);
            } else {
                // Promote the touched object to primary (the last-clicked object
                // is the alignment reference the Texture tab reads).
                let node = self.selected.remove(index);
                self.selected.push(node);
            }
            return;
        }
        let mut faces = HashSet::new();
        faces.insert(face);
        self.selected.push(SelectedNode {
            scoped,
            full,
            entity,
            properties: None,
            faces: Some(faces),
            last_face: face,
        });
    }

    /// The **primary** selection's selected faces: `None` for the whole object
    /// (every face), else the chosen Linden face indices. The Texture tab reads
    /// this to decide which faces an `ObjectImage` edit hits.
    #[must_use]
    pub fn primary_faces(&self) -> Option<&HashSet<PrimFaceId>> {
        self.selected.last().and_then(|node| node.faces.as_ref())
    }

    /// Remove an object from the selection (a no-op if absent).
    pub fn remove(&mut self, scoped: ScopedObjectId) {
        self.selected.retain(|node| node.scoped != scoped);
    }

    /// Remove every selected object with the persistent id `id` (a no-op if
    /// absent) — the derender path (`viewer-derender-blacklist`), which knows a
    /// full id rather than a region-scoped one, dropping an object it is about
    /// to despawn out of the selection first (the reference's `stopEditing` on
    /// a derendered edit target).
    pub fn remove_by_full_id(&mut self, id: Uuid) {
        self.selected.retain(|node| node.full.uuid() != id);
    }

    /// The selected nodes, in selection order.
    ///
    /// Paired with [`Self::replace_nodes`] for logic that has to rebuild the
    /// selection from world knowledge this layer deliberately lacks — see
    /// `edit_selection::promote_selection_to_roots`.
    #[must_use]
    pub fn nodes(&self) -> &[SelectedNode] {
        &self.selected
    }

    /// Replace the selection wholesale, keeping the last entry primary.
    pub fn replace_nodes(&mut self, nodes: Vec<SelectedNode>) {
        self.selected = nodes;
    }

    /// The tentative rubber-band sweep, for the drag that owns it.
    pub const fn rect_pending_mut(&mut self) -> &mut Vec<(ScopedObjectId, Entity)> {
        &mut self.rect_pending
    }

    /// Empty the selection (both committed and tentative).
    pub fn clear(&mut self) {
        self.selected.clear();
        self.rect_pending.clear();
    }

    /// The selected objects, in selection order.
    pub fn iter(&self) -> impl Iterator<Item = &SelectedNode> {
        self.selected.iter()
    }

    /// The **primary** selection — the most recently selected object; the one
    /// the numeric fields display and the local grid frame follows.
    #[must_use]
    pub fn primary(&self) -> Option<&SelectedNode> {
        self.selected.last()
    }

    /// How many objects are selected.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.selected.len()
    }

    /// Whether nothing is selected.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.selected.is_empty()
    }

    /// The tentative rubber-band sweep, for the highlight pass.
    #[must_use]
    pub fn rect_pending(&self) -> &[(ScopedObjectId, Entity)] {
        &self.rect_pending
    }

    /// The linkset roots the simulator asked to have highlighted, for the
    /// highlight pass and the automation probe.
    #[must_use]
    pub fn highlighted(&self) -> &[(ScopedObjectId, Entity)] {
        &self.highlighted
    }

    /// Highlight a linkset by its root (a no-op if already highlighted) — the
    /// reference's `highlightObjectAndFamily`, which ignores the "select owned
    /// only" setting and never selects.
    pub fn highlight(&mut self, root: ScopedObjectId, entity: Entity) {
        if !self.highlighted.iter().any(|(held, _entity)| *held == root) {
            self.highlighted.push((root, entity));
        }
    }

    /// Drop every highlight — the reference's `unhighlightAll`, which About
    /// Land calls before each Show, after each return and when it closes. The
    /// selection itself is untouched.
    pub fn unhighlight_all(&mut self) {
        self.highlighted.clear();
    }

    /// Drop the highlight of one object that left the scene.
    pub fn unhighlight(&mut self, scoped: ScopedObjectId) {
        self.highlighted.retain(|(held, _entity)| *held != scoped);
    }

    /// Locally echo an edited name / description onto the **primary** node's
    /// properties (the build floater's Object tab commit): an `ObjectName` /
    /// `ObjectDescription` send is not echoed back by the simulator, so the
    /// floater's own copy is the one the summary and fields re-read.
    pub fn set_primary_name_description(&mut self, name: Option<&str>, description: Option<&str>) {
        if let Some(node) = self.selected.last_mut()
            && let Some(properties) = node.properties.as_mut()
        {
            if let Some(name) = name {
                name.clone_into(&mut properties.name);
            }
            if let Some(description) = description {
                description.clone_into(&mut properties.description);
            }
        }
    }

    /// The **primary** node's mutable properties, for the build floater's
    /// local echo of a permission / group edit (the simulator does not echo
    /// an `ObjectPermissions` / `ObjectGroup` back; the floater re-requests
    /// the properties to confirm).
    pub fn primary_properties_mut(&mut self) -> Option<&mut ObjectProperties> {
        self.selected
            .last_mut()
            .and_then(|node| node.properties.as_deref_mut())
    }

    /// Fold an `ObjectProperties` reply onto the node it belongs to (matched
    /// by grid-wide key). Returns whether a node took it.
    pub fn apply_properties(&mut self, properties: Box<ObjectProperties>) -> bool {
        for node in &mut self.selected {
            if node.full == properties.object_id {
                node.properties = Some(properties);
                return true;
            }
        }
        false
    }
}

/// Which manipulator the build tool drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EditTool {
    /// The translate gizmo (axis arrows + planar handles).
    #[default]
    Move,
    /// The rotate gizmo (axis rings).
    Rotate,
    /// The scale gizmo (face + corner handles).
    Stretch,
    /// The **Select Face** tool (the reference's `LLToolFace`, its
    /// `radio select face`): no transform gizmo — a click picks a prim face into
    /// the per-face texture-entry selection the Texture tab
    /// (`edit_texture`) edits, `Shift`-click builds a multi-face set.
    SelectFace,
    /// The **Create** tool (the reference's `LLToolPlacer` / `LLToolCompCreate`):
    /// no transform gizmo — a click on a surface rezzes the base type picked in
    /// the create panel (`edit_create`) at the ray-cast build point and
    /// drops into edit on the new object.
    Create,
    /// The **Land** tool (the reference's `radio select land`, backed by
    /// `LLToolSelectLand` and `LLToolBrushLand`): no transform gizmo and no
    /// object selection at all — the pointer drags a rectangle of *ground*, or
    /// sculpts it, depending on the brush picked in the Land panel
    /// (`sl_viewer_edit::edit_land`).
    SelectLand,
}

impl EditTool {
    /// This tool's index into [`BUILD_TOOLS`] — the radio option it selects.
    #[must_use]
    pub fn radio_index(self) -> usize {
        BUILD_TOOLS
            .iter()
            .position(|&tool| tool == self)
            .unwrap_or(0)
    }

    /// Whether a click with this tool selects the object under it. The
    /// Create tool's click rezzes on it instead, and the Land tool's works on
    /// the ground.
    #[must_use]
    pub const fn selects_objects(self) -> bool {
        !matches!(self, Self::Create | Self::SelectLand)
    }
}

/// The build tool's shared state. See the [module documentation](self).
#[expect(
    clippy::struct_excessive_bools,
    reason = "the flags mirror the reference viewer's independent build-tool toggles \
              (EditLinkedParts, ScaleUniform, SnapEnabled) plus the tool's own active bit; \
              none is a state machine in disguise"
)]
#[derive(Resource, Debug)]
pub struct EditToolState {
    /// Whether the build tool is active (the floater is open): selection
    /// clicks, gizmos, and the touch-suppression all key off this.
    pub active: bool,
    /// The manipulator picked in the floater (the resting tool).
    pub tool: EditTool,
    /// A manipulator temporarily forced by a held modifier — the reference's
    /// `Ctrl` = rotate / `Ctrl+Shift` = stretch while held
    /// (`LLToolCompTranslate::handleHover`'s mask dispatch). Cleared on
    /// release; [`effective_tool`](Self::effective_tool) folds it in.
    pub held_override: Option<EditTool>,
    /// Edit linked parts: select and edit individual linkset prims instead of
    /// whole linksets (the reference's `EditLinkedParts`).
    pub edit_linked: bool,
    /// Stretch both sides: scale about the selection centre instead of
    /// holding the opposite face in place (the reference's `ScaleUniform`).
    pub stretch_both: bool,
    /// Whether grid snapping is on (the reference's `SnapEnabled`).
    pub snap: bool,
    /// The grid unit, in metres (the reference's `GridResolution`).
    pub grid_unit: f32,
    /// The grid frame the gizmos align to.
    pub frame: GridFrame,
}

impl Default for EditToolState {
    /// Reference-faithful defaults: move tool, whole-linkset selection, snap
    /// on at a half-metre grid, world frame.
    fn default() -> Self {
        Self {
            active: false,
            tool: EditTool::Move,
            held_override: None,
            edit_linked: false,
            stretch_both: false,
            snap: true,
            grid_unit: DEFAULT_GRID_UNIT,
            frame: GridFrame::World,
        }
    }
}

impl EditToolState {
    /// The manipulator actually in effect: a held modifier override
    /// (`Ctrl` = rotate, `Ctrl+Shift` = stretch), or the floater's resting
    /// tool.
    #[must_use]
    pub fn effective_tool(&self) -> EditTool {
        self.held_override.unwrap_or(self.tool)
    }
}

/// A question for the build tool's selection gesture, asked by the
/// automation layer so a build-mode click or rubber band is aimed with the
/// gesture's own resolvers (its object picker, its rectangle test) rather
/// than a stand-in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SelectionQuery {
    /// What would a left press at this point (logical pixels) start?
    Press(Vec2),
    /// What would a rubber band between these corners (logical pixels)
    /// select?
    Sweep {
        /// Where the drag starts.
        from: Vec2,
        /// Where it ends.
        to: Vec2,
    },
}

/// What a build-mode left press at a point starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressOutcome {
    /// A transform-handle drag: the rig takes the press.
    Handle,
    /// The selection of this object (the linkset root, or the prim itself
    /// with edit-linked-parts on).
    Object(ScopedObjectId),
    /// Nothing selectable: a click there deselects, a drag sweeps a band.
    EmptyWorld,
}

/// The build tool's answer to a [`SelectionQuery`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionAnswer {
    /// What the press starts.
    Press(PressOutcome),
    /// The objects the band would select, in no particular order.
    Sweep(Vec<ScopedObjectId>),
}

/// The selection-probe queue: the automation layer asks, and the build tool
/// answers in the frame it next runs (only in build mode).
pub type SelectionProbes = crate::probe_queue::ProbeQueue<SelectionQuery, SelectionAnswer>;

/// The current material mode / channel the Texture tab edits — the resolved
/// `(matmedia, material-type, pbr-type)` selection, mirrored from the three
/// selector widgets each frame so the visibility system and the channel editors
/// read one place. Mirrors the reference's `mComboMatMedia` /
/// `mRadioMaterialType` / `mRadioPbrType` current indices.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MatModeState {
    /// Which material system the tab edits.
    pub matmedia: MatMedia,
    /// The Material-mode map channel.
    pub mat_type: MatChannel,
    /// The PBR-mode channel.
    pub pbr_type: PbrChannel,
}

/// Which material system the Texture tab edits — the reference's `mComboMatMedia`
/// selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MatMedia {
    /// The legacy **Material** (Blinn-Phong) mode — a diffuse texture plus
    /// optional normal / specular maps.
    #[default]
    Material,
    /// The **PBR** (GLTF) render-material mode.
    Pbr,
    /// The **Media** (media-on-a-prim) mode — the face's media summary and its
    /// Choose / Remove / Align actions, plus the texture-entry controls a media
    /// face still wears (tint, glow, full-bright, the texture transforms).
    Media,
}

/// The Material-mode map channel a Blinn-Phong edit applies to — the
/// reference's `mRadioMaterialType` selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MatChannel {
    /// The diffuse **Texture** channel.
    #[default]
    Diffuse,
    /// The **Bumpiness** (normal-map) channel.
    Normal,
    /// The **Shininess** (specular-map) channel.
    Specular,
}

/// The active PBR texture channel a transform edits, or the whole material when
/// the render-material channel is selected — the reference's `mRadioPbrType`
/// selection, and what the PBR display path keys by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PbrChannel {
    /// The complete render material (its asset id), not a single texture.
    #[default]
    Material,
    /// The base-colour texture.
    BaseColor,
    /// The metallic-roughness texture.
    MetallicRoughness,
    /// The emissive texture.
    Emissive,
    /// The normal texture.
    Normal,
}

/// The `matmedia` combo options, in the order they appear in the strip. The one
/// place the index↔mode mapping lives, like [`BUILD_TOOLS`].
pub(crate) const MAT_MEDIA_MODES: [MatMedia; 3] =
    [MatMedia::Material, MatMedia::Pbr, MatMedia::Media];

/// The `radio_material_type` options, in the order they appear in the radio row.
pub(crate) const MATERIAL_CHANNELS: [MatChannel; 3] = [
    MatChannel::Diffuse,
    MatChannel::Normal,
    MatChannel::Specular,
];

/// The `radio_pbr_type` options, in the order they appear in the radio row.
pub(crate) const PBR_CHANNELS: [PbrChannel; 5] = [
    PbrChannel::Material,
    PbrChannel::BaseColor,
    PbrChannel::MetallicRoughness,
    PbrChannel::Emissive,
    PbrChannel::Normal,
];

impl MatMedia {
    /// This mode's index in the `matmedia` strip — the tab it selects.
    #[must_use]
    pub fn radio_index(self) -> usize {
        MAT_MEDIA_MODES
            .iter()
            .position(|&mode| mode == self)
            .unwrap_or(0)
    }

    /// The mode a strip tab index selects, defaulting to Material for an index
    /// the strip does not carry.
    #[must_use]
    pub fn from_radio_index(index: usize) -> Self {
        MAT_MEDIA_MODES.get(index).copied().unwrap_or_default()
    }
}

impl MatChannel {
    /// This channel's index in the material-type radio row.
    #[must_use]
    pub fn radio_index(self) -> usize {
        MATERIAL_CHANNELS
            .iter()
            .position(|&channel| channel == self)
            .unwrap_or(0)
    }

    /// The channel a radio index selects, defaulting to Diffuse for an index the
    /// row does not carry.
    #[must_use]
    pub fn from_radio_index(index: usize) -> Self {
        MATERIAL_CHANNELS.get(index).copied().unwrap_or_default()
    }
}

impl PbrChannel {
    /// This channel's index in the PBR-type radio row.
    #[must_use]
    pub fn radio_index(self) -> usize {
        PBR_CHANNELS
            .iter()
            .position(|&channel| channel == self)
            .unwrap_or(0)
    }

    /// The channel a radio index selects, defaulting to the whole render
    /// material for an index the row does not carry.
    #[must_use]
    pub fn from_radio_index(index: usize) -> Self {
        PBR_CHANNELS.get(index).copied().unwrap_or_default()
    }
}

impl MatModeState {
    /// Whether the Material (Blinn-Phong) mode is active.
    #[must_use]
    pub const fn is_material(self) -> bool {
        matches!(self.matmedia, MatMedia::Material)
    }

    /// Whether the PBR (GLTF) mode is active.
    #[must_use]
    pub const fn is_pbr(self) -> bool {
        matches!(self.matmedia, MatMedia::Pbr)
    }

    /// Whether the Media (media-on-a-prim) mode is active.
    #[must_use]
    pub const fn is_media(self) -> bool {
        matches!(self.matmedia, MatMedia::Media)
    }
}

/// The default grid unit, in metres — the reference's `GridResolution`.
pub const DEFAULT_GRID_UNIT: f32 = 0.5;

/// The tool-mode radio options, in the order they appear in the floater (the
/// reference's `move` / `rotate` / `stretch`). The one place the index↔tool
/// mapping lives, so `spawn_build_floater` and the two sync systems agree.
pub const BUILD_TOOLS: [EditTool; 6] = [
    EditTool::Create,
    EditTool::Move,
    EditTool::Rotate,
    EditTool::Stretch,
    EditTool::SelectFace,
    EditTool::SelectLand,
];

/// The grid frame the gizmos align to and snap in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GridFrame {
    /// The world axes (the reference's `GRID_MODE_WORLD`).
    #[default]
    World,
    /// The primary selection's own axes (`GRID_MODE_LOCAL`).
    Local,
    /// A reference object's axes (`GRID_MODE_REF_OBJECT`). Modelled now so the
    /// snapping code handles it, but only settable once the grid-options task
    /// (`viewer-build-grid-options`) ships its *Use Selection for Grid*
    /// command.
    Reference,
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{FIRST_FACE, SelectionSet};
    use bevy::prelude::Entity;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, CircuitId, InventoryKey, LindenAmount, ObjectKey, ObjectProperties, OwnerKey,
        Permissions5, PrimFaceId, RegionLocalObjectId, ScopedObjectId, Uuid,
    };

    /// The scoped id of fixture object `local`.
    fn scoped(local: u32) -> ScopedObjectId {
        ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId::new(local))
    }

    /// The full key of fixture object `local`.
    fn full(local: u32) -> ObjectKey {
        ObjectKey::from(Uuid::from_u128(u128::from(local)))
    }

    /// Select fixture object `local` the plain way (no face set).
    fn insert(set: &mut SelectionSet, local: u32) {
        set.insert(scoped(local), full(local), Entity::PLACEHOLDER);
    }

    /// The selection, as region-local ids in selection order (primary last).
    fn order(set: &SelectionSet) -> Vec<u32> {
        set.iter().map(|node| node.scoped.id.0).collect()
    }

    /// The `ObjectProperties` reply for fixture object `local`, named `name`.
    fn properties(local: u32, name: &str) -> Box<ObjectProperties> {
        let owner = AgentKey::from(Uuid::from_u128(0x0A));
        Box::new(ObjectProperties {
            object_id: full(local),
            creator_id: owner,
            owner: OwnerKey::Agent(owner),
            group: None,
            last_owner_id: Uuid::nil(),
            creation_date: 0,
            permissions: Permissions5::default(),
            ownership_cost: LindenAmount(0),
            sale_type: 0,
            sale_price: None,
            category: 0,
            inventory_serial: 0,
            item_id: InventoryKey::from(Uuid::nil()),
            folder_id: None,
            from_task_id: None,
            aggregate_perms: 0,
            aggregate_perm_textures: 0,
            aggregate_perm_textures_owner: 0,
            name: name.to_owned(),
            description: String::new(),
            touch_name: String::new(),
            sit_name: String::new(),
            texture_ids: Vec::new(),
        })
    }

    /// The primary's name, as its properties reply gave it.
    fn primary_name(set: &SelectionSet) -> Option<&str> {
        set.primary()
            .and_then(|node| node.properties())
            .map(|properties| properties.name.as_str())
    }

    /// A node's `last_face` follows the reference's `mLastTESelected`: it starts
    /// at face `0` for a whole-object selection, moves to every picked face, and
    /// moves on an **un-pick** too — the planar align that reads it is what asks
    /// whether that face is still selected, not this.
    #[test]
    fn the_last_touched_face_follows_every_pick() {
        let entity = Entity::PLACEHOLDER;
        let scoped = ScopedObjectId {
            circuit: CircuitId::new(1),
            id: RegionLocalObjectId(9),
        };
        let full = ObjectKey::from(Uuid::from_u128(9));

        // A whole-object selection anchors on face 0.
        let mut set = SelectionSet::default();
        set.insert(scoped, full, entity);
        assert_eq!(set.primary().map(|node| node.last_face), Some(FIRST_FACE));

        // A plain face click moves it to that face.
        set.select_only_face(scoped, full, entity, PrimFaceId::new(3));
        assert_eq!(
            set.primary().map(|node| node.last_face),
            Some(PrimFaceId::new(3))
        );

        // So does a shift-click that adds a face...
        set.toggle_face(scoped, full, entity, PrimFaceId::new(5));
        assert_eq!(
            set.primary().map(|node| node.last_face),
            Some(PrimFaceId::new(5))
        );
        // ... and one that takes it away again.
        set.toggle_face(scoped, full, entity, PrimFaceId::new(5));
        assert_eq!(
            set.primary().map(|node| node.last_face),
            Some(PrimFaceId::new(5))
        );
        assert_eq!(
            set.primary_faces().map(HashSet::len),
            Some(1),
            "un-picking face 5 leaves only face 3 selected"
        );
    }

    /// Selecting adds to the end, so the last selected is primary; selecting
    /// an object already in the set promotes it rather than listing it twice.
    #[test]
    fn a_reselect_promotes_rather_than_duplicates() {
        let mut set = SelectionSet::default();
        for local in [1, 2, 3] {
            insert(&mut set, local);
        }
        insert(&mut set, 1);
        assert_eq!(order(&set), vec![2, 3, 1]);
        assert_eq!(set.len(), 3);
        assert!(set.is_selected(scoped(2)) && !set.is_selected(scoped(4)));
    }

    /// A plain click replaces the selection, but an object that was already
    /// selected keeps its node — and with it the properties the simulator will
    /// not send again — so re-clicking it does not blank the floater. The face
    /// tool's plain click does the same.
    #[test]
    fn a_plain_click_on_a_selected_object_keeps_its_properties() {
        let mut set = SelectionSet::default();
        insert(&mut set, 1);
        insert(&mut set, 2);
        assert!(set.apply_properties(properties(1, "Kept")));

        set.select_only(scoped(1), full(1), Entity::PLACEHOLDER);
        assert_eq!(order(&set), vec![1]);
        assert_eq!(primary_name(&set), Some("Kept"));

        set.select_only_face(scoped(1), full(1), Entity::PLACEHOLDER, PrimFaceId::new(2));
        assert_eq!(primary_name(&set), Some("Kept"));
        assert_eq!(
            set.primary_faces().cloned(),
            Some(HashSet::from([PrimFaceId::new(2)]))
        );

        set.select_only(scoped(3), full(3), Entity::PLACEHOLDER);
        assert_eq!(order(&set), vec![3]);
        assert_eq!(primary_name(&set), None, "a new object waits for its reply");
        assert_eq!(set.primary_faces(), None, "a plain selection is every face");
    }

    /// The face tool's shift-click adds an unselected object with just that
    /// face, toggles a face on a selected one (promoting it), and drops the
    /// object once its last face is taken away.
    #[test]
    fn a_face_toggle_that_empties_an_object_drops_it() {
        let mut set = SelectionSet::default();
        set.toggle_face(scoped(1), full(1), Entity::PLACEHOLDER, PrimFaceId::new(0));
        set.toggle_face(scoped(2), full(2), Entity::PLACEHOLDER, PrimFaceId::new(4));
        set.toggle_face(scoped(1), full(1), Entity::PLACEHOLDER, PrimFaceId::new(1));
        assert_eq!(order(&set), vec![2, 1]);
        assert_eq!(
            set.primary_faces().cloned(),
            Some(HashSet::from([PrimFaceId::new(0), PrimFaceId::new(1)]))
        );

        set.toggle_face(scoped(2), full(2), Entity::PLACEHOLDER, PrimFaceId::new(4));
        assert_eq!(order(&set), vec![1]);
    }

    /// A shift-click on an object selected whole starts a face set of its
    /// own rather than toggling a face out of "every face": the whole-object
    /// selection is not a set of faces to take one from.
    #[test]
    fn a_face_toggle_on_a_whole_object_selects_just_that_face() {
        let mut set = SelectionSet::default();
        insert(&mut set, 1);
        set.toggle_face(scoped(1), full(1), Entity::PLACEHOLDER, PrimFaceId::new(3));
        assert_eq!(
            set.primary_faces().cloned(),
            Some(HashSet::from([PrimFaceId::new(3)]))
        );
    }

    /// A properties reply lands on the node with its key and nowhere else, and
    /// one for an object no longer selected is refused.
    #[test]
    fn a_properties_reply_lands_on_its_own_node() {
        let mut set = SelectionSet::default();
        insert(&mut set, 1);
        insert(&mut set, 2);
        assert!(set.apply_properties(properties(1, "First")));
        assert!(!set.apply_properties(properties(9, "Gone")));
        let names: Vec<Option<String>> = set
            .iter()
            .map(|node| node.properties().map(|properties| properties.name.clone()))
            .collect();
        assert_eq!(names, vec![Some("First".to_owned()), None]);
    }

    /// The name / description echo writes the primary's properties only, and
    /// only the fields given; before the reply there is nothing to write to.
    #[test]
    fn the_name_echo_writes_the_primary_only() {
        let mut set = SelectionSet::default();
        insert(&mut set, 1);
        set.set_primary_name_description(Some("Lost"), None);
        assert_eq!(primary_name(&set), None);

        insert(&mut set, 2);
        assert!(set.apply_properties(properties(1, "First")));
        assert!(set.apply_properties(properties(2, "Second")));
        set.set_primary_name_description(Some("Renamed"), Some("Described"));
        set.set_primary_name_description(None, None);
        assert_eq!(primary_name(&set), Some("Renamed"));
        assert_eq!(
            set.primary()
                .and_then(|node| node.properties())
                .map(|properties| properties.description.as_str()),
            Some("Described")
        );
        assert_eq!(
            set.nodes()
                .first()
                .and_then(|node| node.properties())
                .map(|properties| properties.name.as_str()),
            Some("First")
        );
    }

    /// The derender path drops every node for a full id, and a clear empties
    /// the tentative rubber-band sweep along with the selection.
    #[test]
    fn removal_by_full_id_and_clear_empty_what_they_name() {
        let mut set = SelectionSet::default();
        insert(&mut set, 1);
        insert(&mut set, 2);
        // The same object streamed on a second circuit (a neighbour region).
        set.insert(
            ScopedObjectId::new(CircuitId::new(2), RegionLocalObjectId::new(7)),
            full(1),
            Entity::PLACEHOLDER,
        );
        set.remove_by_full_id(full(1).uuid());
        assert_eq!(order(&set), vec![2]);
        set.remove(scoped(9));
        assert_eq!(order(&set), vec![2]);

        set.rect_pending_mut()
            .push((scoped(5), Entity::PLACEHOLDER));
        set.clear();
        assert!(set.is_empty() && set.rect_pending().is_empty());
    }

    /// A highlight is not a selection: it neither selects nor is dropped by a
    /// deselect, highlighting a linkset twice lists it once, and only the
    /// unhighlight calls take it away.
    #[test]
    fn a_highlight_is_kept_apart_from_the_selection() {
        let mut set = SelectionSet::default();
        set.highlight(scoped(3), Entity::PLACEHOLDER);
        set.highlight(scoped(3), Entity::PLACEHOLDER);
        set.highlight(scoped(4), Entity::PLACEHOLDER);
        assert!(set.is_empty(), "a highlight selected something");
        let listed = |set: &SelectionSet| -> Vec<u32> {
            set.highlighted()
                .iter()
                .map(|(scoped, _entity)| scoped.id.0)
                .collect()
        };
        assert_eq!(listed(&set), vec![3, 4]);

        insert(&mut set, 1);
        set.clear();
        assert_eq!(listed(&set), vec![3, 4], "a deselect dropped a highlight");

        set.unhighlight(scoped(3));
        assert_eq!(listed(&set), vec![4]);
        set.unhighlight_all();
        assert!(set.highlighted().is_empty());
    }
}
