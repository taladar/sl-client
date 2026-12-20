//! The **About Landmark** floater (`viewer-about-landmark-floater`): the full
//! detail view for a landmark inventory item — the destination region's name
//! and coordinates, the destination parcel's name / description / snapshot /
//! maturity / owner / traffic, a copyable SLURL, editable item title / notes,
//! and the Teleport / Show on Map / Copy SLURL buttons. Opened by the
//! inventory context menu's
//! **About Landmark** entry and by **Open** on a landmark
//! ([`crate::inventory_properties`] forwards its Landmark previews here), and
//! by a click on a landmark **embedded in a notecard** — which is shown, with
//! its Teleport button, but not editable, since it is not an item of the
//! agent's inventory.
//!
//! # Data flow
//!
//! The landmark asset body only carries the destination's region **id** and
//! region-local position, so the details resolve in three async steps, each
//! folded into the floater in place:
//!
//! 1. `FetchAsset` (landmark) → [`parse_landmark`] → region id + local
//!    position (the region line's fallback shows these raw).
//! 2. `RequestRemoteParcelId` (the `RemoteParcelRequest` capability) resolves
//!    region id + position → the grid-wide parcel id.
//! 3. `RequestParcelInfo` (`ParcelInfoRequest`) resolves the parcel id → a
//!    `ParcelInfoReply` carrying the region **name**, parcel name /
//!    description / snapshot / flags / owner / traffic — everything else the
//!    floater shows.
//!
//! The floater's chrome is spawned once at startup; the content column is
//! rebuilt per open (the picker-list pattern) and every later async update
//! mutates the built nodes in place — nothing is despawned per data update.
//!
//! Reference (Firestorm, read-only): `llpanellandmarkinfo.cpp`,
//! `llpanelplaceinfo.cpp`, `llfloatercreatelandmark.cpp`,
//! `llremoteparcelrequest.cpp`.

use crate::skin_palette::SkinPalette;
use bevy::input_focus::InputFocus;
use bevy::prelude::*;
use bevy::text::EditableText;
use sl_client_bevy::{
    AgentKey, AssetKey, AssetType, Command, GroupKey, InventoryKey, ItemInfo, Maturity, OwnerKey,
    ParcelDetails, ParcelKey, RegionCoordinates, RegionHandle, RegionName, SlCommand, SlEvent,
    SlIdentity, SlSessionEvent, TextureKey, Uuid,
};

use crate::clipboard::copy_to_clipboard;
use crate::floater::{
    Floater, FloaterCaps, FloaterKey, FloaterSpec, FloaterSystems, KeyedFloaterOpen, KeyedFloaters,
    host_floater,
};
use crate::i18n::{Translated, Translator};
use crate::intents::NotecardSource;
use crate::intents::OpenWorldMap;
use crate::inventory::OpenAboutLandmark;
use crate::inventory_properties::{
    LandmarkAsset, format_unix_date, parse_landmark, send_item_update,
};
use crate::name_revisions::NameRevisions;
use crate::social::GroupsModel;
use crate::ui::{column, row};
use crate::ui_font::UiFont;
use crate::ui_spawn::{self, ButtonSpec, LabeledRowSpec, UiLabel};
use crate::ui_text::set_node_text;
use crate::world_api::AvatarState;
use crate::world_api::rlv_gate::RlvGate;
use crate::world_api::ui_texture::{PendingUiTexture, UiTexturePlugin};
use bevy_flair::style::components::ClassList;
use sl_viewer_ui_core::skin::{IMAGE_WELL_CLASS, text_role};

/// The floater's font size, in logical pixels.
const ABOUT_FONT_SIZE: f32 = 14.0;

/// The value / label colour.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// A dimmer secondary label.
const DIM_LABEL_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// The parcel snapshot's box, matching the profile snapshot's 16:9.
const SNAPSHOT_SIZE: Vec2 = Vec2::new(272.0, 153.0);

/// The parcel description block's width, in logical pixels.
const DESCRIPTION_WIDTH: f32 = 420.0;

/// How long a parcel resolve may stay unanswered before the floater shows
/// "(parcel details unavailable)", in seconds.
const RESOLVE_TIMEOUT_SECONDS: f64 = 10.0;

// ---------------------------------------------------------------------------
// Messages.
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Resources.
// ---------------------------------------------------------------------------

/// One About Landmark window's entities — a component on the window, since the
/// floater opens per landmark ([`FloaterKey`]): its content column and the
/// value nodes the async updates write into.
#[derive(Component)]
struct AboutLandmarkUi {
    /// The rebuilt-per-open content column.
    content: Entity,
    /// The title text node (set to the item's name on open).
    title_text: Entity,
    /// The parcel snapshot's image box.
    snapshot_box: Option<Entity>,
    /// The snapshot box's placeholder label ("(loading)" / "(no image)").
    snapshot_label: Option<Entity>,
    /// The region line's value node (`SimName (x, y, z)`).
    region_text: Option<Entity>,
    /// The parcel name's value node.
    parcel_text: Option<Entity>,
    /// The parcel description's text node.
    description_text: Option<Entity>,
    /// The maturity rating's value node.
    maturity_text: Option<Entity>,
    /// The parcel owner's value node.
    owner_text: Option<Entity>,
    /// The traffic (dwell) value node.
    traffic_text: Option<Entity>,
    /// The area value node.
    area_text: Option<Entity>,
    /// The item creator's value node.
    creator_text: Option<Entity>,
    /// The SLURL value node.
    slurl_text: Option<Entity>,
    /// The item title editor (`None` when the item is not editable).
    name_field: Option<Entity>,
    /// The item notes editor (`None` when the item is not editable).
    notes_field: Option<Entity>,
}

/// The floater's live state: the shown item, the parsed landmark, and the
/// parcel resolve's progress.
///
/// # Correlation
///
/// [`SlSessionEvent::RemoteParcelId`] carries the **question it answers** — the
/// location and region the resolve asked about — alongside the parcel id. The
/// grid's own reply does not: it is a bare `{ parcel_id }`, and the runtime
/// stamps the question it held across the POST back into it. So a window
/// recognises its own answer by what it asked, and windows resolve
/// concurrently: two landmarks open at once neither wait on each other nor risk
/// taking each other's parcel.
///
/// This used to be serialised — one request in flight, the reply belonging to
/// the window at the head of a queue — which was correct but made one
/// unanswered request stall every window behind it for the timeout.
#[derive(Component, Debug, Default)]
struct AboutLandmarkState {
    /// The item shown (as last received / edited).
    item: Option<ItemInfo>,
    /// The parsed landmark asset, once fetched.
    landmark: Option<LandmarkAsset>,
    /// The landmark asset awaited from `FetchAsset`.
    pending_asset: Option<Uuid>,
    /// Whether a `RemoteParcelRequest` reply is awaited.
    awaiting_remote: bool,
    /// The resolved grid-wide parcel id, once known.
    parcel_id: Option<ParcelKey>,
    /// The resolved parcel details, once received.
    details: Option<ParcelDetails>,
    /// The absolute time (seconds) after which the resolve is abandoned.
    deadline: Option<f64>,
    /// The copyable SLURL, once the region name is known.
    slurl: Option<String>,
}

// ---------------------------------------------------------------------------
// Plugin.
// ---------------------------------------------------------------------------

/// Wires the About Landmark floater: the open message, the resolve chain, the
/// name refreshes, and the title / notes editing. The snapshot box is filled in
/// by the shared UI-texture poll.
#[derive(Debug)]
pub struct AboutLandmarkPlugin;

