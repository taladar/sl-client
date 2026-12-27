//! The overrider in the app: where the sets are read from, what the own
//! avatar plays and what is sent.
//!
//! - **Folders.** Once the inventory root is known, `#Firestorm` and its
//!   `#AO` are found among its folders, or made (the reference's `tick`).
//! - **Reading.** Whenever the inventory changes, the `#AO` tree is read
//!   again ([`crate::tree::read_tree`]) and merged into the engine, which
//!   keeps what plays. The folders not loaded are asked for, items that are
//!   not animation links moved to Lost And Found (`AOForeignItemsFound`),
//!   places out of line written back and unknown link targets fetched. The
//!   first complete read picks the set to play — the default set, else the
//!   one `FSCurrentAOState` names, else the first — restores each state's
//!   step and switches the overrider on as `UseAO` says.
//! - **Overriding.** Each `AvatarAnimation` for the own avatar is compared
//!   with the one before: a motion that started is put to the engine as a
//!   start, one that ended as a stop, and the animations the engine answers
//!   with are started and stopped through `AgentAnimation`. The motions it
//!   replaced are published as [`OwnMotionOverrides`], which the skeleton
//!   driver leaves unplayed. The engine also hears of the camera entering
//!   mouselook, the agent going under water, a region change and the time.
//! - **Editing.** An [`AoRequest`] either changes the engine (the set
//!   playing, a set's or state's options, then the folders renamed to carry
//!   them) or plans inventory changes ([`crate::edit`]) that [`AoOps`] sends
//!   in order; the next read shows the result.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;

use bevy::prelude::*;
use sl_client_bevy::{
    AnimationKey, AssetKey, AssetType, Command, FolderState, FolderType, InventoryFolderKey,
    InventoryItemOrFolderKey, InventoryKey, InventoryType, NewInventoryLink, Permissions,
    SlAgentParcel, SlCommand, SlCurrentRegion, SlEvent, SlIdentity, SlRegionIdentity,
    SlSessionEvent, Uuid,
};
use sl_settings::SettingValue;
use sl_viewer_inventory::inventory::{InventoryModel, query_folder_page};
use sl_viewer_inventory::inventory_actions::CleanupBrokenLinks;
use sl_viewer_inventory::inventory_properties::send_item_update;
use sl_viewer_notifications::ShowNotification;
use sl_viewer_settings::ViewerSettings;
use sl_viewer_world_api::{
    AgentRegionPosition, CameraMode, ObjectState, OwnMotionOverrideSet, OwnMotionOverrides,
    SetAoSitOverride,
};

use crate::edit::{self, NewAnimation};
use crate::engine::{AoAction, AoContext, AoEngine};
use crate::folders::{ROOT_AO_FOLDER, ROOT_FIRESTORM_FOLDER, group_folder_name};
use crate::import::parse_notecard;
use crate::ops::{AoOp, AoOps};
use crate::set::AoState;
use crate::tree::{InventoryView, SortFix, ViewFolder, ViewItem, read_tree};
use crate::{
    AddTarget, AoRequest, RowRef, SETTING_CURRENT_STATE, SETTING_LOCK_FOLDERS, SETTING_PAUSE,
    SETTING_STANDS, SETTING_USE_AO, setting_on,
};

/// How long a fetched folder is not asked for again.
const REFETCH_SECS: f64 = 10.0;

/// How often the playing set and steps are written to `FSCurrentAOState`
/// (`INVENTORY_POLLING_INTERVAL`, the settings timer's period).
const SAVE_STATE_SECS: f64 = 5.0;

/// `AT_LINK`: an item link's asset type.
const LINK_ASSET: AssetType = AssetType::Other(24);

/// The overrider's state in the app (see the module documentation).
#[derive(Resource, Debug, Default)]
pub struct AoRuntime {
    /// The overrider.
    pub engine: AoEngine,
    /// `#Firestorm`, once found or made.
    firestorm_folder: Option<InventoryFolderKey>,
    /// `#AO`, once found or made.
    ao_folder: Option<InventoryFolderKey>,
    /// A root folder asked for and not made yet, by its asked-for key.
    creating_root: Option<InventoryFolderKey>,
    /// Whether a complete read has happened (`mUpdatedSignal`).
    loaded: bool,
    /// The folders asked for, and when.
    fetched: HashMap<InventoryFolderKey, f64>,
    /// The items moved out, the places written and the targets fetched, so
    /// none is sent twice.
    sent: HashSet<Uuid>,
    /// The folder names sent and not yet seen in the inventory.
    renamed: HashMap<InventoryFolderKey, String>,
    /// The own avatar's animations as last signalled.
    signalled: BTreeSet<Uuid>,
    /// The region last seen.
    region: Option<sl_client_bevy::RegionHandle>,
    /// Whether the engine was last switched on (`UseAO` and not `PauseAO`).
    applied: Option<bool>,
    /// The `UseAO` last seen.
    seen_use_ao: Option<bool>,
    /// The `UseAOStands` last seen.
    seen_stands: Option<bool>,
    /// The inventory changes still to send.
    ops: AoOps,
    /// A notecard being imported: its item.
    importing: Option<InventoryKey>,
    /// Whether an import's changes are being sent, to say when they are.
    import_sent: bool,
    /// The `FSCurrentAOState` last written.
    saved_state: String,
    /// When the state was last written.
    saved_at: f64,
}

impl AoRuntime {
    /// The `#AO` folder, once found or made.
    #[must_use]
    pub const fn ao_folder(&self) -> Option<InventoryFolderKey> {
        self.ao_folder
    }

