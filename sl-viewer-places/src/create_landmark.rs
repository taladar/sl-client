//! **Landmark This Place**: make a landmark where the agent stands, and the
//! small window that names and files it — the reference's
//! `LLFloaterCreateLandmark` (`floater_create_landmark.xml`).
//!
//! As in the reference the landmark is made first and the window shows it: OK
//! saves what was changed, Cancel deletes the landmark again. None is made
//! where there is one of the spot already, to the nearest metre, or where the
//! parcel forbids it. Whether there is one is known once the landmarks' bodies
//! are, so a request waits for those, but not longer than `CHECK_SECONDS`.
//!
//! A folder made for landmarks, here or in the Places window, is asked for by
//! name and made by `NewLandmarkFolder`.

use bevy::prelude::*;
use bevy::text::EditableText;
use sl_client_bevy::{
    AgentKey, AssetType, Command, FolderType, InventoryFolderKey, InventoryItem, InventoryKey,
    InventoryType, NewInventoryItem, OwnerKey, ParcelFlags, ParcelInfo, Permissions, SlAgentParcel,
    SlCommand, SlCurrentRegion, SlEvent, SlIdentity, SlRegionIdentity, SlSessionEvent,
    TransactionId, Uuid, group_powers,
};
use sl_viewer_inventory::firestorm_folder::merge_created_folder;
use sl_viewer_notifications::{NotificationResponse, OkCancel, ShowNotification, TemplateRef};

use crate::floater::{
    FloaterCaps, FloaterCommand, FloaterKey, FloaterOp, FloaterSpec, FloaterSystems,
    KeyedFloaterOpen, KeyedFloaters,
};
use crate::i18n::{Translated, Translator};
use crate::intents::CreateLandmarkHere;
use crate::inventory::{InventoryIngest, InventoryModel, query_folder_page};
use crate::landmark_place::{LandmarkBodies, landmark_at, landmarks_known};
use crate::landmark_rows::filing_folders;
use crate::skin_palette::SkinPalette;
use crate::social::GroupsModel;
use crate::ui::{column, row};
use crate::ui_combo::{ComboSelection, ComboSpec, SetComboOptions, spawn_combo};
use crate::ui_element::{ElementCx, UiAction};
use crate::ui_spawn::{self, ButtonSpec, LabeledRowSpec, UiLabel};
use crate::ui_text_input::{TextInputKind, TextInputSpec, spawn_text_input};
use crate::world_api::AgentRegionPosition;
use crate::world_api::rlv::RlvDisplayRules;
use sl_viewer_social::presence::AgentGodLevel;

/// The Create Landmark window's stable id.
pub const CREATE_LANDMARK_FLOATER_ID: &str = "create-landmark";

/// The element the window's actions are attributed to.
const ELEMENT: &str = "create-landmark";

/// The window's text size, in logical pixels.
const FONT_SIZE: f32 = 13.0;

/// The ordinary text colour.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// How long a request waits for the landmarks' bodies, in seconds.
const CHECK_SECONDS: f64 = 3.0;

/// How long the grid may take to make the landmark, in seconds.
const CREATE_SECONDS: f64 = 30.0;

/// How long the grid's word of a move is waited for, in seconds.
const MOVE_SECONDS: f64 = 5.0;

/// The most characters an item's name may have.
const NAME_CHARACTERS: usize = 63;

/// The most characters its description may have.
const NOTES_CHARACTERS: usize = 127;

/// The prompt for a new folder's name.
const NEW_FOLDER: TemplateRef<OkCancel> = TemplateRef::new("CreateLandmarkFolder");

// ---------------------------------------------------------------------------
// Making it.
// ---------------------------------------------------------------------------

/// A landmark being made.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    /// Whether there is one already is being found out.
    Checking {
        /// The folder to make it in.
        folder: InventoryFolderKey,
        /// When it is made regardless.
        deadline: f64,
    },
    /// The grid was asked for it.
    Creating {
        /// The folder it was asked for in.
        folder: InventoryFolderKey,
        /// When the grid is no longer waited for.
        deadline: f64,
    },
}