impl Plugin for AboutLandmarkPlugin {
    /// Register the message and the systems.
    ///
    /// Nothing spawns at `Startup`: a window exists only while a landmark is
    /// open, so `open_about_landmark` spawns the instance and builds it.
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<UiTexturePlugin>() {
            app.add_plugins(UiTexturePlugin);
        }
        app.add_message::<OpenAboutLandmark>().add_systems(
            Update,
            (
                // After the manager's command pass — see `FloaterSystems`:
                // the inventory row that opens a landmark also raises the
                // window it sits in, and the later raise wins.
                open_about_landmark.after(FloaterSystems::Commands),
                (
                    ingest_landmark_asset,
                    ingest_parcel_replies,
                    expire_resolve,
                    refresh_names,
                    commit_landmark_edits,
                )
                    .chain()
                    .run_if(any_with_component::<AboutLandmarkState>),
            )
                .chain(),
        );
    }
}

/// The about landmark floater's [`FloaterSpec`] — shared with the `FLOATERS`
/// registry, so the swept window is the one the viewer spawns.
#[must_use]
pub fn about_landmark_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: "about-landmark",
        title: "About Landmark".to_owned(),
        position: Vec2::new(420.0, 110.0),
        default_size: None,
        min_size: None,
        dock_host: None,
        caps: FloaterCaps {
            resizable: false,
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// The [`FloaterKey`] of the window showing the landmark `item` — one window
/// per landmark, keyed by its inventory id. A subject key, so nothing is
/// persisted.
///
/// A landmark **embedded in a notecard** is keyed by the notecard (and the prim
/// holding it) too: its item id is the one it had when it was dropped in, which
/// may well be the id of the resident's own inventory landmark it was made
/// from, and the two are different windows — one editable, one not.
fn landmark_key(item: InventoryKey, notecard: Option<NotecardSource>) -> FloaterKey {
    match notecard {
        None => FloaterKey::subject(&item),
        Some(source) => {
            let holder = source
                .object_id()
                .map_or_else(String::new, |object| object.to_string());
            FloaterKey::subject(&format!("{holder}/{}/{item}", source.item_id()))
        }
    }
}

// ---------------------------------------------------------------------------
// Open: rebuild the content column on an item.
// ---------------------------------------------------------------------------

/// The name sources a landmark window renders through, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): our own agent, the avatar
/// mirror the owner line resolves in, and the translator.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct LandmarkNames<'w> {
    /// Our own agent, for the "you own this" line.
    identity: Res<'w, SlIdentity>,
    /// The avatar mirror, for the owner's name.
    avatars: Res<'w, AvatarState>,
    /// The translator, for the rendered labels.
    translator: Translator<'w>,
}

/// The content nodes a landmark window is rebuilt through, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the children a re-open tears
/// down, and the texts the rebuilt content writes.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct LandmarkContent<'w, 's> {
    /// The content's children, torn down on a re-open.
    children: Query<'w, 's, &'static Children>,
    /// The texts the rebuilt content writes.
    texts: Query<'w, 's, &'static mut Text>,
}

/// The landmark a window shows, and whether it is an item of the agent's own
/// inventory (rather than one read out of a notecard) — which is what decides
/// whether its title and notes are editable.
#[derive(Debug, Clone, Copy)]
struct LandmarkSubject<'a> {
    /// The landmark item.
    item: &'a ItemInfo,
    /// Whether it is in the agent's inventory.
    in_inventory: bool,
}

/// The name sources one landmark's content is rendered from, borrowed as one
/// struct: our own agent, the avatar mirror and the translator.
#[derive(Clone, Copy)]
struct LandmarkRefs<'a, 't> {
    /// Our own agent, for the "you own this" line.
    identity: &'a SlIdentity,
    /// The avatar mirror, for the owner's name.
    avatars: &'a AvatarState,
    /// The translator, for the rendered labels.
    translator: &'a Translator<'t>,
}

/// The same for a parcel reply's repaint: the avatar and group rosters the owner
/// line resolves in, and the translator.
#[derive(Clone, Copy)]
struct DetailRefs<'a, 't> {
    /// The avatar mirror, for a resident owner.
    avatars: &'a AvatarState,
    /// The group roster, for a deeded parcel.
    groups: &'a GroupsModel,
    /// The translator, for the rendered labels.
    translator: &'a Translator<'t>,
}

/// What a parcel reply repaints a landmark window through, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the avatar and group
/// rosters the owner line resolves in, and the translator.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct LandmarkReplyNames<'w> {
    /// The avatar mirror, for a resident owner.
    avatars: Res<'w, AvatarState>,
    /// The group roster, for a deeded parcel.
    groups: Res<'w, GroupsModel>,
    /// The translator, for the rendered labels.
    translator: Translator<'w>,
}

/// Rebuild and show the floater on the last open request: tear the old
/// content down, spawn the row skeleton seeded with the item-side values and
/// "(loading)" placeholders, and start the landmark asset fetch.
fn open_about_landmark(
    mut opens: MessageReader<OpenAboutLandmark>,
    mut floaters: KeyedFloaters,
    mut windows: Query<(&mut AboutLandmarkState, &mut AboutLandmarkUi)>,
    names: LandmarkNames,
    content: LandmarkContent,
    mut commands: Commands,
    mut sl_commands: MessageWriter<SlCommand>,
) {
    let LandmarkNames {
        identity,
        avatars,
        translator,
    } = names;
    let LandmarkContent {
        children,
        mut texts,
    } = content;
    for open in opens.read().cloned() {
        let item = open.item;
        // Only a landmark in the agent's own inventory has a title and notes
        // the agent may edit; one read out of a notecard is shown, not owned.
        let in_inventory = open.notecard.is_none();
        let opened = floaters.open(
            about_landmark_floater_spec(),
            landmark_key(item.item_id, open.notecard),
        );
        match opened {
            KeyedFloaterOpen::Spawned(handle) => {
                commands
                    .entity(handle.title_text)
                    .insert(Translated::new("about-landmark-title"));
                let filled = fill_landmark_content(
                    &mut commands,
                    handle.content,
                    handle.title_text,
                    LandmarkSubject {
                        item: &item,
                        in_inventory,
                    },
                    LandmarkRefs {
                        identity: &identity,
                        avatars: &avatars,
                        translator: &translator,
                    },
                    &mut texts,
                    &mut sl_commands,
                );
                commands.entity(handle.root).insert(filled);
            }
            KeyedFloaterOpen::Existing(window) => {
                let Ok((mut state, mut ui)) = windows.get_mut(window) else {
                    continue;
                };
                // A discrete re-open: tear the old content down and rebuild.
                if let Ok(existing) = children.get(ui.content) {
                    for child in existing.iter().collect::<Vec<_>>() {
                        commands.entity(child).despawn();
                    }
                }
                let (fresh_state, fresh_ui) = fill_landmark_content(
                    &mut commands,
                    ui.content,
                    ui.title_text,
                    LandmarkSubject {
                        item: &item,
                        in_inventory,
                    },
                    LandmarkRefs {
                        identity: &identity,
                        avatars: &avatars,
                        translator: &translator,
                    },
                    &mut texts,
                    &mut sl_commands,
                );
                *state = fresh_state;
                *ui = fresh_ui;
            }
        }
    }
}