    /// Whether every set has been read.
    #[must_use]
    pub const fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// Whether changes are still being sent or a notecard imported, which the
    /// AO window shows by its reload cover (`reloading(true)`).
    #[must_use]
    pub fn is_busy(&self) -> bool {
        !self.ops.is_idle() || self.importing.is_some()
    }

    /// Whether a notecard is being imported (`mImportRunning`).
    #[must_use]
    pub const fn is_importing(&self) -> bool {
        self.importing.is_some()
    }
}

/// Add the runtime to `app`.
pub(crate) fn build(app: &mut App) {
    app.init_resource::<AoRuntime>()
        .init_resource::<OwnMotionOverrides>()
        .add_message::<AoRequest>()
        .add_message::<CleanupBrokenLinks>()
        .add_message::<SetAoSitOverride>()
        .add_message::<ShowNotification>()
        .add_message::<SlCommand>()
        .add_message::<SlEvent>()
        .add_systems(
            Update,
            (
                locate_folders,
                read_sets,
                apply_requests,
                drive_overrides,
                dispatch_ops,
                save_state,
            )
                .chain()
                .in_set(OwnMotionOverrideSet),
        );
}

// ---------------------------------------------------------------------------
// The inventory, as the reading sees it
// ---------------------------------------------------------------------------

/// The inventory model as an [`InventoryView`], with the assets of the items
/// links point to.
struct ModelView<'a> {
    /// The model.
    model: &'a InventoryModel,
    /// Every loaded animation item's asset, by item.
    animations: HashMap<InventoryKey, Uuid>,
}

impl<'a> ModelView<'a> {
    /// The view of `model`.
    fn new(model: &'a InventoryModel) -> Self {
        let animations = model
            .all_loaded_items()
            .filter(|item| {
                item.asset_type != LINK_ASSET && item.inv_type == InventoryType::Animation
            })
            .map(|item| (item.item_id, item.asset_id))
            .collect();
        Self { model, animations }
    }
}

impl InventoryView for ModelView<'_> {
    fn folders(&self, folder: InventoryFolderKey) -> Vec<ViewFolder> {
        self.model
            .child_folders_of(folder)
            .iter()
            .filter_map(|child| self.model.folder_info(*child))
            .map(|info| ViewFolder {
                id: info.folder_id,
                name: info.name.clone(),
            })
            .collect()
    }

    fn items(&self, folder: InventoryFolderKey) -> Vec<ViewItem> {
        self.model
            .loaded_items_of(folder)
            .iter()
            .map(|item| {
                let is_link = item.asset_type == LINK_ASSET;
                let linked = InventoryKey::from(item.asset_id);
                ViewItem {
                    id: item.item_id,
                    name: item.name.clone(),
                    description: item.description.clone(),
                    is_link,
                    linked,
                    is_animation: Some(item.inv_type == InventoryType::Animation),
                    asset_id: if is_link {
                        self.animations.get(&linked).copied()
                    } else {
                        Some(item.asset_id)
                    },
                }
            })
            .collect()
    }

    fn is_loaded(&self, folder: InventoryFolderKey) -> bool {
        self.model
            .folder_info(folder)
            .is_some_and(|info| matches!(info.state, FolderState::Loaded { .. }))
    }
}

/// A direct subfolder of `parent` named `name`.
fn child_named(
    model: &InventoryModel,
    parent: InventoryFolderKey,
    name: &str,
) -> Option<InventoryFolderKey> {
    model
        .child_folders_of(parent)
        .iter()
        .copied()
        .find(|child| {
            model
                .folder_info(*child)
                .is_some_and(|info| info.name == name)
        })
}

// ---------------------------------------------------------------------------
// Finding the folders
// ---------------------------------------------------------------------------

/// Find `#Firestorm/#AO`, making whichever is missing once its parent's
/// contents are known (the reference's `tick`), and keep the inventory told
/// which folder is locked.
fn locate_folders(
    model: Option<ResMut<InventoryModel>>,
    settings: Option<Res<ViewerSettings>>,
    mut events: MessageReader<SlEvent>,
    mut runtime: ResMut<AoRuntime>,
    mut commands: MessageWriter<SlCommand>,
) {
    let runtime = runtime.as_mut();
    for event in events.read() {
        if let SlSessionEvent::InventoryFolderCreated { requested, folder } = &event.0 {
            if runtime.creating_root == Some(*requested) {
                runtime.creating_root = None;
            }
            let _waited = runtime.ops.folder_created(*requested, folder.folder_id);
        }
    }
    let Some(mut model) = model else {
        return;
    };
    find_folders(runtime, &model, &mut commands);
    let lock = setting_on(settings.as_deref(), SETTING_LOCK_FOLDERS, true);
    let wanted = runtime.ao_folder.map(|folder| (folder, lock));
    // Written only when it changes, so the model is not marked changed
    // (and the sets read again) every frame.
    if model.ao_folder() != wanted {
        model.set_ao_folder(wanted);
    }
}

/// The search half of [`locate_folders`].
fn find_folders(
    runtime: &mut AoRuntime,
    model: &InventoryModel,
    commands: &mut MessageWriter<SlCommand>,
) {
    let Some(root) = model.agent_root() else {
        return;
    };
    let view = ModelView {
        model,
        animations: HashMap::new(),
    };
    if runtime.creating_root.is_some() || !view.is_loaded(root) {
        return;
    }
    let Some(firestorm) = child_named(model, root, ROOT_FIRESTORM_FOLDER) else {
        runtime.firestorm_folder = None;
        runtime.ao_folder = None;
        create_root_folder(runtime, root, ROOT_FIRESTORM_FOLDER, commands);
        return;
    };
    runtime.firestorm_folder = Some(firestorm);
    if !view.is_loaded(firestorm) {
        ask_for(runtime, firestorm, 0.0, commands);
        return;
    }
    match child_named(model, firestorm, ROOT_AO_FOLDER) {
        Some(ao) => runtime.ao_folder = Some(ao),
        None => {
            runtime.ao_folder = None;
            create_root_folder(runtime, firestorm, ROOT_AO_FOLDER, commands);
        }
    }
}