/// The landmark being made, one at a time.
#[derive(Resource, Debug, Default)]
pub(crate) struct LandmarkCreation(Option<Step>);

impl LandmarkCreation {
    /// Whether the landmarks' bodies are waited for.
    pub(crate) const fn is_checking(&self) -> bool {
        matches!(self.0, Some(Step::Checking { .. }))
    }
}

/// Where the agent stands, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct AgentPlace<'w, 's> {
    /// The agent's position in its region.
    position: Option<Res<'w, AgentRegionPosition>>,
    /// The parcel it stands on.
    parcel: Option<Res<'w, SlAgentParcel>>,
    /// The region it is in.
    regions: Query<'w, 's, &'static SlRegionIdentity, With<SlCurrentRegion>>,
    /// What RLV hides.
    rules: Option<Res<'w, RlvDisplayRules>>,
    /// The agent itself.
    identity: Option<Res<'w, SlIdentity>>,
    /// The agent's groups, for what it may do on their land.
    groups: Option<Res<'w, GroupsModel>>,
    /// Whether it is a god.
    god: Option<Res<'w, AgentGodLevel>>,
}

/// The spot the agent stands on.
#[derive(Debug, Clone, PartialEq)]
struct Spot {
    /// The region's id.
    region_id: Uuid,
    /// The region's name.
    region: String,
    /// The place in it.
    position: (f32, f32, f32),
}

impl AgentPlace<'_, '_> {
    /// Whether RLV lets the location be shown.
    fn is_shown(&self) -> bool {
        self.rules
            .as_ref()
            .is_none_or(|rules| rules.can_show_location())
    }

    /// The spot, once the region and the position are known.
    fn spot(&self) -> Option<Spot> {
        let (_region, position) = self.position.as_ref()?.current()?;
        let identity = self.regions.iter().next()?;
        Some(Spot {
            region_id: identity.0.region_id,
            region: identity.0.sim_name.as_ref()?.to_string(),
            position: (position.x, position.y, position.z),
        })
    }

    /// The parcel, where it is known.
    fn parcel(&self) -> Option<&ParcelInfo> {
        self.parcel.as_ref()?.current.as_ref()
    }

    /// Whether the parcel lets the agent make a landmark. An unknown parcel is
    /// left to the grid.
    fn allows_landmark(&self) -> bool {
        self.god.as_ref().is_some_and(|god| god.is_god())
            || self.parcel().is_none_or(|parcel| {
                allows_landmark(
                    parcel,
                    self.identity
                        .as_ref()
                        .and_then(|identity| identity.agent_id),
                    self.groups.as_deref(),
                )
            })
    }

    /// Whether a landmark can be made here now, as far as it is known: the
    /// location may be shown, and no landmark is of it yet.
    pub(crate) fn takes_landmark(&self, model: &InventoryModel, bodies: &LandmarkBodies) -> bool {
        self.is_shown()
            && self.spot().is_some_and(|spot| {
                landmark_at(model, bodies, spot.region_id, spot.position).is_none()
            })
    }
}

/// Whether `parcel` lets `agent` make a landmark: anyone, or its owner, or who
/// has the power to on a group's land.
fn allows_landmark(
    parcel: &ParcelInfo,
    agent: Option<AgentKey>,
    groups: Option<&GroupsModel>,
) -> bool {
    parcel.flags().contains(ParcelFlags::ALLOW_LANDMARK)
        || match parcel.owner {
            OwnerKey::Agent(owner) => Some(owner) == agent,
            OwnerKey::Group(group) => groups
                .is_some_and(|groups| groups.has_power(group, group_powers::LAND_ALLOW_LANDMARK)),
        }
}

/// What a landmark of `spot` is called: for its parcel, or where that has no
/// name for the region and the position.
fn landmark_name(parcel: Option<&ParcelInfo>, spot: &Spot) -> String {
    let (x, y, z) = spot.position;
    let name = parcel
        .map(|parcel| parcel.name.trim())
        .filter(|name| !name.is_empty())
        .map_or_else(
            || format!("{} ({x:.0}, {y:.0}, {z:.0})", spot.region),
            str::to_owned,
        );
    name.chars().take(NAME_CHARACTERS).collect()
}