/// Build one landmark window's content under `content` and return the state and
/// handles it produced — the same body for a window just spawned and for one
/// being re-opened on another landmark.
fn fill_landmark_content(
    commands: &mut Commands,
    content: Entity,
    title_text: Entity,
    subject: LandmarkSubject<'_>,
    refs: LandmarkRefs<'_, '_>,
    texts: &mut Query<&mut Text>,
    sl_commands: &mut MessageWriter<SlCommand>,
) -> (AboutLandmarkState, AboutLandmarkUi) {
    let LandmarkSubject { item, in_inventory } = subject;
    let LandmarkRefs {
        identity,
        avatars,
        translator,
    } = refs;
    // The window's title is the landmark's own name.
    if let Ok(mut text) = texts.get_mut(title_text) {
        item.name.clone_into(&mut text.0);
    }
    let editable = in_inventory
        && matches!(item.owner, OwnerKey::Agent(agent) if Some(agent) == identity.agent_id);
    let loading = translator.get("about-landmark-loading");
    // Every destination row reads "(loading)" until its resolve step lands.
    let seed = LandmarkSeed {
        name: item.name.clone(),
        notes: item.description.clone(),
        snapshot: loading.clone(),
        region: loading.clone(),
        parcel: loading.clone(),
        description: String::new(),
        maturity: loading.clone(),
        owner: loading.clone(),
        traffic: loading.clone(),
        area: loading.clone(),
        creator: avatars.label_text(item.creator_id),
        acquired: format_unix_date(i64::from(item.creation_date)),
        slurl: loading,
    };
    let nodes = spawn_landmark_content(
        commands,
        content,
        ABOUT_FONT_SIZE,
        item.asset_id,
        editable,
        seed,
    );
    if avatars.name_of(item.creator_id).is_none() {
        sl_commands.write(SlCommand(Command::RequestAvatarNames(vec![
            item.creator_id,
        ])));
    }

    // The window's state starts fresh for this landmark, and the chain starts
    // with the asset fetch.
    let state = AboutLandmarkState {
        item: Some(item.clone()),
        pending_asset: Some(item.asset_id),
        ..AboutLandmarkState::default()
    };
    sl_commands.write(SlCommand(Command::FetchAsset {
        asset_id: AssetKey::from(item.asset_id),
        asset_type: AssetType::Landmark,
        byte_range: None,
    }));

    (
        state,
        AboutLandmarkUi {
            content,
            title_text,
            snapshot_box: Some(nodes.snapshot_box),
            snapshot_label: Some(nodes.snapshot_label),
            region_text: Some(nodes.region_text),
            parcel_text: Some(nodes.parcel_text),
            description_text: Some(nodes.description_text),
            maturity_text: Some(nodes.maturity_text),
            owner_text: Some(nodes.owner_text),
            traffic_text: Some(nodes.traffic_text),
            area_text: Some(nodes.area_text),
            creator_text: Some(nodes.creator_text),
            slurl_text: Some(nodes.slurl_text),
            name_field: nodes.name_field,
            notes_field: nodes.notes_field,
        },
    )
}

/// The text each value row of a landmark window is spawned showing — the live
/// open seeds "(loading)" placeholders, the gallery specimen a resolved parcel.
#[derive(Debug)]
struct LandmarkSeed {
    /// The item's name (the title row, or its editor's initial text).
    name: String,
    /// The item's description (the notes row, or its editor's initial text).
    notes: String,
    /// The snapshot box's placeholder label.
    snapshot: String,
    /// The region line.
    region: String,
    /// The parcel name.
    parcel: String,
    /// The parcel description.
    description: String,
    /// The maturity rating.
    maturity: String,
    /// The parcel owner.
    owner: String,
    /// The traffic (dwell).
    traffic: String,
    /// The area.
    area: String,
    /// The item's creator.
    creator: String,
    /// The item's acquired date.
    acquired: String,
    /// The SLURL.
    slurl: String,
}

/// The nodes [`spawn_landmark_content`] built that the async updates write
/// into.
#[derive(Debug)]
struct LandmarkNodes {
    /// The parcel snapshot's image box.
    snapshot_box: Entity,
    /// The snapshot box's placeholder label.
    snapshot_label: Entity,
    /// The region line's value node.
    region_text: Entity,
    /// The parcel name's value node.
    parcel_text: Entity,
    /// The parcel description's text node.
    description_text: Entity,
    /// The maturity rating's value node.
    maturity_text: Entity,
    /// The parcel owner's value node.
    owner_text: Entity,
    /// The traffic (dwell) value node.
    traffic_text: Entity,
    /// The area value node.
    area_text: Entity,
    /// The item creator's value node.
    creator_text: Entity,
    /// The SLURL value node.
    slurl_text: Entity,
    /// The item title editor (`None` when the item is not editable).
    name_field: Option<Entity>,
    /// The item notes editor (`None` when the item is not editable).
    notes_field: Option<Entity>,
}