/// Ask for `name` in `parent`.
fn create_root_folder(
    runtime: &mut AoRuntime,
    parent: InventoryFolderKey,
    name: &str,
    commands: &mut MessageWriter<SlCommand>,
) {
    let folder = InventoryFolderKey::from(Uuid::new_v4());
    runtime.creating_root = Some(folder);
    commands.write(SlCommand(Command::CreateInventoryFolder {
        folder_id: folder,
        parent_id: parent,
        folder_type: FolderType::None,
        name: name.to_owned(),
    }));
    commands.write(SlCommand(Command::QueryInventoryFolders));
}

/// Ask for a folder's contents unless asked for lately.
fn ask_for(
    runtime: &mut AoRuntime,
    folder: InventoryFolderKey,
    now: f64,
    commands: &mut MessageWriter<SlCommand>,
) {
    if runtime
        .fetched
        .get(&folder)
        .is_some_and(|asked| now - asked < REFETCH_SECS && now >= *asked)
    {
        return;
    }
    runtime.fetched.insert(folder, now);
    query_folder_page(folder, commands);
}

// ---------------------------------------------------------------------------
// Reading the sets
// ---------------------------------------------------------------------------

/// Read the sets again when the inventory changed (see the module
/// documentation).
fn read_sets(
    model: Option<Res<InventoryModel>>,
    settings: Option<ResMut<ViewerSettings>>,
    time: Res<Time>,
    mut runtime: ResMut<AoRuntime>,
    mut commands: MessageWriter<SlCommand>,
    mut notices: MessageWriter<ShowNotification>,
) {
    let Some(model) = model else {
        return;
    };
    let runtime = runtime.as_mut();
    let Some(ao) = runtime.ao_folder else {
        return;
    };
    if !model.is_changed() && runtime.loaded {
        return;
    }
    let now = time.elapsed_secs_f64();
    let view = ModelView::new(&model);
    // A rename the inventory shows now is no longer pending.
    runtime.renamed.retain(|folder, name| {
        model
            .folder_info(*folder)
            .is_some_and(|info| info.name != *name)
    });
    let read = read_tree(&view, ao, &runtime.renamed);
    for folder in &read.to_fetch {
        ask_for(runtime, *folder, now, &mut commands);
    }
    let foreign: Vec<InventoryKey> = read
        .foreign
        .iter()
        .copied()
        .filter(|item| runtime.sent.insert(item.uuid()))
        .collect();
    if !foreign.is_empty()
        && let Some(lost_and_found) = model.folder_by_type(FolderType::LostAndFound)
    {
        for item in foreign {
            commands.write(SlCommand(Command::MoveInventoryItem {
                item_id: item,
                folder_id: lost_and_found,
                new_name: String::new(),
            }));
        }
        query_folder_page(lost_and_found, &mut commands);
        notices.write(ShowNotification::new("AOForeignItemsFound"));
    }
    let unresolved: Vec<InventoryKey> = read
        .unresolved
        .iter()
        .copied()
        .filter(|item| runtime.sent.insert(item.uuid()))
        .collect();
    if !unresolved.is_empty() {
        commands.write(SlCommand(Command::FetchInventoryItems(unresolved)));
    }
    if !read.is_complete() {
        return;
    }
    for fix in &read.sort_fixes {
        write_sort_fix(runtime, &model, fix, &mut commands);
    }
    let first = !runtime.loaded;
    runtime.loaded = true;
    let default = read.default.clone();
    runtime.engine.merge_read(read.sets, default.as_deref());
    if first {
        restore_state(runtime, settings.as_deref());
    }
}

/// Write back one place out of line.
fn write_sort_fix(
    runtime: &mut AoRuntime,
    model: &InventoryModel,
    fix: &SortFix,
    commands: &mut MessageWriter<SlCommand>,
) {
    match fix {
        SortFix::Item { item, order } => {
            let Some(info) = model.find_item(*item) else {
                return;
            };
            let description = order.to_string();
            if info.description == description {
                return;
            }
            let mut updated = info.clone();
            updated.description = description;
            send_item_update(&updated, commands);
        }
        SortFix::Group {
            folder,
            name,
            order,
        } => {
            let wanted = group_folder_name(name, *order);
            if runtime.renamed.get(folder) != Some(&wanted) {
                rename_folder(runtime, model, *folder, wanted, commands);
            }
        }
    }
}

/// Rename a folder and remember it until the inventory shows it.
fn rename_folder(
    runtime: &mut AoRuntime,
    model: &InventoryModel,
    folder: InventoryFolderKey,
    name: String,
    commands: &mut MessageWriter<SlCommand>,
) {
    let Some(info) = model.folder_info(folder) else {
        return;
    };
    let Some(parent) = info.parent_id else {
        return;
    };
    commands.write(SlCommand(Command::UpdateInventoryFolder {
        folder_id: folder,
        parent_id: parent,
        folder_type: info.folder_type,
        name: name.clone(),
    }));
    commands.write(SlCommand(Command::QueryInventoryFolders));
    runtime.renamed.insert(folder, name);
}