/// The window that may be open already, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct OpenForm<'w, 's> {
    /// The window.
    forms: Query<'w, 's, Entity, With<LandmarkForm>>,
    /// What raises it.
    floaters: MessageWriter<'w, FloaterCommand>,
}

/// Take a request in: raise the window that is open, say why there can be no
/// landmark, or start finding out whether there is one.
fn start_landmark(
    mut requests: MessageReader<CreateLandmarkHere>,
    mut creation: ResMut<LandmarkCreation>,
    mut open: OpenForm,
    place: AgentPlace,
    model: Res<InventoryModel>,
    time: Res<Time>,
    mut notify: MessageWriter<ShowNotification>,
) {
    for request in requests.read() {
        if let Some(floater) = open.forms.iter().next() {
            open.floaters.write(FloaterCommand {
                floater,
                op: FloaterOp::BringToFront,
            });
            continue;
        }
        if creation.0.is_some() || !place.is_shown() {
            continue;
        }
        if !place.allows_landmark() {
            notify.write(ShowNotification::new("CannotCreateLandmarkNotOwner"));
            continue;
        }
        let folder = request
            .folder
            .or_else(|| model.folder_by_type(FolderType::Landmark));
        let Some(folder) = folder else {
            warn!("create landmark: the inventory has no Landmarks folder");
            continue;
        };
        creation.0 = Some(Step::Checking {
            folder,
            deadline: time.elapsed_secs_f64() + CHECK_SECONDS,
        });
    }
}

/// Ask the grid for the landmark once it is known that there is none, or when
/// finding out took too long.
fn make_landmark(
    mut creation: ResMut<LandmarkCreation>,
    place: AgentPlace,
    model: Res<InventoryModel>,
    bodies: Res<LandmarkBodies>,
    time: Res<Time>,
    mut commands: MessageWriter<SlCommand>,
    mut notify: MessageWriter<ShowNotification>,
) {
    let now = time.elapsed_secs_f64();
    match creation.0 {
        Some(Step::Checking { folder, deadline }) => {
            let Some(spot) = place.spot() else {
                if now >= deadline {
                    warn!("create landmark: the agent's place is not known");
                    creation.0 = None;
                }
                return;
            };
            if landmark_at(&model, &bodies, spot.region_id, spot.position).is_some() {
                notify.write(ShowNotification::new("LandmarkAlreadyExists"));
                creation.0 = None;
                return;
            }
            if now < deadline && !landmarks_known(&model, &bodies) {
                return;
            }
            commands.write(SlCommand(Command::CreateInventoryItem(NewInventoryItem {
                folder_id: folder,
                next_owner_mask: Permissions::ALL,
                asset_type: AssetType::Landmark,
                inv_type: InventoryType::Landmark,
                name: landmark_name(place.parcel(), &spot),
                ..NewInventoryItem::default()
            })));
            creation.0 = Some(Step::Creating {
                folder,
                deadline: now + CREATE_SECONDS,
            });
        }
        Some(Step::Creating { deadline, .. }) if now >= deadline => {
            warn!("create landmark: the grid made none");
            creation.0 = None;
        }
        Some(Step::Creating { .. }) | None => {}
    }
}

// ---------------------------------------------------------------------------
// The window.
// ---------------------------------------------------------------------------

/// The window's landmark and controls, on its root.
#[derive(Component, Debug)]
struct LandmarkForm {
    /// The landmark as the grid made it.
    item: InventoryItem,
    /// Whether the inventory has listed it yet.
    listed: bool,
    /// The name field.
    name: Entity,
    /// The notes field.
    notes: Entity,
    /// The folder combo.
    folder: Entity,
    /// The folders it offers, in its order.
    folders: Vec<InventoryFolderKey>,
}

/// What a button does.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum FormButton {
    /// Make a folder and pick it.
    NewFolder,
    /// Save and close.
    Ok,
    /// Delete the landmark and close.
    Cancel,
}