/// Spawn a landmark window's rows under `content` at `font_size`, each value
/// showing its `seed` text, the Teleport button aimed at the landmark asset
/// `asset_id`: the snapshot box, the title / notes (editors when
/// `editable`), the destination rows, the item-side rows, the SLURL and the
/// Teleport / Show on Map / Copy SLURL row. Shared by the live window and its
/// specimen.
fn spawn_landmark_content(
    commands: &mut Commands,
    content: Entity,
    font_size: f32,
    asset_id: Uuid,
    editable: bool,
    seed: LandmarkSeed,
) -> LandmarkNodes {
    // Snapshot box.
    let snapshot_box = commands
        .spawn((
            Node {
                width: Val::Px(SNAPSHOT_SIZE.x),
                height: Val::Px(SNAPSHOT_SIZE.y),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.35)),
            ClassList::new_with_classes([IMAGE_WELL_CLASS]),
            ChildOf(content),
        ))
        .id();
    let snapshot_label = commands
        .spawn((
            Text::new(seed.snapshot),
            UiFont::Sans.at(font_size),
            text_role(DIM_LABEL_COLOR),
            ChildOf(snapshot_box),
        ))
        .id();

    // Title / notes: editable for the item's owner, plain values otherwise.
    let name_row = spawn_labeled_row(commands, content, "about-landmark-name", font_size);
    let name_field = editable.then(|| {
        crate::ui_text_input::spawn_text_input(
            commands,
            name_row,
            &crate::ui_text_input::TextInputSpec {
                initial: seed.name.clone(),
                font_size,
                width_glyphs: 24.0,
                tab_index: 1,
                max_characters: Some(63),
                ..crate::ui_text_input::TextInputSpec::new(
                    "about-landmark-name",
                    crate::ui_text_input::TextInputKind::Line,
                )
            },
        )
    });
    if !editable {
        spawn_value(commands, name_row, seed.name, LABEL_COLOR, font_size);
    }
    let notes_row = spawn_labeled_row(commands, content, "about-landmark-notes", font_size);
    let notes_field = editable.then(|| {
        crate::ui_text_input::spawn_text_input(
            commands,
            notes_row,
            &crate::ui_text_input::TextInputSpec {
                initial: seed.notes.clone(),
                font_size,
                width_glyphs: 24.0,
                tab_index: 2,
                max_characters: Some(127),
                ..crate::ui_text_input::TextInputSpec::new(
                    "about-landmark-notes",
                    crate::ui_text_input::TextInputKind::Line,
                )
            },
        )
    });
    if !editable {
        spawn_value(commands, notes_row, seed.notes, LABEL_COLOR, font_size);
    }

    // The destination rows.
    let region_row = spawn_labeled_row(commands, content, "about-landmark-region", font_size);
    let region_text = spawn_value(commands, region_row, seed.region, LABEL_COLOR, font_size);
    let parcel_row = spawn_labeled_row(commands, content, "about-landmark-parcel", font_size);
    let parcel_text = spawn_value(commands, parcel_row, seed.parcel, LABEL_COLOR, font_size);
    let description_column = commands
        .spawn((
            Node {
                max_width: Val::Px(DESCRIPTION_WIDTH),
                ..column(Val::Px(2.0))
            },
            ChildOf(content),
        ))
        .id();
    // The text node itself, not its column: the column has no `Text`, so a
    // repaint addressed to it would land nowhere.
    let description_text = commands
        .spawn((
            Text::new(seed.description),
            UiFont::Sans.at(font_size),
            text_role(DIM_LABEL_COLOR),
            ChildOf(description_column),
        ))
        .id();
    let maturity_row = spawn_labeled_row(commands, content, "about-landmark-maturity", font_size);
    let maturity_text = spawn_value(
        commands,
        maturity_row,
        seed.maturity,
        LABEL_COLOR,
        font_size,
    );
    let owner_row = spawn_labeled_row(commands, content, "about-landmark-owner", font_size);
    let owner_text = spawn_value(commands, owner_row, seed.owner, LABEL_COLOR, font_size);
    let traffic_row = spawn_labeled_row(commands, content, "about-landmark-traffic", font_size);
    let traffic_text = spawn_value(commands, traffic_row, seed.traffic, LABEL_COLOR, font_size);
    let area_row = spawn_labeled_row(commands, content, "about-landmark-area", font_size);
    let area_text = spawn_value(commands, area_row, seed.area, LABEL_COLOR, font_size);

    // Item-side rows: creator and acquired date.
    let creator_row = spawn_labeled_row(commands, content, "about-landmark-creator", font_size);
    let creator_text = spawn_value(
        commands,
        creator_row,
        seed.creator,
        DIM_LABEL_COLOR,
        font_size,
    );
    let acquired_row = spawn_labeled_row(commands, content, "about-landmark-acquired", font_size);
    spawn_value(
        commands,
        acquired_row,
        seed.acquired,
        DIM_LABEL_COLOR,
        font_size,
    );

    // SLURL row: fills once the region name resolves.
    let slurl_row = spawn_labeled_row(commands, content, "about-landmark-slurl", font_size);
    let slurl_text = spawn_value(commands, slurl_row, seed.slurl, DIM_LABEL_COLOR, font_size);

    // Buttons: Teleport (works off the asset id alone) and Copy SLURL (a
    // no-op until the SLURL resolves — the row above shows the state).
    let buttons = commands
        .spawn((
            Node {
                ..row(Val::Px(8.0))
            },
            ChildOf(content),
        ))
        .id();
    let teleport = spawn_button(commands, buttons, "landmark-teleport", 3, font_size);
    commands.entity(teleport).observe(
        move |press: On<PointerPress>,
              mut commands: MessageWriter<SlCommand>,
              rlv: RlvGate,
              mut world: Commands| {
            if press.button == PointerButton::Primary && rlv.check_landmark_teleport(&mut world) {
                commands.write(SlCommand(Command::TeleportViaLandmark {
                    landmark: Some(AssetKey::from(asset_id)),
                }));
            }
        },
    );
    // Show on Map: the parcel's anchor in global metres, which only the
    // resolved details carry — so the button waits on the same chain the SLURL
    // row shows the state of.
    let show_on_map = spawn_button(
        commands,
        buttons,
        "about-landmark-show-on-map",
        4,
        font_size,
    );
    commands.entity(show_on_map).observe(
        |press: On<PointerPress>,
         parents: Query<&ChildOf>,
         floaters: Query<(Entity, &Floater)>,
         windows: Query<&AboutLandmarkState>,
         mut world_map: MessageWriter<OpenWorldMap>| {
            if press.button != PointerButton::Primary {
                return;
            }
            // Centre the map on *this* window's parcel: with two landmarks
            // open, the button belongs to the one it sits in.
            let Some(window) = host_floater(press.entity, &parents, &floaters) else {
                return;
            };
            if let Ok(state) = windows.get(window)
                && let Some(details) = state.details.as_ref()
            {
                world_map.write(OpenWorldMap {
                    east: details.global_position.x(),
                    north: details.global_position.y(),
                });
            }
        },
    );
    let copy = spawn_button(commands, buttons, "about-landmark-copy-slurl", 5, font_size);
    commands.entity(copy).observe(
        |press: On<PointerPress>,
         parents: Query<&ChildOf>,
         floaters: Query<(Entity, &Floater)>,
         windows: Query<&AboutLandmarkState>,
         mut clipboard: ResMut<Clipboard>| {
            if press.button != PointerButton::Primary {
                return;
            }
            // Copy *this* window's SLURL: with two landmarks open, the button
            // belongs to the one it sits in.
            let Some(window) = host_floater(press.entity, &parents, &floaters) else {
                return;
            };
            if let Ok(state) = windows.get(window)
                && let Some(slurl) = state.slurl.as_deref()
            {
                copy_to_clipboard(&mut clipboard, slurl);
            }
        },
    );

    LandmarkNodes {
        snapshot_box,
        snapshot_label,
        region_text,
        parcel_text,
        description_text,
        maturity_text,
        owner_text,
        traffic_text,
        area_text,
        creator_text,
        slurl_text,
        name_field,
        notes_field,
    }
}

// ---------------------------------------------------------------------------
// Gallery specimen.
// ---------------------------------------------------------------------------

/// The About Landmark window's gallery / `ui_test` specimen: the live content,
/// built by the same `spawn_landmark_content` the viewer's window is, for a
/// landmark the agent owns (so the title / notes are the editors) whose parcel
/// has resolved. The values are written with the live `region_line`,
/// `landmark_slurl`, `maturity_key` and [`format_unix_date`], the way
/// `apply_details` paints a reply.
pub fn spawn_about_landmark_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: crate::ui_element::ElementCx,
) -> Entity {
    // The Show on Map / Copy SLURL observers name these; a host without the
    // viewer's plugins (the gallery) would fail their parameter validation on
    // a click. With them present the press finds no landmark state and does
    // nothing, which is what a specimen's button should do.
    commands.queue(crate::clipboard::init_private_clipboard);
    commands.init_resource::<Messages<OpenWorldMap>>();
    // A transformed sample may not be a valid region name; the region line
    // then shows its id fallback, and the SLURL stays blank, as live.
    let region = RegionName::try_new(cx.text("Sample Region")).ok();
    let position = (128.0, 96.0, 23.0);
    let seed = LandmarkSeed {
        name: cx.text("Sample Beach House"),
        notes: cx.text("Sunset view, rez zone by the pier"),
        snapshot: String::new(),
        region: region_line(region.as_ref(), Uuid::nil(), position),
        parcel: cx.text("Test Parcel"),
        description: cx.text("A quiet beach parcel with a public sandbox by the water."),
        maturity: String::new(),
        owner: cx.text("Sample Resident"),
        traffic: format!("{:.0}", 1234.0_f32),
        area: 4096.to_string(),
        creator: cx.text("Example Creator"),
        acquired: format_unix_date(1_700_000_000),
        slurl: region
            .as_ref()
            .map(|name| landmark_slurl(name, position))
            .unwrap_or_default(),
    };
    let nodes = spawn_landmark_content(commands, parent, cx.font_size, Uuid::nil(), true, seed);
    commands
        .entity(nodes.maturity_text)
        .insert(Translated::new(maturity_key(Maturity::Mature)));
    commands
        .entity(nodes.snapshot_label)
        .insert(Translated::new("about-landmark-no-image"));
    parent
}

// ---------------------------------------------------------------------------
// The resolve chain.
// ---------------------------------------------------------------------------