/// The first complete read: pick the set to play and restore each state's
/// step from `FSCurrentAOState`.
fn restore_state(runtime: &mut AoRuntime, settings: Option<&ViewerSettings>) {
    let saved = settings
        .and_then(|settings| settings.store().get_str(SETTING_CURRENT_STATE).ok())
        .map(str::to_owned)
        .unwrap_or_default();
    let mut lines = saved.lines();
    let saved_set = lines.next().unwrap_or_default();
    let engine = &mut runtime.engine;
    let current = engine
        .default_index()
        .or_else(|| engine.set_index_by_name(saved_set))
        .or_else(|| (!engine.sets.is_empty()).then_some(0));
    if let Some(index) = current
        && engine
            .sets
            .get(index)
            .is_some_and(|set| set.name == saved_set)
        && let Some(set) = engine.sets.get_mut(index)
    {
        for line in lines {
            let Some((state, asset)) = line.split_once('=') else {
                continue;
            };
            let (Some(state), Ok(asset)) = (AoState::by_name(state), asset.parse::<Uuid>()) else {
                continue;
            };
            if let Some(data) = set.state_mut(state)
                && let Some(step) = data.steps.iter().position(|step| {
                    step.members
                        .iter()
                        .any(|member| member.asset_id == Some(asset))
                })
            {
                data.current = step;
            }
        }
    }
    engine.select_set(current, AoContext::default());
    runtime.saved_state = saved;
}

/// The `FSCurrentAOState` of the engine as it is: the playing set's name,
/// then each state's current animation.
fn current_state_text(engine: &AoEngine) -> String {
    let Some(set) = engine.current_set() else {
        return String::new();
    };
    let mut text = set.name.clone();
    for data in &set.states {
        if let Some(asset) = data
            .current_step()
            .and_then(|step| step.assets().first().copied())
        {
            let _written = write!(text, "\n{}={asset}", data.state.name());
        }
    }
    text
}

/// Write `FSCurrentAOState` when it changed, at most every
/// [`SAVE_STATE_SECS`].
fn save_state(
    time: Res<Time>,
    settings: Option<ResMut<ViewerSettings>>,
    mut runtime: ResMut<AoRuntime>,
) {
    let now = time.elapsed_secs_f64();
    if !runtime.loaded || now - runtime.saved_at < SAVE_STATE_SECS {
        return;
    }
    runtime.saved_at = now;
    let text = current_state_text(&runtime.engine);
    if text == runtime.saved_state {
        return;
    }
    if let Some(mut settings) = settings {
        settings.set_account(SETTING_CURRENT_STATE, SettingValue::String(text.clone()));
    }
    runtime.saved_state = text;
}

// ---------------------------------------------------------------------------
// Overriding
// ---------------------------------------------------------------------------

/// Whether the seat plays an animation of its own on the agent: one
/// signalled from an object that is not worn and whose linkset is the
/// seat's (the reference's `foreignAnimations`).
fn seat_animates(
    seat: Option<sl_client_bevy::ObjectKey>,
    sources: &[sl_client_bevy::ObjectKey],
    objects: Option<&ObjectState>,
) -> bool {
    let (Some(seat), Some(objects)) = (seat, objects) else {
        return false;
    };
    let root_of = |object: sl_client_bevy::ObjectKey| {
        objects
            .scoped_by_full_id(object.uuid())
            .first()
            .and_then(|scoped| objects.pick_summary(*scoped))
    };
    let Some(seat_root) = root_of(seat).map(|summary| summary.root_full) else {
        return false;
    };
    sources.iter().any(|source| {
        root_of(*source)
            .is_some_and(|summary| !summary.attachment && summary.root_full == seat_root)
    })
}

/// What [`drive_overrides`] reads of the world.
#[derive(bevy::ecs::system::SystemParam)]
struct OwnWorld<'w, 's> {
    /// Who the own avatar is.
    identity: Option<Res<'w, SlIdentity>>,
    /// What it sits on.
    parcel: Option<Res<'w, SlAgentParcel>>,
    /// The camera.
    camera: Option<Res<'w, CameraMode>>,
    /// Where it stands.
    position: Option<Res<'w, AgentRegionPosition>>,
    /// The region's water.
    region: Query<'w, 's, &'static SlRegionIdentity, With<SlCurrentRegion>>,
    /// Objects, for the seat's own animations.
    objects: Option<Res<'w, ObjectState>>,
}

/// Follow `UseAO`, `PauseAO` and `UseAOStands` (the reference's `init`,
/// `onToggleAOControl`, `onPauseAO` and `onToggleAOStandsControl`): the
/// overrider runs while `UseAO` is on and `PauseAO` off; switching `UseAO` on
/// turns the stands on again, and so does the first read with `UseAO` on,
/// whatever `UseAOStands` says until it changes.
fn follow_switches(
    runtime: &mut AoRuntime,
    mut settings: Option<ResMut<ViewerSettings>>,
    context: AoContext,
) {
    let use_ao = setting_on(settings.as_deref(), SETTING_USE_AO, false);
    let paused = setting_on(settings.as_deref(), SETTING_PAUSE, false);
    let mut stands = setting_on(settings.as_deref(), SETTING_STANDS, true);
    let first = runtime.seen_use_ao.is_none();
    if runtime.seen_use_ao == Some(false) && use_ao {
        if let Some(settings) = settings.as_deref_mut() {
            settings.set_account(SETTING_STANDS, SettingValue::Bool(true));
        }
        stands = true;
    }
    runtime.seen_use_ao = Some(use_ao);
    if first {
        runtime.seen_stands = Some(stands);
        runtime.engine.enable_stands(use_ao || stands, context);
    } else if runtime.seen_stands != Some(stands) {
        runtime.seen_stands = Some(stands);
        runtime.engine.enable_stands(stands, context);
    }
    let enabled = use_ao && !paused;
    if runtime.applied != Some(enabled) {
        runtime.applied = Some(enabled);
        runtime.engine.enable(enabled, context);
    }
}