impl FormButton {
    /// The Fluent key of its caption.
    const fn label_key(self) -> &'static str {
        match self {
            Self::NewFolder => "create-landmark-new-folder",
            Self::Ok => "create-landmark-ok",
            Self::Cancel => "create-landmark-cancel",
        }
    }

    /// The action it writes, which is also its node-name tail.
    const fn action(self) -> &'static str {
        match self {
            Self::NewFolder => "new-folder",
            Self::Ok => "ok",
            Self::Cancel => "cancel",
        }
    }
}

/// The window's [`FloaterSpec`] (`floater_create_landmark.xml`): neither the
/// X nor a minimize, since the landmark is to be kept or not.
#[must_use]
pub fn create_landmark_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: CREATE_LANDMARK_FLOATER_ID,
        title: "Create Landmark".to_owned(),
        position: Vec2::new(480.0, 240.0),
        default_size: None,
        min_size: None,
        dock_host: None,
        caps: FloaterCaps {
            resizable: false,
            minimizable: false,
            closable: false,
            dockable: false,
        },
    }
}

/// The controls [`spawn_form`] made.
struct FormNodes {
    /// The name field.
    name: Entity,
    /// The notes field.
    notes: Entity,
    /// The folder combo.
    folder: Entity,
}

/// Build the content, showing `name` and `notes` and offering `folders`, the
/// one at `active` picked. Shared with the specimen.
fn spawn_form(
    commands: &mut Commands,
    parent: Entity,
    font_size: f32,
    texts: (&str, &str),
    folders: &[String],
    active: usize,
) -> FormNodes {
    let (name, notes) = texts;
    let body = commands
        .spawn((
            Node {
                padding: UiRect::all(Val::Px(8.0)),
                ..column(Val::Px(6.0))
            },
            Name::new("create-landmark:content"),
            ChildOf(parent),
        ))
        .id();
    let line = |commands: &mut Commands, key: &'static str| {
        ui_spawn::spawn_labeled_row(
            commands,
            body,
            LabeledRowSpec::new(UiLabel::key(key))
                .label_color(LABEL_COLOR)
                .font_size(font_size)
                .label_min_width(Val::Px(90.0)),
        )
        .row
    };
    let field = |commands: &mut Commands, parent, element, initial: &str, tab_index, most| {
        spawn_text_input(
            commands,
            parent,
            &TextInputSpec {
                initial: initial.to_owned(),
                font_size,
                width_glyphs: 28.0,
                tab_index,
                max_characters: Some(most),
                ..TextInputSpec::new(element, TextInputKind::Line)
            },
        )
    };
    let name_row = line(commands, "create-landmark-name");
    let name = field(
        commands,
        name_row,
        "create-landmark-name",
        name,
        0,
        NAME_CHARACTERS,
    );
    let folder_row = line(commands, "create-landmark-folder");
    let folder = spawn_combo(
        commands,
        folder_row,
        &ComboSpec {
            element: "create-landmark-folder",
            labels: folders,
            active,
            tab_index: 1,
            font_size,
            translate_labels: false,
        },
    );
    spawn_form_button(commands, folder_row, FormButton::NewFolder, 2, font_size);
    let notes_row = line(commands, "create-landmark-notes");
    let notes = field(
        commands,
        notes_row,
        "create-landmark-notes",
        notes,
        3,
        NOTES_CHARACTERS,
    );
    let buttons = commands
        .spawn((
            Node {
                justify_content: JustifyContent::End,
                ..row(Val::Px(8.0))
            },
            Name::new("create-landmark:buttons"),
            ChildOf(body),
        ))
        .id();
    spawn_form_button(commands, buttons, FormButton::Ok, 4, font_size);
    spawn_form_button(commands, buttons, FormButton::Cancel, 5, font_size);
    FormNodes {
        name,
        notes,
        folder,
    }
}