/// Fold the fetched landmark asset in: show the raw region id + position as
/// the region line's fallback and fire the `RemoteParcelRequest` resolve.
fn ingest_landmark_asset(
    mut events: MessageReader<SlEvent>,
    mut windows: Query<(Entity, &mut AboutLandmarkState, &AboutLandmarkUi)>,
    translator: Translator,
    time: Res<Time>,
    mut texts: Query<&mut Text>,
    mut sl_commands: MessageWriter<SlCommand>,
) {
    // Collected once and replayed per window: a reader is consumed by the first
    // pass over it, so with two landmarks open the second would see nothing.
    let frame: Vec<&SlEvent> = events.read().collect();
    if frame.is_empty() {
        return;
    }
    for (_window, mut state, ui) in &mut windows {
        for event in &frame {
            let SlSessionEvent::AssetReceived(asset) = &event.0 else {
                continue;
            };
            if state.pending_asset != Some(asset.id) {
                continue;
            }
            state.pending_asset = None;
            let text = String::from_utf8_lossy(&asset.data).into_owned();
            let Some(landmark) = parse_landmark(&text) else {
                set_node_text(
                    &mut texts,
                    ui.region_text,
                    &translator.get("about-landmark-unreadable"),
                );
                continue;
            };
            set_node_text(
                &mut texts,
                ui.region_text,
                &region_line(None, landmark.region_id, landmark.position),
            );
            state.landmark = Some(landmark);
            state.awaiting_remote = true;
            // Asked immediately, with no queue in the way: the reply names the
            // location and region it answers, so this window will recognise its
            // own however many other resolves are in flight.
            let (x, y, z) = landmark.position;
            sl_commands.write(SlCommand(Command::RequestRemoteParcelId {
                location: RegionCoordinates::new(x, y, z),
                region_id: landmark.region_id,
                region_handle: RegionHandle::new(0),
            }));
            state.deadline = Some(time.elapsed_secs_f64() + RESOLVE_TIMEOUT_SECONDS);
        }
    }
}

/// Fold the parcel resolve replies in: a `RemoteParcelId` advances the chain
/// to `RequestParcelInfo`; the matching `ParcelDetails` fills every
/// destination row, the SLURL and the snapshot request.
fn ingest_parcel_replies(
    mut events: MessageReader<SlEvent>,
    mut windows: Query<(Entity, &mut AboutLandmarkState, &AboutLandmarkUi)>,
    names: LandmarkReplyNames,
    time: Res<Time>,
    mut texts: Query<&mut Text>,
    mut sl_commands: MessageWriter<SlCommand>,
    mut commands: Commands,
) {
    let LandmarkReplyNames {
        avatars,
        groups,
        translator,
    } = names;
    let frame: Vec<&SlEvent> = events.read().collect();
    if frame.is_empty() {
        return;
    }
    for event in &frame {
        match &event.0 {
            // The answer names its question — the location and region the
            // resolve asked about — so every window that asked exactly that
            // takes it, and no window that asked something else can. Two
            // landmarks in the same spot are one question answered once; two in
            // different regions never see each other's parcel.
            SlSessionEvent::RemoteParcelId {
                parcel_id,
                location,
                region_id,
                region_handle: _,
            } => {
                let mut asked = false;
                for (_window, mut state, _ui) in &mut windows {
                    if !state.awaiting_remote {
                        continue;
                    }
                    let Some(landmark) = state.landmark else {
                        continue;
                    };
                    let (x, y, z) = landmark.position;
                    if landmark.region_id != *region_id
                        || RegionCoordinates::new(x, y, z) != *location
                    {
                        continue;
                    }
                    state.awaiting_remote = false;
                    state.parcel_id = Some(*parcel_id);
                    state.deadline = Some(time.elapsed_secs_f64() + RESOLVE_TIMEOUT_SECONDS);
                    asked = true;
                }
                // One `ParcelInfoRequest` however many windows the answer
                // reached: the details name their parcel, so the one reply
                // fills all of them.
                if asked {
                    sl_commands.write(SlCommand(Command::RequestParcelInfo {
                        parcel_id: *parcel_id,
                    }));
                }
            }
            // Details, unlike the resolve, name the parcel they are about, so
            // every window waiting on that parcel takes them — two landmarks in
            // one parcel are answered by one reply.
            SlSessionEvent::ParcelDetails(details) => {
                for (_window, mut state, ui) in &mut windows {
                    if state.parcel_id != Some(details.parcel_id) || state.details.is_some() {
                        continue;
                    }
                    state.deadline = None;
                    apply_details(
                        details,
                        &mut state,
                        ui,
                        DetailRefs {
                            avatars: &avatars,
                            groups: &groups,
                            translator: &translator,
                        },
                        &mut texts,
                        &mut sl_commands,
                        &mut commands,
                    );
                    state.details = Some(details.clone());
                }
            }
            _other => {}
        }
    }
}

/// Write a `ParcelDetails` into the floater: every destination row, the
/// SLURL, and the snapshot request.
fn apply_details(
    details: &ParcelDetails,
    state: &mut AboutLandmarkState,
    ui: &AboutLandmarkUi,
    refs: DetailRefs<'_, '_>,
    texts: &mut Query<&mut Text>,
    sl_commands: &mut MessageWriter<SlCommand>,
    commands: &mut Commands,
) {
    let DetailRefs {
        avatars,
        groups,
        translator,
    } = refs;
    let position = state.landmark.map_or((0.0, 0.0, 0.0), |mark| mark.position);
    let region_id = state.landmark.map_or_else(Uuid::nil, |mark| mark.region_id);
    set_node_text(
        texts,
        ui.region_text,
        &region_line(details.sim_name.as_ref(), region_id, position),
    );
    let parcel_name = if details.name.is_empty() {
        translator.get("about-landmark-parcel-unnamed")
    } else {
        details.name.clone()
    };
    set_node_text(texts, ui.parcel_text, &parcel_name);
    set_node_text(texts, ui.description_text, &details.description);
    set_node_text(
        texts,
        ui.maturity_text,
        &translator.get(maturity_key(details.flags.maturity())),
    );
    set_node_text(
        texts,
        ui.owner_text,
        &parcel_owner_label(details, avatars, groups),
    );
    // Ask for the owner's name if unresolved; `refresh_names` rewrites the row
    // when the reply lands.
    if details.flags.is_group_owned() {
        groups.request_name(GroupKey::from(details.owner_id), sl_commands);
    } else if !details.owner_id.is_nil() {
        let owner = AgentKey::from(details.owner_id);
        if avatars.name_of(owner).is_none() {
            sl_commands.write(SlCommand(Command::RequestAvatarNames(vec![owner])));
        }
    }
    set_node_text(texts, ui.traffic_text, &format!("{:.0}", details.dwell));
    set_node_text(texts, ui.area_text, &details.actual_area.to_string());
    // The SLURL uses the landmark's own saved position (the reference
    // behaviour), not the parcel anchor.
    if let Some(name) = details.sim_name.as_ref() {
        let slurl = landmark_slurl(name, position);
        set_node_text(texts, ui.slurl_text, &slurl);
        state.slurl = Some(slurl);
    }
    // Snapshot through the shared texture pipeline; a parcel without one
    // labels the box instead.
    let snapshot = details
        .snapshot_id
        .filter(|key| *key != TextureKey::from(Uuid::nil()));
    match (snapshot, ui.snapshot_box) {
        (Some(key), Some(node)) => {
            commands
                .entity(node)
                .insert(PendingUiTexture::over_placeholder(key));
        }
        _no_snapshot => {
            set_node_text(
                texts,
                ui.snapshot_label,
                &translator.get("about-landmark-no-image"),
            );
        }
    }
}

/// Rewrite the creator / parcel-owner rows when the avatar / group name
/// caches change, so a name requested at open / details time fills in.
fn refresh_names(
    windows: Query<(&AboutLandmarkState, &AboutLandmarkUi)>,
    avatars: Res<AvatarState>,
    groups: Res<GroupsModel>,
    mut built: Local<NameRevisions>,
    mut texts: Query<&mut Text>,
) {
    if !built.advance(NameRevisions::read(&avatars, &groups)) {
        return;
    }
    for (state, ui) in &windows {
        if let Some(item) = state.item.as_ref() {
            set_node_text(
                &mut texts,
                ui.creator_text,
                &avatars.label_text(item.creator_id),
            );
        }
        if let Some(details) = state.details.as_ref() {
            set_node_text(
                &mut texts,
                ui.owner_text,
                &parcel_owner_label(details, &avatars, &groups),
            );
        }
    }
}