/// Put the own avatar's motions to the engine and send what it answers.
fn drive_overrides(
    mut events: MessageReader<SlEvent>,
    world: OwnWorld,
    settings: Option<ResMut<ViewerSettings>>,
    time: Res<Time>,
    mut runtime: ResMut<AoRuntime>,
    mut overrides: ResMut<OwnMotionOverrides>,
    mut commands: MessageWriter<SlCommand>,
) {
    let runtime = runtime.as_mut();
    let now = time.elapsed_secs_f64();
    runtime.engine.set_now(now);
    let agent = world
        .identity
        .as_ref()
        .and_then(|identity| identity.agent_id);
    let seat = world.parcel.as_ref().and_then(|parcel| parcel.seated_on);
    let mut sources = Vec::new();
    let mut updates = Vec::new();
    for event in events.read() {
        if let SlSessionEvent::AvatarAnimation {
            avatar_id,
            animations,
            ..
        } = &event.0
            && Some(*avatar_id) == agent
        {
            sources = animations
                .iter()
                .filter_map(|anim| anim.source_id)
                .collect();
            updates.push(
                animations
                    .iter()
                    .map(|anim| anim.anim_id)
                    .collect::<BTreeSet<Uuid>>(),
            );
        }
    }
    let context = AoContext {
        sitting_on_object: seat.is_some(),
        seat_animates: seat_animates(seat, &sources, world.objects.as_deref()),
    };
    if runtime.loaded {
        follow_switches(runtime, settings, context);
    }
    for update in updates {
        // Stops first, then starts, as `processAnimationStateChanges` does.
        let stopped: Vec<Uuid> = runtime.signalled.difference(&update).copied().collect();
        let started: Vec<Uuid> = update.difference(&runtime.signalled).copied().collect();
        for motion in stopped {
            runtime.engine.motion_stopped(motion, context);
        }
        for motion in started {
            runtime.engine.motion_started(motion, context);
        }
        runtime.engine.reassert_always(Some(&update));
        runtime.signalled = update;
    }
    let mouselook = world.camera.as_deref() == Some(&CameraMode::Mouselook);
    runtime.engine.set_mouselook(mouselook, context);
    let water = world
        .region
        .iter()
        .next()
        .map(|region| region.0.water_height);
    if let (Some(water), Some(position)) = (
        water,
        world
            .position
            .as_deref()
            .and_then(AgentRegionPosition::position),
    ) {
        runtime.engine.set_under_water(position.z < water, context);
    }
    let region = world
        .position
        .as_deref()
        .and_then(AgentRegionPosition::current_region);
    if region != runtime.region {
        if runtime.region.is_some() && region.is_some() {
            runtime.engine.region_changed();
        }
        runtime.region = region;
    }
    runtime.engine.tick(now, context);
    for action in runtime.engine.take_actions() {
        commands.write(SlCommand(match action {
            AoAction::Start(animation) => Command::PlayAnimation(AnimationKey::from(animation)),
            AoAction::Stop(animation) => Command::StopAnimation(AnimationKey::from(animation)),
        }));
    }
    overrides.set_if_neq(OwnMotionOverrides::new(
        runtime.engine.suppressed_motions().iter().copied(),
    ));
}

// ---------------------------------------------------------------------------
// Editing
// ---------------------------------------------------------------------------

/// A fresh folder key for a creation.
fn mint() -> InventoryFolderKey {
    InventoryFolderKey::from(Uuid::new_v4())
}

/// The animation items `items` name, links followed to their targets, in
/// order; anything not an animation is left out.
fn animations_of(model: &InventoryModel, items: &[InventoryKey]) -> Vec<NewAnimation> {
    items
        .iter()
        .filter_map(|item| model.find_item(*item))
        .filter_map(|info| {
            let target = if info.asset_type == LINK_ASSET {
                model.find_item(InventoryKey::from(info.asset_id))?
            } else {
                info
            };
            (target.inv_type == InventoryType::Animation).then(|| NewAnimation {
                item: target.item_id,
                name: target.name.clone(),
            })
        })
        .collect()
}

/// What [`apply_requests`] reads and writes.
#[derive(bevy::ecs::system::SystemParam)]
struct Editing<'w, 's> {
    /// The requests.
    requests: MessageReader<'w, 's, AoRequest>,
    /// The inventory menu's Cleanup broken Links on `#AO`.
    cleanups: MessageReader<'w, 's, CleanupBrokenLinks>,
    /// Notices.
    notices: MessageWriter<'w, ShowNotification>,
    /// The grid.
    commands: MessageWriter<'w, SlCommand>,
    /// Imported notecards' text.
    events: MessageReader<'w, 's, SlEvent>,
    /// The chat bar's `cao sit`.
    sit_overrides: MessageReader<'w, 's, SetAoSitOverride>,
}