/// Spawn one of the window's buttons.
fn spawn_form_button(
    commands: &mut Commands,
    parent: Entity,
    button: FormButton,
    tab_index: i32,
    font_size: f32,
) {
    let spawned = ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(
            UiLabel::key(button.label_key()),
            format!("create-landmark-{}:button", button.action()),
        )
        .tab_index(tab_index)
        .label_color(LABEL_COLOR)
        .font_size(font_size)
        .no_wrap(),
    );
    commands
        .entity(spawned.button)
        .insert(button)
        .observe(on_form_button);
}

/// The window as the gallery shows it.
pub fn spawn_create_landmark_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: ElementCx,
) -> Entity {
    let _nodes = spawn_form(
        commands,
        parent,
        cx.font_size,
        (
            &cx.text("Sample Beach House"),
            &cx.text("Sunset view by the pier"),
        ),
        &[cx.text("Landmarks"), cx.text("Favorites bar")],
        0,
    );
    parent
}

/// Open the window on the landmark the grid made.
fn open_form(
    mut events: MessageReader<SlEvent>,
    mut creation: ResMut<LandmarkCreation>,
    mut floaters: KeyedFloaters,
    model: Res<InventoryModel>,
    translator: Translator,
    mut commands: Commands,
) {
    for event in events.read() {
        let Some(Step::Creating { folder, .. }) = creation.0 else {
            continue;
        };
        let SlSessionEvent::InventoryItemCreated { item, .. } = &event.0 else {
            continue;
        };
        if i32::from(item.item_type) != AssetType::Landmark.to_code() || item.folder_id != folder {
            continue;
        }
        creation.0 = None;
        let opened = floaters.open(
            create_landmark_floater_spec(),
            FloaterKey::subject(&item.item_id),
        );
        let KeyedFloaterOpen::Spawned(handle) = opened else {
            continue;
        };
        commands
            .entity(handle.title_text)
            .insert(Translated::new("create-landmark-title"));
        let (folders, labels) = folder_choices(&model, &translator);
        let active = folders
            .iter()
            .position(|known| *known == item.folder_id)
            .unwrap_or(0);
        let nodes = spawn_form(
            &mut commands,
            handle.content,
            FONT_SIZE,
            (&item.name, &item.description),
            &labels,
            active,
        );
        commands.entity(handle.root).insert(LandmarkForm {
            item: item.clone(),
            listed: false,
            name: nodes.name,
            notes: nodes.notes,
            folder: nodes.folder,
            folders,
        });
    }
}

/// The folders a landmark can be filed in, and their names.
pub(crate) fn folder_choices(
    model: &InventoryModel,
    translator: &Translator,
) -> (Vec<InventoryFolderKey>, Vec<String>) {
    filing_folders(
        model,
        &translator.get("places-folder-landmarks"),
        &translator.get("places-folder-favorites"),
    )
    .into_iter()
    .unzip()
}

/// A press on one of the window's buttons.
fn on_form_button(
    mut press: On<PointerPress>,
    buttons: Query<&FormButton>,
    actions: Option<ResMut<Messages<UiAction>>>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    if let (Ok(button), Some(mut actions)) = (buttons.get(press.entity), actions) {
        press.propagate(false);
        actions.write(UiAction {
            element: ELEMENT,
            action: button.action(),
        });
    }
}

/// What saves `form`, its fields now reading `name` and `notes` and `folder`
/// being picked: what to send now, the move to another folder or else the
/// update of a changed name or description, and the item whose update has to
/// wait for the move ([`LateSaves`]). A blank name keeps the old one.
fn save_commands(
    form: &LandmarkForm,
    name: &str,
    notes: &str,
    folder: InventoryFolderKey,
) -> (Option<Command>, Option<InventoryItem>) {
    let mut item = form.item.clone();
    let name = name.trim();
    if !name.is_empty() {
        name.clone_into(&mut item.name);
    }
    notes.trim().clone_into(&mut item.description);
    let changed = item != form.item;
    if folder == form.item.folder_id {
        return (changed.then(|| update_command(item)), None);
    }
    let moved = Command::MoveInventoryItem {
        item_id: item.item_id,
        folder_id: folder,
        new_name: String::new(),
    };
    item.folder_id = folder;
    (Some(moved), changed.then_some(item))
}