/// `Enter` in the title / notes fields commits the pending edits as one
/// `UpdateInventoryItem` and renames the floater title.
fn commit_landmark_edits(
    keyboard: Res<ButtonInput<KeyCode>>,
    focus: Res<InputFocus>,
    mut windows: Query<(&mut AboutLandmarkState, &AboutLandmarkUi)>,
    fields: Query<&EditableText>,
    mut texts: Query<&mut Text>,
    mut sl_commands: MessageWriter<SlCommand>,
) {
    if !keyboard.just_pressed(KeyCode::Enter) {
        return;
    }
    // The commit belongs to the window whose field holds the keyboard — with
    // two landmarks open, Enter must save the one being typed in.
    let focused = focus.get();
    let Some((mut state, ui)) = windows.iter_mut().find(|(_state, ui)| {
        [ui.name_field, ui.notes_field]
            .into_iter()
            .flatten()
            .any(|field| Some(field) == focused)
    }) else {
        return;
    };
    let Some(mut item) = state.item.clone() else {
        return;
    };
    let read = |entity: Option<Entity>| {
        entity
            .and_then(|field| fields.get(field).ok())
            .map(|field| field.value().to_string())
    };
    if let Some(name) = read(ui.name_field) {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            trimmed.clone_into(&mut item.name);
        }
    }
    if let Some(notes) = read(ui.notes_field) {
        notes.trim().clone_into(&mut item.description);
    }
    send_item_update(&item, &mut sl_commands);
    if let Ok(mut text) = texts.get_mut(ui.title_text) {
        item.name.clone_into(&mut text.0);
    }
    state.item = Some(item);
}

/// Show "(parcel details unavailable)" when a resolve step stays unanswered
/// past its deadline (a missing / failing capability, a lost reply). The
/// asset-derived rows, Teleport and the title / notes editing keep working.
fn expire_resolve(
    mut windows: Query<(Entity, &mut AboutLandmarkState, &AboutLandmarkUi)>,
    translator: Translator,
    time: Res<Time>,
    mut texts: Query<&mut Text>,
) {
    for (_window, mut state, ui) in &mut windows {
        let Some(deadline) = state.deadline else {
            continue;
        };
        if time.elapsed_secs_f64() < deadline {
            continue;
        }
        state.deadline = None;
        state.awaiting_remote = false;
        // Only this window gives up: with the answers correlated there is no
        // shared slot for an unanswered request to hold.
        info!("about landmark: parcel resolve timed out");
        set_node_text(
            &mut texts,
            ui.parcel_text,
            &translator.get("about-landmark-unavailable"),
        );
    }
}

// ---------------------------------------------------------------------------
// Spawn / write helpers.
// ---------------------------------------------------------------------------

/// A labelled row: the translated label leading, the caller's value after.
fn spawn_labeled_row(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    font_size: f32,
) -> Entity {
    ui_spawn::spawn_labeled_row(
        commands,
        parent,
        LabeledRowSpec::new(UiLabel::key(label_key))
            .label_color(DIM_LABEL_COLOR)
            .font_size(font_size)
            .label_min_width(Val::Px(90.0)),
    )
    .row
}

/// A plain value label, returning its text entity for in-place updates.
fn spawn_value(
    commands: &mut Commands,
    parent: Entity,
    value: String,
    color: Color,
    font_size: f32,
) -> Entity {
    commands
        .spawn((
            Text::new(value),
            UiFont::Sans.at(font_size),
            text_role(color),
            ChildOf(parent),
        ))
        .id()
}

/// A bordered translated button.
fn spawn_button(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    tab_index: i32,
    font_size: f32,
) -> Entity {
    ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(
            UiLabel::key(label_key),
            format!("about-landmark:{label_key}"),
        )
        .tab_index(tab_index)
        .label_color(LABEL_COLOR)
        .font_size(font_size),
    )
    .button
}

/// The parcel owner's display label: the group / agent name per the reply's
/// group-owned flag, falling back to the raw id while unresolved.
fn parcel_owner_label(
    details: &ParcelDetails,
    avatars: &AvatarState,
    groups: &GroupsModel,
) -> String {
    if details.owner_id.is_nil() {
        return String::new();
    }
    if details.flags.is_group_owned() {
        let group = GroupKey::from(details.owner_id);
        groups
            .group_name(group)
            .map_or_else(|| format!("({group})"), str::to_owned)
    } else {
        avatars.label_text(AgentKey::from(details.owner_id))
    }
}

// ---------------------------------------------------------------------------
// Pure helpers.
// ---------------------------------------------------------------------------

/// The Fluent key for a parcel listing's maturity rating. A listing is rated
/// one of three ways — a flags byte with neither rating bit is general — so
/// the last arm is only there for the type.
const fn maturity_key(maturity: Maturity) -> &'static str {
    match maturity {
        Maturity::Adult => "about-landmark-maturity-adult",
        Maturity::Mature => "about-landmark-maturity-mature",
        _ => "about-landmark-maturity-pg",
    }
}

/// The region line: `Name (x, y, z)` once the region name is known, the raw
/// region id otherwise (the asset-only fallback).
fn region_line(
    sim_name: Option<&RegionName>,
    region_id: Uuid,
    position: (f32, f32, f32),
) -> String {
    let (x, y, z) = position;
    let coords = format!("({x:.0}, {y:.0}, {z:.0})");
    match sim_name {
        Some(name) => format!("{name} {coords}"),
        None => format!("{region_id} {coords}"),
    }
}

/// The landmark's maps-URL SLURL, from the resolved region name and the
/// landmark's own saved position. Coordinates clamp to the classic 256 m
/// SLURL grid (a var-region position past 255 m clamps — the standard SLURL
/// form cannot express it).
fn landmark_slurl(sim_name: &RegionName, position: (f32, f32, f32)) -> String {
    let (x, y, z) = position;
    sl_types::map::Location::new(
        sim_name.clone(),
        local_coord_u8(x),
        local_coord_u8(y),
        local_coord_u16(z),
    )
    .as_maps_url()
}

/// Clamp a region-local x / y coordinate to the SLURL's `u8` range.
const fn local_coord_u8(value: f32) -> u8 {
    let clamped = value.round().clamp(0.0, 255.0);
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to [0, 255] just above"
    )]
    let out = clamped as u8;
    out
}

/// Clamp an altitude to the SLURL's `u16` range.
const fn local_coord_u16(value: f32) -> u16 {
    let clamped = value.round().clamp(0.0, 4095.0);
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to [0, 4095] just above"
    )]
    let out = clamped as u16;
    out
}