/// Carry each request out.
fn apply_requests(
    mut editing: Editing,
    model: Option<Res<InventoryModel>>,
    mut runtime: ResMut<AoRuntime>,
) {
    let runtime = runtime.as_mut();
    let Some(model) = model.as_deref() else {
        editing.requests.clear();
        editing.cleanups.clear();
        editing.sit_overrides.clear();
        return;
    };
    for cleanup in editing.cleanups.read() {
        let broken = broken_links(model, &runtime.sent, cleanup.folder);
        if !broken.is_empty() {
            runtime.ops.enqueue([AoOp::RemoveItems(broken)]);
        }
    }
    let context = AoContext::default();
    let mut options_changed = false;
    let mut requests: Vec<AoRequest> = editing.requests.read().cloned().collect();
    // `cao sit` acts on the playing set, as `setOverrideSits` on
    // `getCurrentSetName` does.
    for sit in editing.sit_overrides.read() {
        if let Some(index) = runtime.engine.current_index()
            && let Some(set) = runtime.engine.sets.get(index)
        {
            requests.push(AoRequest::OverrideSits(
                index,
                sit.0.unwrap_or(!set.sit_override),
            ));
        }
    }
    for request in requests {
        let engine = &mut runtime.engine;
        match request {
            AoRequest::SelectSet(index) => engine.select_set(Some(index), context),
            AoRequest::SetDefault(index) => {
                engine.set_default(index);
                options_changed = true;
            }
            AoRequest::Cycle(mode) => engine.cycle(mode, true, context),
            AoRequest::Play { state, row } => play_row(engine, state, row),
            AoRequest::OverrideSits(set, value) => {
                engine.set_override_sits(set, value, context);
                options_changed = true;
            }
            AoRequest::Smart(set, value) => {
                engine.set_smart(set, value, context);
                options_changed = true;
            }
            AoRequest::MouselookStands(set, value) => {
                // The camera is read again next frame; pass "not mouselook"
                // so a change takes effect through it.
                engine.set_mouselook_stand_disable(set, value, false, context);
                options_changed = true;
            }
            AoRequest::StateCycle {
                set,
                state,
                track,
                value,
            } => {
                match track {
                    Some(track) => engine.set_track_cycle(set, state, track, value),
                    None => engine.set_cycle(set, state, value),
                }
                options_changed = true;
            }
            AoRequest::StateRandom {
                set,
                state,
                track,
                value,
            } => {
                match track {
                    Some(track) => engine.set_track_randomize(set, state, track, value),
                    None => engine.set_randomize(set, state, value),
                }
                options_changed = true;
            }
            AoRequest::StateCycleTime {
                set,
                state,
                track,
                seconds,
            } => {
                match track {
                    Some(track) => engine.set_track_cycle_time(set, state, track, seconds),
                    None => engine.set_cycle_time(set, state, seconds),
                }
                options_changed = true;
            }
            AoRequest::RenameSet(index, name) => {
                if let Some(set) = engine.sets.get_mut(index) {
                    set.name = name;
                    options_changed = true;
                }
            }
            AoRequest::Reload => {
                engine.clear(context);
                runtime.loaded = false;
                runtime.applied = None;
                runtime.seen_use_ao = None;
                runtime.seen_stands = None;
                runtime.fetched.clear();
                runtime.sent.clear();
                // The next read reads the sets afresh from the inventory,
                // as `reload` re-runs `update` over it.
                if let Some(ao) = runtime.ao_folder {
                    query_folder_page(ao, &mut editing.commands);
                }
            }
            AoRequest::Import(item) => start_import(runtime, model, item, &mut editing),
            other => {
                let ops = plan_edit(runtime, model, other);
                runtime.ops.enqueue(ops);
            }
        }
    }
    if options_changed {
        let name_of = |folder: InventoryFolderKey| {
            runtime
                .renamed
                .get(&folder)
                .cloned()
                .or_else(|| model.folder_info(folder).map(|info| info.name.clone()))
        };
        let renames = edit::folder_renames(
            &runtime.engine.sets,
            runtime.engine.default_index(),
            name_of,
        );
        runtime.ops.enqueue(renames);
    }
    finish_import(runtime, model, &mut editing);
}

/// The links under `folder` whose animation is gone: links to an item the
/// model does not hold although it was asked for (`asked`), the reference's
/// Cleanup broken Links (`getLinkedItem` empty).
fn broken_links(
    model: &InventoryModel,
    asked: &HashSet<Uuid>,
    folder: InventoryFolderKey,
) -> Vec<InventoryKey> {
    let mut out = Vec::new();
    let mut folders = vec![folder];
    while let Some(next) = folders.pop() {
        folders.extend_from_slice(model.child_folders_of(next));
        out.extend(
            model
                .loaded_items_of(next)
                .iter()
                .filter(|item| item.asset_type == LINK_ASSET)
                .filter(|item| asked.contains(&item.asset_id))
                .filter(|item| model.find_item(InventoryKey::from(item.asset_id)).is_none())
                .map(|item| item.item_id),
        );
    }
    out
}

/// Play one row of a state (`playAnimation`, `playAlwaysAnimation`,
/// `playTrackAnimation`).
fn play_row(engine: &mut AoEngine, state: AoState, row: RowRef) {
    match row {
        RowRef::Track(track, member) => engine.play_track_animation(state, track, Some(member)),
        RowRef::Step(step) if state == AoState::Always => engine.play_always_step(step, None),
        RowRef::Member(step, member) if state == AoState::Always => {
            engine.play_always_step(step, Some(member));
        }
        RowRef::Step(step) => {
            if engine.current_state() == Some(state) {
                engine.play_step(step, None);
            }
        }
        RowRef::Member(step, member) => {
            if engine.current_state() == Some(state) {
                engine.play_step(step, Some(member));
            }
        }
    }
}