/// The command that writes the name and description of `item`.
fn update_command(item: InventoryItem) -> Command {
    Command::UpdateInventoryItem {
        item: Box::new(item),
        transaction_id: TransactionId::from(Uuid::nil()),
    }
}

/// The landmarks whose name and notes are saved once the grid says it has
/// moved them.
///
/// The two do not go at once: the move travels over UDP and the update, on
/// Second Life, over HTTP, and the grid's word of the move tells the item as
/// it was then. Arriving after the update's answer, it would put the old name
/// back into the inventory shown.
#[derive(Resource, Debug, Default)]
struct LateSaves(Vec<LateSave>);

/// One of [`LateSaves`].
#[derive(Debug)]
struct LateSave {
    /// The landmark as it is to be, in its new folder.
    item: InventoryItem,
    /// When it is saved even without a word from the grid.
    deadline: f64,
}

/// Save the names and notes of the landmarks the grid has moved.
fn finish_saves(
    mut events: MessageReader<SlEvent>,
    mut saves: ResMut<LateSaves>,
    time: Res<Time>,
    mut commands: MessageWriter<SlCommand>,
) {
    let mut moved: Vec<InventoryKey> = Vec::new();
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::InventoryBulkUpdate { items, .. } => {
                moved.extend(items.iter().map(|item| item.item_id));
            }
            SlSessionEvent::LoggedOut | SlSessionEvent::Disconnected(_) => {
                saves.0.clear();
            }
            _other => {}
        }
    }
    if saves.0.is_empty() {
        return;
    }
    let now = time.elapsed_secs_f64();
    for save in saves.0.extract_if(.., |save| {
        moved.contains(&save.item.item_id) || now >= save.deadline
    }) {
        let folder = save.item.folder_id;
        commands.write(SlCommand(update_command(save.item)));
        query_folder_page(folder, &mut commands);
    }
}

/// The window and what its controls read, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct FormReads<'w, 's> {
    /// The window.
    forms: Query<'w, 's, (Entity, &'static LandmarkForm)>,
    /// Its fields.
    fields: Query<'w, 's, &'static EditableText>,
    /// Its folder combo.
    combos: Query<'w, 's, &'static ComboSelection>,
    /// What is saved after a move.
    saves: ResMut<'w, LateSaves>,
    /// The clock its deadline is by.
    time: Res<'w, Time>,
}

impl FormReads<'_, '_> {
    /// What `field` holds.
    fn text(&self, field: Entity) -> String {
        self.fields
            .get(field)
            .map(|field| field.value().to_string())
            .unwrap_or_default()
    }

    /// The folder picked, the landmark's own where none is.
    fn folder(&self, form: &LandmarkForm) -> InventoryFolderKey {
        self.combos
            .get(form.folder)
            .ok()
            .and_then(|combo| form.folders.get(combo.active).copied())
            .unwrap_or(form.item.folder_id)
    }
}

/// Carry out the window's buttons.
fn handle_form_actions(
    mut actions: MessageReader<UiAction>,
    mut reads: FormReads,
    model: Res<InventoryModel>,
    mut new_folder: ResMut<NewLandmarkFolder>,
    mut commands: MessageWriter<SlCommand>,
    mut floaters: MessageWriter<FloaterCommand>,
    mut notify: MessageWriter<ShowNotification>,
) {
    for action in actions.read() {
        if action.element != ELEMENT {
            continue;
        }
        let Some((floater, form)) = reads.forms.iter().next() else {
            continue;
        };
        match action.action {
            "new-folder" => {
                if let Some(parent) = model.folder_by_type(FolderType::Landmark) {
                    new_folder.ask(FolderAsker::Form, parent, &mut notify);
                }
                continue;
            }
            "ok" => {
                let folder = reads.folder(form);
                let (save, late) = save_commands(
                    form,
                    &reads.text(form.name),
                    &reads.text(form.notes),
                    folder,
                );
                if let Some(save) = save {
                    commands.write(SlCommand(save));
                    query_folder_page(form.item.folder_id, &mut commands);
                    if folder != form.item.folder_id {
                        query_folder_page(folder, &mut commands);
                    }
                }
                if let Some(item) = late {
                    let deadline = reads.time.elapsed_secs_f64() + MOVE_SECONDS;
                    reads.saves.0.push(LateSave { item, deadline });
                }
            }
            // To the Trash rather than deleted, as OpenSim ignores the delete
            // of anything but a link where `AllowDelete` is off.
            "cancel" => {
                let discard = match model.folder_by_type(FolderType::Trash) {
                    Some(trash) => {
                        query_folder_page(trash, &mut commands);
                        Command::MoveInventoryItem {
                            item_id: form.item.item_id,
                            folder_id: trash,
                            new_name: String::new(),
                        }
                    }
                    None => Command::RemoveInventoryItems(vec![form.item.item_id]),
                };
                commands.write(SlCommand(discard));
                query_folder_page(form.item.folder_id, &mut commands);
            }
            _other => continue,
        }
        floaters.write(FloaterCommand {
            floater,
            op: FloaterOp::CloseNow,
        });
    }
}