#[cfg(test)]
mod tests {
    use super::{landmark_slurl, maturity_key, parcel_owner_label, region_line};
    use crate::social::GroupsModel;
    use crate::world_api::{AvatarState, NameAlias};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, DisplayName, GroupKey, ParcelDetails, ParcelListingFlags, RegionName, Uuid,
    };

    /// The owner row shows the name the rest of the viewer shows — the display
    /// name, and the user's own pseudonym over it — not the grid's legacy name
    /// (`viewer-audit-display-name-accessor-sweep`).
    #[test]
    fn the_owner_row_shows_the_display_name() {
        let owner = Uuid::from_u128(0x4d);
        let agent = AgentKey::from(owner);
        let details = ParcelDetails {
            owner_id: owner,
            // Not group-owned, so the avatar cache answers.
            flags: ParcelListingFlags::NONE,
            ..ParcelDetails::default()
        };
        let groups = GroupsModel::default();
        let mut avatars = AvatarState::default();
        avatars.seed_name_fields(
            agent,
            Some("Ida".to_owned()),
            Some("Vector".to_owned()),
            None,
        );
        assert_eq!(
            parcel_owner_label(&details, &avatars, &groups),
            "Ida Vector"
        );

        assert!(avatars.merge_display_name_record(&DisplayName {
            id: agent,
            username: "ida.vector".to_owned(),
            display_name: "Ida the Builder".to_owned(),
            legacy_first_name: "Ida".to_owned(),
            legacy_last_name: "Vector".to_owned(),
            ..DisplayName::default()
        }));
        assert_eq!(
            parcel_owner_label(&details, &avatars, &groups),
            "Ida the Builder"
        );

        avatars.set_name_aliases(
            [(agent, NameAlias::Pseudonym("Landlord".to_owned()))]
                .into_iter()
                .collect(),
        );
        assert_eq!(parcel_owner_label(&details, &avatars, &groups), "Landlord");
    }

    /// The listing's rating picks the label whichever way the grid packed an
    /// adult one (Second Life sets the mature bit beside it, OpenSim does not),
    /// and the other flags do not disturb it.
    #[test]
    fn the_maturity_row_follows_the_listing_flags() {
        let key = |bits: u8| maturity_key(ParcelListingFlags::from_bits(bits).maturity());
        assert_eq!(key(0x00), "about-landmark-maturity-pg");
        assert_eq!(key(0x01), "about-landmark-maturity-mature");
        assert_eq!(key(0x02), "about-landmark-maturity-adult");
        assert_eq!(key(0x03), "about-landmark-maturity-adult");
        // Group-owned and for-sale do not affect the rating.
        assert_eq!(key(0x84), "about-landmark-maturity-pg");
        assert_eq!(key(0x87), "about-landmark-maturity-adult");
    }

    /// A group-owned listing's owner id is a group's: the owner row asks the
    /// groups model, not the avatar cache, and shows the id while unresolved.
    #[test]
    fn a_group_owned_listing_names_a_group() {
        let owner = Uuid::from_u128(0x6e);
        let details = ParcelDetails {
            owner_id: owner,
            // For sale as well: the for-sale bit must not hide the ownership.
            flags: ParcelListingFlags::GROUP_OWNED.union(ParcelListingFlags::FOR_SALE),
            ..ParcelDetails::default()
        };
        let mut avatars = AvatarState::default();
        // An agent of the same id would be the wrong answer.
        avatars.seed_name_fields(
            AgentKey::from(owner),
            Some("Not".to_owned()),
            Some("AGroup".to_owned()),
            None,
        );
        assert_eq!(
            parcel_owner_label(&details, &avatars, &GroupsModel::default()),
            format!("({})", GroupKey::from(owner))
        );
    }

    /// The SLURL uses the maps-URL form, escapes the region name and clamps
    /// out-of-range coordinates.
    #[test]
    fn slurls_format_and_clamp() -> Result<(), sl_types::map::RegionNameError> {
        let name = RegionName::try_new("Da Boom")?;
        assert_eq!(
            landmark_slurl(&name, (128.4, 64.6, 22.0)),
            "https://maps.secondlife.com/secondlife/Da%20Boom/128/65/22"
        );
        assert_eq!(
            landmark_slurl(&name, (999.0, -3.0, 9999.0)),
            "https://maps.secondlife.com/secondlife/Da%20Boom/255/0/4095"
        );
        Ok(())
    }

    /// The region line shows the name once known and the raw id before.
    #[test]
    fn region_line_prefers_the_name() -> Result<(), sl_types::map::RegionNameError> {
        let id = Uuid::from_u128(0x1234);
        assert_eq!(
            region_line(None, id, (12.4, 200.6, 30.0)),
            format!("{id} (12, 201, 30)")
        );
        let name = RegionName::try_new("Default Region")?;
        assert_eq!(
            region_line(Some(&name), id, (12.4, 200.6, 30.0)),
            "Default Region (12, 201, 30)"
        );
        Ok(())
    }

    /// **One window per landmark** (`viewer-keyed-floater-audit`), and the
    /// correlated parcel resolve that lets the windows run concurrently.
    mod instances {
        use super::super::{AboutLandmarkPlugin, AboutLandmarkState, landmark_key};
        use crate::floater::{Floater, FloaterCommand, FloaterOp, FloaterPlugin};
        use crate::inventory::OpenAboutLandmark;
        use crate::social::GroupsModel;
        use crate::ui::UiRoot;
        use crate::world_api::AvatarState;
        use bevy::prelude::*;
        use pretty_assertions::assert_eq;
        use sl_client_bevy::{
            AgentKey, Asset, AssetType, Command, InventoryFolderKey, InventoryKey, InventoryType,
            ItemInfo, OwnerKey, ParcelKey, Permissions5, RegionCoordinates, RegionHandle, SaleInfo,
            SlCommand, SlEvent, SlIdentity, SlSessionEvent, Uuid,
        };

        /// A boxed error so tests use `?` rather than the disallowed
        /// `unwrap` / `expect`.
        type TestError = Box<dyn core::error::Error>;

        /// One landmark inventory item.
        fn landmark(id: u128, name: &str) -> ItemInfo {
            ItemInfo {
                item_id: InventoryKey::from(Uuid::from_u128(id)),
                folder_id: InventoryFolderKey::from(Uuid::from_u128(0x0F)),
                name: name.to_owned(),
                description: String::new(),
                asset_id: Uuid::from_u128(id.wrapping_add(0x1000)),
                asset_type: AssetType::Landmark,
                inv_type: InventoryType::Landmark,
                flags: 0,
                creation_date: 0,
                owner: OwnerKey::Agent(AgentKey::from(Uuid::from_u128(0xA9))),
                last_owner_id: Uuid::from_u128(0),
                creator_id: AgentKey::from(Uuid::from_u128(0)),
                group: None,
                permissions: Permissions5::default(),
                sale: SaleInfo::default(),
            }
        }

        /// An app with the floater manager, this module's plugin, and the world
        /// facts its systems read — no grid, no window.
        fn landmark_app() -> App {
            let mut app = App::new();
            app.add_message::<SlCommand>()
                .add_message::<SlEvent>()
                .add_message::<crate::world_api::BoostTexture>()
                .init_resource::<AvatarState>()
                .init_resource::<GroupsModel>()
                .init_resource::<SlIdentity>()
                .init_resource::<crate::world_api::DecodedTextures>()
                .init_resource::<Assets<Image>>()
                .init_resource::<Time>()
                .init_resource::<UiScale>()
                .init_resource::<ButtonInput<KeyCode>>()
                .init_resource::<bevy::input_focus::InputFocus>()
                .add_plugins((FloaterPlugin, AboutLandmarkPlugin));
            crate::i18n::install_untranslated(&mut app);
            let root = app.world_mut().spawn(Node::default()).id();
            app.insert_resource(UiRoot(root));
            app.update();
            app
        }

        /// Open a landmark the way the inventory row does.
        fn open(app: &mut App, item: &ItemInfo) {
            app.world_mut().write_message(OpenAboutLandmark {
                item: item.clone(),
                notecard: None,
            });
            app.update();
        }

        /// Every live landmark window, as (entity, shown item) pairs.
        fn windows(app: &mut App) -> Vec<(Entity, Option<InventoryKey>)> {
            app.world_mut()
                .query::<(Entity, &AboutLandmarkState)>()
                .iter(app.world())
                .map(|(entity, state)| (entity, state.item.as_ref().map(|item| item.item_id)))
                .collect()
        }

        /// Two landmarks are two windows, each on its own item and keyed by it.
        #[test]
        fn two_landmarks_open_two_windows() -> Result<(), TestError> {
            let (first, second) = (landmark(0xA1, "Home"), landmark(0xB2, "Shop"));
            let mut app = landmark_app();
            open(&mut app, &first);
            open(&mut app, &second);

            let open_windows = windows(&mut app);
            assert_eq!(
                open_windows.len(),
                2,
                "the second landmark reused the first window"
            );
            let world = app.world();
            let keys: Vec<Option<&crate::floater::FloaterKey>> = open_windows
                .iter()
                .map(|(window, _item)| world.get::<Floater>(*window).and_then(Floater::key))
                .collect();
            assert!(keys.contains(&Some(&landmark_key(first.item_id, None))));
            assert!(keys.contains(&Some(&landmark_key(second.item_id, None))));
            Ok(())
        }

        /// A `Landmark version 2` body pointing at `region` at 128/128/25.
        fn landmark_body(region: u128) -> Vec<u8> {
            format!(
                "Landmark version 2\nregion_id {}\nlocal_pos 128 128 25\n",
                Uuid::from_u128(region)
            )
            .into_bytes()
        }

        /// Hand both windows their landmark assets, so both ask their question
        /// on the same frame.
        fn deliver_assets(app: &mut App, items: &[&ItemInfo]) {
            for item in items {
                app.world_mut()
                    .write_message(SlEvent(SlSessionEvent::AssetReceived(Box::new(Asset {
                        id: item.asset_id,
                        asset_type: AssetType::Landmark,
                        data: landmark_body(item.asset_id.as_u128()),
                    }))));
            }
            app.update();
        }

        /// How many `RemoteParcelRequest`s went out on the last frame.
        fn resolves_sent(app: &App) -> usize {
            app.world()
                .resource::<Messages<SlCommand>>()
                .iter_current_update_messages()
                .filter(|command| matches!(command.0, Command::RequestRemoteParcelId { .. }))
                .count()
        }

        /// The destination a landmark body points at, as the resolve asks for
        /// it: `landmark_body` puts the region id in and the position at
        /// 128/128/25.
        fn destination(item: &ItemInfo) -> (Uuid, RegionCoordinates) {
            (
                Uuid::from_u128(item.asset_id.as_u128()),
                RegionCoordinates::new(128.0, 128.0, 25.0),
            )
        }

        /// The answer the capability gives for `item`'s destination, as the
        /// runtime delivers it — the parcel id with the question stamped on.
        fn answer(item: &ItemInfo, parcel: ParcelKey) -> SlEvent {
            let (region_id, location) = destination(item);
            SlEvent(SlSessionEvent::RemoteParcelId {
                parcel_id: parcel,
                location,
                region_id,
                region_handle: RegionHandle::new(0),
            })
        }

        /// The window showing `item`, or an error.
        fn window_for(app: &mut App, item: &ItemInfo) -> Result<Entity, TestError> {
            windows(app)
                .into_iter()
                .find_map(|(window, shown)| (shown == Some(item.item_id)).then_some(window))
                .ok_or_else(|| TestError::from("no window for that landmark"))
        }

        /// **Both windows ask at once.** The answer names its question, so
        /// there is no reason to make one landmark wait on the other — which is
        /// what the old one-at-a-time queue did, for the whole timeout when a
        /// request went unanswered.
        #[test]
        fn parcel_resolves_run_concurrently() -> Result<(), TestError> {
            let (first, second) = (landmark(0xA1, "Home"), landmark(0xB2, "Shop"));
            let mut app = landmark_app();
            open(&mut app, &first);
            open(&mut app, &second);
            deliver_assets(&mut app, &[&first, &second]);

            assert_eq!(
                resolves_sent(&app),
                2,
                "one window is still waiting its turn"
            );
            Ok(())
        }

        /// **An answer reaches the window that asked, whatever order answers
        /// arrive in.** The second landmark is answered first; the correlation
        /// is the only thing that can route it, since arrival order would hand
        /// it to the first window — and a plausible wrong parcel (someone
        /// else's name, owner and traffic) is worse than none.
        #[test]
        fn an_out_of_order_answer_reaches_the_window_that_asked() -> Result<(), TestError> {
            let (first, second) = (landmark(0xA1, "Home"), landmark(0xB2, "Shop"));
            let mut app = landmark_app();
            open(&mut app, &first);
            open(&mut app, &second);
            deliver_assets(&mut app, &[&first, &second]);
            let (first_window, second_window) = (
                window_for(&mut app, &first)?,
                window_for(&mut app, &second)?,
            );

            let second_parcel = ParcelKey::from(Uuid::from_u128(0xC2));
            app.world_mut()
                .write_message(answer(&second, second_parcel));
            app.update();

            assert_eq!(
                app.world()
                    .get::<AboutLandmarkState>(second_window)
                    .ok_or("the second window vanished")?
                    .parcel_id,
                Some(second_parcel),
                "the window that asked did not take its own answer"
            );
            assert_eq!(
                app.world()
                    .get::<AboutLandmarkState>(first_window)
                    .ok_or("the first window vanished")?
                    .parcel_id,
                None,
                "a window took an answer to a question it never asked"
            );

            // And the first window is still resolvable afterwards — nothing
            // about the out-of-order answer consumed its turn.
            let first_parcel = ParcelKey::from(Uuid::from_u128(0xC1));
            app.world_mut().write_message(answer(&first, first_parcel));
            app.update();
            assert_eq!(
                app.world()
                    .get::<AboutLandmarkState>(first_window)
                    .ok_or("the first window vanished")?
                    .parcel_id,
                Some(first_parcel)
            );
            Ok(())
        }

        /// **Two landmarks in the same place are one question.** Both windows
        /// take the answer, and exactly one `ParcelInfoRequest` follows: the
        /// details name their parcel, so one reply fills both.
        #[test]
        fn one_answer_fills_every_window_that_asked_it() -> Result<(), TestError> {
            let first = landmark(0xA1, "Home");
            // A second item whose *asset* is the first's, so both landmarks
            // point at the same region and position.
            let mut second = landmark(0xB2, "Home again");
            second.asset_id = first.asset_id;
            let mut app = landmark_app();
            open(&mut app, &first);
            open(&mut app, &second);
            deliver_assets(&mut app, &[&first]);

            let parcel = ParcelKey::from(Uuid::from_u128(0xC3));
            app.world_mut().write_message(answer(&first, parcel));
            app.update();

            for item in [&first, &second] {
                let window = window_for(&mut app, item)?;
                assert_eq!(
                    app.world()
                        .get::<AboutLandmarkState>(window)
                        .ok_or("a window vanished")?
                        .parcel_id,
                    Some(parcel),
                    "a window waiting on that very parcel did not take the answer"
                );
            }
            assert_eq!(
                app.world()
                    .resource::<Messages<SlCommand>>()
                    .iter_current_update_messages()
                    .filter(|command| matches!(command.0, Command::RequestParcelInfo { .. }))
                    .count(),
                1,
                "the same parcel was asked about once per window"
            );
            Ok(())
        }

        /// Closing one landmark's window leaves the other open.
        #[test]
        fn closing_one_landmark_leaves_the_other() -> Result<(), TestError> {
            let (first, second) = (landmark(0xA1, "Home"), landmark(0xB2, "Shop"));
            let mut app = landmark_app();
            open(&mut app, &first);
            open(&mut app, &second);
            let target = windows(&mut app)
                .into_iter()
                .find_map(|(window, item)| (item == Some(first.item_id)).then_some(window))
                .ok_or("the first landmark has no window")?;

            app.world_mut()
                .resource_mut::<Messages<FloaterCommand>>()
                .write(FloaterCommand {
                    floater: target,
                    op: FloaterOp::Close,
                });
            app.update();

            let left = windows(&mut app);
            assert_eq!(left.len(), 1);
            assert_eq!(
                left.first().and_then(|(_window, item)| *item),
                Some(second.item_id)
            );
            Ok(())
        }
    }
}