/// The inventory changes an edit request comes to.
fn plan_edit(runtime: &AoRuntime, model: &InventoryModel, request: AoRequest) -> Vec<AoOp> {
    let engine = &runtime.engine;
    let state_of = |set: usize, state: AoState| {
        engine
            .sets
            .get(set)
            .and_then(|found| found.state(state).map(|data| (found, data)))
    };
    match request {
        AoRequest::NewSet { name, clone } => {
            let Some(ao) = runtime.ao_folder else {
                return Vec::new();
            };
            let source = clone.then(|| engine.current_set()).flatten();
            edit::new_set(ao, &name, source, &mut mint)
        }
        AoRequest::RemoveSet(index) => engine
            .sets
            .get(index)
            .map(edit::remove_set)
            .unwrap_or_default(),
        AoRequest::AddAnimations {
            set,
            state,
            target,
            items,
        } => {
            let Some((found, data)) = state_of(set, state) else {
                return Vec::new();
            };
            let animations = animations_of(model, &items);
            if animations.is_empty() {
                return Vec::new();
            }
            match target {
                AddTarget::List => edit::add_animations(found, data, &animations, &mut mint),
                AddTarget::Step(step) => edit::merge_into_group(data, step, &animations, &mut mint),
                AddTarget::Track(track) => data
                    .tracks
                    .get(track)
                    .map(|track| edit::add_to_track(track, &animations))
                    .unwrap_or_default(),
            }
        }
        AoRequest::AddFolder {
            set,
            state,
            track,
            folder,
        } => {
            let Some((found, data)) = state_of(set, state) else {
                return Vec::new();
            };
            let items: Vec<InventoryKey> = model
                .loaded_items_of(folder)
                .iter()
                .map(|item| item.item_id)
                .collect();
            let animations = animations_of(model, &items);
            if animations.is_empty() {
                return Vec::new();
            }
            match track {
                Some(track) => data
                    .tracks
                    .get(track)
                    .map(|track| edit::add_to_track(track, &animations))
                    .unwrap_or_default(),
                None => {
                    let name = model
                        .folder_info(folder)
                        .map(|info| crate::folders::sanitise_folder_name(&info.name, "Group"))
                        .unwrap_or_default();
                    edit::group_from_folder(found, data, &name, &animations, &mut mint)
                }
            }
        }
        AoRequest::MoveStep {
            set,
            state,
            step,
            up,
        } => state_of(set, state)
            .map(|(_found, data)| {
                if up {
                    edit::move_step_up(data, step)
                } else {
                    edit::move_step_down(data, step)
                }
            })
            .unwrap_or_default(),
        AoRequest::RemoveRows { set, state, rows } => state_of(set, state)
            .map(|(_found, data)| remove_rows(data, &rows))
            .unwrap_or_default(),
        AoRequest::MoveOutOfGroup {
            set,
            state,
            step,
            member,
        } => state_of(set, state)
            .map(|(_found, data)| edit::move_out_of_group(data, step, member))
            .unwrap_or_default(),
        AoRequest::RenameGroup {
            set,
            state,
            step,
            name,
        } => state_of(set, state)
            .and_then(|(_found, data)| data.steps.get(step))
            .map(|found| edit::rename_group(found, step, &name))
            .unwrap_or_default(),
        AoRequest::AddTrack { set, state } => state_of(set, state)
            .map(|(found, data)| edit::add_track(found, data, &mut mint))
            .unwrap_or_default(),
        AoRequest::RemoveTrack { set, state, track } => state_of(set, state)
            .and_then(|(_found, data)| data.tracks.get(track))
            .map(edit::remove_track)
            .unwrap_or_default(),
        _handled => Vec::new(),
    }
}

/// The changes removing `rows` comes to: whole steps, members of groups and
/// track animations, a group with all its members selected removed whole.
fn remove_rows(data: &crate::set::StateData, rows: &[RowRef]) -> Vec<AoOp> {
    let steps: Vec<usize> = rows
        .iter()
        .filter_map(|row| match row {
            RowRef::Step(step) => Some(*step),
            _other => None,
        })
        .collect();
    let mut ops = edit::remove_steps(data, &steps);
    let mut members: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut tracks: HashMap<usize, Vec<usize>> = HashMap::new();
    for row in rows {
        match row {
            RowRef::Member(step, member) if !steps.contains(step) => {
                members.entry(*step).or_default().push(*member);
            }
            RowRef::Track(track, member) => tracks.entry(*track).or_default().push(*member),
            _other => {}
        }
    }
    for (step, chosen) in members {
        if let Some(found) = data.steps.get(step) {
            ops.extend(edit::remove_members(found, &chosen));
        }
    }
    for (track, chosen) in tracks {
        if let Some(found) = data.tracks.get(track) {
            ops.extend(edit::remove_track_animations(found, &chosen));
        }
    }
    ops
}