/// Whether the landmark `item`, last seen in `folder`, was moved or deleted
/// elsewhere. `listed` says whether the inventory has shown it before.
fn has_left(
    model: &InventoryModel,
    item: InventoryKey,
    folder: InventoryFolderKey,
    listed: bool,
) -> bool {
    model
        .find_item(item)
        .map_or(listed, |found| found.folder_id != folder)
}

/// Close the window when its landmark is moved or deleted elsewhere, as there
/// is nothing left to name and file.
fn close_stale_form(
    mut forms: Query<(Entity, &mut LandmarkForm)>,
    model: Res<InventoryModel>,
    mut floaters: MessageWriter<FloaterCommand>,
) {
    if !model.is_changed() {
        return;
    }
    for (floater, mut form) in &mut forms {
        if has_left(&model, form.item.item_id, form.item.folder_id, form.listed) {
            floaters.write(FloaterCommand {
                floater,
                op: FloaterOp::CloseNow,
            });
        } else if !form.listed && model.find_item(form.item.item_id).is_some() {
            form.listed = true;
        }
    }
}

// ---------------------------------------------------------------------------
// New folders.
// ---------------------------------------------------------------------------

/// Who asked for a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FolderAsker {
    /// The Create Landmark window.
    Form,
    /// The Places window.
    Places,
}

/// The folder for landmarks being made, one at a time.
#[derive(Resource, Debug, Default)]
pub(crate) struct NewLandmarkFolder {
    /// Whose prompt for a name is open, and the folder it goes in.
    asked: Option<(FolderAsker, InventoryFolderKey)>,
    /// Who waits for the grid to make one, under the id its create named.
    creating: Option<(FolderAsker, InventoryFolderKey)>,
}

impl NewLandmarkFolder {
    /// Ask for the name of a folder to make in `parent`. The prompt replaces
    /// one that is still open.
    pub(crate) fn ask(
        &mut self,
        asker: FolderAsker,
        parent: InventoryFolderKey,
        notify: &mut MessageWriter<ShowNotification>,
    ) {
        self.asked = Some((asker, parent));
        notify.write(ShowNotification::new(NEW_FOLDER.name()));
    }
}

/// A folder for landmarks was made.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LandmarkFolderMade {
    /// Who asked for it.
    pub(crate) asker: FolderAsker,
    /// The folder.
    pub(crate) folder: InventoryFolderKey,
}