/// Carry the queued changes out, as far as the grid has made the folders
/// they need.
fn dispatch_ops(
    model: Option<Res<InventoryModel>>,
    time: Res<Time<Real>>,
    mut runtime: ResMut<AoRuntime>,
    mut commands: MessageWriter<SlCommand>,
    mut notices: MessageWriter<ShowNotification>,
) {
    let Some(model) = model else {
        return;
    };
    let runtime = runtime.as_mut();
    if runtime.ops.tick(time.delta()) {
        notices.write(
            ShowNotification::new("ViewerRequestNoReply")
                .arg("REQUEST", "Animation Overrider folder creation"),
        );
    }
    let trash = model.folder_by_type(FolderType::Trash);
    while let Some(op) = runtime.ops.pop() {
        match op {
            AoOp::CreateFolder {
                folder,
                parent,
                name,
            } => {
                commands.write(SlCommand(Command::CreateInventoryFolder {
                    folder_id: folder,
                    parent_id: parent,
                    folder_type: FolderType::None,
                    name,
                }));
                commands.write(SlCommand(Command::QueryInventoryFolders));
            }
            AoOp::Link {
                folder,
                target,
                name,
                description,
            } => {
                commands.write(SlCommand(Command::LinkInventoryItem(NewInventoryLink {
                    folder_id: folder,
                    linked_id: InventoryItemOrFolderKey::Item(target),
                    link_type: LINK_ASSET,
                    inv_type: InventoryType::Animation,
                    name,
                    description,
                })));
                query_folder_page(folder, &mut commands);
            }
            AoOp::RenameFolder { folder, name } => {
                rename_folder(runtime, &model, folder, name, &mut commands);
            }
            AoOp::Describe { item, description } => {
                if let Some(info) = model.find_item(item) {
                    let mut updated = info.clone();
                    updated.description = description;
                    send_item_update(&updated, &mut commands);
                }
            }
            AoOp::MoveItem { item, to } => {
                commands.write(SlCommand(Command::MoveInventoryItem {
                    item_id: item,
                    folder_id: to,
                    new_name: String::new(),
                }));
                query_folder_page(to, &mut commands);
            }
            AoOp::RemoveItems(items) => {
                let folders: BTreeSet<InventoryFolderKey> = items
                    .iter()
                    .filter_map(|item| model.find_item(*item).map(|info| info.folder_id))
                    .collect();
                commands.write(SlCommand(Command::RemoveInventoryItems(items)));
                for folder in folders {
                    query_folder_page(folder, &mut commands);
                }
            }
            AoOp::PurgeFolder(folder) => {
                // `purgeFolder`: to the Trash, emptied, then removed.
                if let (Some(trash), Some(info)) = (trash, model.folder_info(folder)) {
                    commands.write(SlCommand(Command::MoveInventoryFolder {
                        folder_id: folder,
                        parent_id: trash,
                    }));
                    commands.write(SlCommand(Command::PurgeInventoryDescendents(folder)));
                    commands.write(SlCommand(Command::RemoveInventoryFolders(vec![folder])));
                    if let Some(parent) = info.parent_id {
                        query_folder_page(parent, &mut commands);
                    }
                    commands.write(SlCommand(Command::QueryInventoryFolders));
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Importing
// ---------------------------------------------------------------------------

/// Start importing a notecard (`importNotecard`): refused for a set name
/// taken or a notecard that may not be copied, else its text is fetched.
fn start_import(
    runtime: &mut AoRuntime,
    model: &InventoryModel,
    item: InventoryKey,
    editing: &mut Editing,
) {
    let Some(info) = model.find_item(item) else {
        return;
    };
    if runtime.engine.set_index_by_name(&info.name).is_some() {
        editing
            .notices
            .write(ShowNotification::new("AOImportSetAlreadyExists"));
        return;
    }
    if !info.permissions.owner.contains(Permissions::COPY) {
        editing
            .notices
            .write(ShowNotification::new("AOImportPermissionDenied"));
        return;
    }
    runtime.importing = Some(item);
    editing
        .commands
        .write(SlCommand(Command::FetchInventoryItemAsset {
            item_id: item,
            asset_id: AssetKey::from(info.asset_id),
            asset_type: AssetType::Notecard,
        }));
}

/// Read an imported notecard's text when it arrives (`parseNotecard`), and
/// say so once its changes have all been sent.
fn finish_import(runtime: &mut AoRuntime, model: &InventoryModel, editing: &mut Editing) {
    if runtime.import_sent && runtime.ops.is_idle() {
        runtime.import_sent = false;
        editing
            .notices
            .write(ShowNotification::new("AOImportComplete"));
    }
    let Some(importing) = runtime.importing else {
        editing.events.clear();
        return;
    };
    let mut text = None;
    for event in editing.events.read() {
        match &event.0 {
            SlSessionEvent::InventoryItemAssetReceived {
                item,
                asset_type: AssetType::Notecard,
                data,
                ..
            } if *item == importing => {
                text = Some(decode_text(data));
            }
            SlSessionEvent::TransferFailed {
                item: Some(item), ..
            } if *item == importing => {
                text = Some(Err(()));
            }
            _other => {}
        }
    }
    let Some(text) = text else {
        return;
    };
    runtime.importing = None;
    let Some(info) = model.find_item(importing) else {
        return;
    };
    let Ok(text) = text else {
        editing
            .notices
            .write(ShowNotification::new("AOImportDownloadFailed"));
        return;
    };
    if text.trim().is_empty() {
        editing
            .notices
            .write(ShowNotification::new("AOImportNoText"));
        return;
    }
    let folder_items = model.loaded_items_of(info.folder_id);
    let result = parse_notecard(&info.name, &text, |name| {
        folder_items
            .iter()
            .find(|item| item.name == name && item.inv_type == InventoryType::Animation)
            .map(|item| {
                (
                    item.item_id,
                    (item.asset_type != LINK_ASSET).then_some(item.asset_id),
                )
            })
    });
    for notice in &result.notices {
        let shown = ShowNotification::new(notice.template());
        editing.notices.write(match notice {
            crate::import::ImportNotice::NoStatePrefix { line }
            | crate::import::ImportNotice::NoValidDelimiter { line } => {
                shown.arg("LINE", line.to_string())
            }
            crate::import::ImportNotice::StateNameNotFound { name }
            | crate::import::ImportNotice::AnimationNotFound { name } => {
                shown.arg("NAME", name.clone())
            }
        });
    }
    let (Some(set), Some(ao)) = (result.set, runtime.ao_folder) else {
        editing
            .notices
            .write(ShowNotification::new("AOImportInvalid"));
        return;
    };
    let ops = edit::import_set(ao, &set, &mut mint);
    runtime.ops.enqueue(ops);
    runtime.import_sent = true;
}

/// A notecard asset's text, an all-zero body being an empty notecard.
fn decode_text(data: &[u8]) -> Result<String, ()> {
    if data.iter().all(|byte| *byte == 0) {
        return Ok(String::new());
    }
    sl_notecard::Notecard::decode(data)
        .map(|notecard| notecard.text)
        .map_err(|_error| ())
}

#[cfg(test)]
mod tests;