/// Ask the grid for the folder a prompt named, and tell when it is made —
/// which on Second Life is under an id of the grid's own.
fn make_folder(
    mut responses: MessageReader<NotificationResponse>,
    mut events: MessageReader<SlEvent>,
    mut new_folder: ResMut<NewLandmarkFolder>,
    mut model: ResMut<InventoryModel>,
    mut commands: MessageWriter<SlCommand>,
    mut made: MessageWriter<LandmarkFolderMade>,
) {
    for response in responses.read() {
        if !response.is_for(NEW_FOLDER) {
            continue;
        }
        let name = response.input.as_deref().unwrap_or_default().trim();
        // A prompt that was replaced is answered as cancelled; only an OK
        // takes the question with it.
        if response.answer(NEW_FOLDER) != Some(OkCancel::Ok) || name.is_empty() {
            continue;
        }
        let Some((asker, parent_id)) = new_folder.asked.take() else {
            continue;
        };
        let requested = InventoryFolderKey::from(Uuid::new_v4());
        new_folder.creating = Some((asker, requested));
        commands.write(SlCommand(Command::CreateInventoryFolder {
            folder_id: requested,
            parent_id,
            folder_type: FolderType::None,
            name: name.to_owned(),
        }));
    }
    for event in events.read() {
        if let SlSessionEvent::InventoryFolderCreated { requested, folder } = &event.0
            && let Some((asker, wanted)) = new_folder.creating
            && wanted == *requested
        {
            new_folder.creating = None;
            merge_created_folder(&mut model, folder);
            commands.write(SlCommand(Command::QueryInventoryFolders));
            made.write(LandmarkFolderMade {
                asker,
                folder: folder.folder_id,
            });
        }
    }
}

/// Offer the folder made for the window, and pick it.
fn pick_made_folder(
    mut made: MessageReader<LandmarkFolderMade>,
    mut forms: Query<&mut LandmarkForm>,
    mut combos: Query<&mut ComboSelection>,
    model: Res<InventoryModel>,
    translator: Translator,
    mut options: MessageWriter<SetComboOptions>,
) {
    for folder in made.read() {
        if folder.asker != FolderAsker::Form {
            continue;
        }
        for mut form in &mut forms {
            let (folders, labels) = folder_choices(&model, &translator);
            options.write(SetComboOptions::new(form.folder, labels));
            if let Some(active) = folders.iter().position(|known| *known == folder.folder)
                && let Ok(mut combo) = combos.get_mut(form.folder)
            {
                combo.active = active;
            }
            form.folders = folders;
        }
    }
}

/// Forget what is being made when the session ends, and close the window.
fn forget_creation(
    mut events: MessageReader<SlEvent>,
    mut creation: ResMut<LandmarkCreation>,
    mut new_folder: ResMut<NewLandmarkFolder>,
    forms: Query<Entity, With<LandmarkForm>>,
    mut floaters: MessageWriter<FloaterCommand>,
) {
    let ended = events.read().any(|event| {
        matches!(
            event.0,
            SlSessionEvent::LoggedOut | SlSessionEvent::Disconnected(_)
        )
    });
    if ended {
        creation.0 = None;
        *new_folder = NewLandmarkFolder::default();
        floaters.write_batch(forms.iter().map(|floater| FloaterCommand {
            floater,
            op: FloaterOp::CloseNow,
        }));
    }
}

/// Makes landmarks, and the window that names and files them.
#[derive(Debug, Clone, Copy, Default)]
pub struct CreateLandmarkPlugin;

impl Plugin for CreateLandmarkPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LandmarkCreation>()
            .init_resource::<LateSaves>()
            .init_resource::<LandmarkBodies>()
            .init_resource::<NewLandmarkFolder>()
            .init_resource::<InventoryModel>()
            .add_message::<CreateLandmarkHere>()
            .add_message::<LandmarkFolderMade>()
            .add_message::<UiAction>()
            .add_message::<FloaterCommand>()
            .add_message::<SetComboOptions>()
            .add_message::<SlCommand>()
            .add_message::<SlEvent>()
            .add_message::<ShowNotification>()
            .add_message::<NotificationResponse>()
            .add_systems(
                Update,
                (
                    forget_creation,
                    start_landmark,
                    make_landmark,
                    // After the manager's command pass, so that the press that
                    // led here does not raise its own window over this one.
                    open_form.after(FloaterSystems::Commands),
                    make_folder.after(InventoryIngest),
                    pick_made_folder,
                    handle_form_actions,
                    finish_saves,
                    close_stale_form,
                )
                    .chain(),
            );
    }
}

#[cfg(test)]
mod tests;
