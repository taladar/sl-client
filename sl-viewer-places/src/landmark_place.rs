//! Where a landmark points.
//!
//! A landmark's item says nothing of its place. Its asset names a region **id**
//! and a position there; the region's name and its position on the grid come
//! from the parcel at that spot, which takes two more questions. This module
//! asks them for the actions that need the answer ([`LandmarkRequest`]: show on
//! the map, track, copy the SLurl, make a pick) and for a pick of a place in the
//! teleport history (`PickPlace`), which knows its region but not its parcel.
//! A place that cannot be found is told by `LandmarkLocationUnknown`.
//!
//! It also keeps the landmarks' bodies (`LandmarkBodies`), which is what
//! tells whether there is a landmark of a spot already. They are fetched while
//! the Places window is shown or a landmark is being made, a few at a time.

use std::collections::HashMap;

use bevy::prelude::*;
use sl_client_bevy::{
    AssetKey, AssetType, Command, GlobalCoordinates, InventoryFolderKey, ItemInfo, ParcelDetails,
    ParcelKey, RegionCoordinates, RegionHandle, RegionName, SlCommand, SlEvent, SlSessionEvent,
    Uuid,
};
use sl_viewer_inventory::landmarks::{landmark_home_folders, own_landmarks};
use sl_viewer_notifications::ShowNotification;
use sl_viewer_social::map_tracking::{MapTracking, TrackedLandmark, TrackedPlace};

use crate::clipboard::copy_to_clipboard;
use crate::create_landmark::LandmarkCreation;
use crate::floater::Floater;
use crate::intents::{CreatePick, OpenWorldMap};
use crate::inventory::{InventoryModel, LandmarkAction, LandmarkRequest, request_folder};
use crate::inventory_properties::{LandmarkAsset, parse_landmark};
use crate::places_floater::PLACES_FLOATER_ID;
use crate::ui::UiPanelShown;

/// How long each question may stay unanswered, in seconds.
const ANSWER_SECONDS: f64 = 15.0;

/// How many landmark bodies are asked for at once.
const BODIES_AT_ONCE: usize = 8;

/// The width of a region of the ordinary size, in metres.
const REGION_METERS: f32 = 256.0;

// ---------------------------------------------------------------------------
// SLurls.
// ---------------------------------------------------------------------------

/// The maps-URL SLurl of `position` in the region `region`. Coordinates clamp
/// to the classic 256 m grid (a var-region position past 255 m clamps — the
/// standard SLurl form cannot express it).
#[must_use]
pub fn place_slurl(region: &RegionName, position: (f32, f32, f32)) -> String {
    let (x, y, z) = position;
    sl_types::map::Location::new(
        region.clone(),
        local_coord_u8(x),
        local_coord_u8(y),
        local_coord_u16(z),
    )
    .as_maps_url()
}

/// Clamp a region-local x / y coordinate to the SLurl's `u8` range.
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

/// Clamp an altitude to the SLurl's `u16` range.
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

// ---------------------------------------------------------------------------
// The landmarks' bodies.
// ---------------------------------------------------------------------------

/// The landmarks' asset bodies, by asset.
#[derive(Resource, Debug, Default)]
pub(crate) struct LandmarkBodies {
    /// The ones read. `None` for a body that did not come or cannot be read,
    /// which is not asked for again.
    known: HashMap<Uuid, Option<LandmarkAsset>>,
    /// The ones asked for, and when each is given up.
    asked: HashMap<Uuid, f64>,
}

impl LandmarkBodies {
    /// The body of the landmark asset `asset`, if it was read.
    pub(crate) fn get(&self, asset: Uuid) -> Option<LandmarkAsset> {
        self.known.get(&asset).copied().flatten()
    }

    /// Take the asset body `data` in.
    fn read(&mut self, asset: Uuid, data: &[u8]) {
        self.asked.remove(&asset);
        self.known
            .insert(asset, parse_landmark(&String::from_utf8_lossy(data)));
    }

    /// Give up on `asset`.
    fn fail(&mut self, asset: Uuid) {
        self.asked.remove(&asset);
        self.known.entry(asset).or_insert(None);
    }

    /// Whether every one of `landmarks` was read or given up.
    fn covers(&self, landmarks: &[&ItemInfo]) -> bool {
        landmarks
            .iter()
            .all(|item| self.known.contains_key(&item.asset_id))
    }
}

/// Whether the landmark body `body` is of `position` in the region `region`,
/// to the nearest metre (`LLFetchlLandmarkByPos`).
fn is_of(body: &LandmarkAsset, region: Uuid, position: (f32, f32, f32)) -> bool {
    let rounded = |(x, y, z): (f32, f32, f32)| [x, y, z].map(|part| part.round().to_bits());
    body.region_id == region && rounded(body.position) == rounded(position)
}

/// The landmark there is already of `position` in `region`, as far as the
/// bodies are known.
pub(crate) fn landmark_at<'model>(
    model: &'model InventoryModel,
    bodies: &LandmarkBodies,
    region: Uuid,
    position: (f32, f32, f32),
) -> Option<&'model ItemInfo> {
    own_landmarks(model).into_iter().find(|item| {
        bodies
            .get(item.asset_id)
            .is_some_and(|body| is_of(&body, region, position))
    })
}

/// Whether every landmark kept where landmarks are kept is known, body and
/// all, so that [`landmark_at`] finding none means that there is none.
pub(crate) fn landmarks_known(model: &InventoryModel, bodies: &LandmarkBodies) -> bool {
    let homes = landmark_home_folders(model);
    !homes.is_empty()
        && !homes.iter().any(|folder| model.needs_fetch(*folder))
        && bodies.covers(&own_landmarks(model))
}

/// Fetch the landmarks' folders and bodies while something needs them.
fn fetch_landmarks(
    mut model: ResMut<InventoryModel>,
    mut bodies: ResMut<LandmarkBodies>,
    creation: Res<LandmarkCreation>,
    floaters: Query<(&Floater, Ref<UiPanelShown>)>,
    time: Res<Time>,
    mut commands: MessageWriter<SlCommand>,
) {
    let shown = floaters
        .iter()
        .find(|(floater, _shown)| floater.id == PLACES_FLOATER_ID)
        .map(|(_floater, shown)| (shown.0, shown.is_changed()));
    let (window, opened) = shown.unwrap_or_default();
    if !window && !creation.is_checking() {
        return;
    }
    if !opened && !model.is_changed() && !bodies.is_changed() && !creation.is_changed() {
        return;
    }
    let folders: Vec<InventoryFolderKey> = landmark_home_folders(&model)
        .into_iter()
        .filter(|folder| model.needs_fetch(*folder))
        .collect();
    for folder in folders {
        request_folder(&mut model, folder, &mut commands);
    }
    let free = BODIES_AT_ONCE.saturating_sub(bodies.asked.len());
    if free == 0 {
        return;
    }
    let mut wanted: Vec<Uuid> = own_landmarks(&model)
        .into_iter()
        .map(|item| item.asset_id)
        .filter(|asset| !bodies.known.contains_key(asset) && !bodies.asked.contains_key(asset))
        .collect();
    wanted.sort_unstable();
    wanted.dedup();
    for asset in wanted.into_iter().take(free) {
        let deadline = time.elapsed_secs_f64() + ANSWER_SECONDS;
        bodies.asked.insert(asset, deadline);
        commands.write(fetch_body(asset));
    }
}

/// The question for the body of the landmark asset `asset`.
fn fetch_body(asset: Uuid) -> SlCommand {
    SlCommand(Command::FetchAsset {
        asset_id: AssetKey::from(asset),
        asset_type: AssetType::Landmark,
        byte_range: None,
    })
}

/// Read the landmark bodies that arrive, and give up those that do not.
fn read_bodies(
    mut events: MessageReader<SlEvent>,
    mut bodies: ResMut<LandmarkBodies>,
    time: Res<Time>,
) {
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::AssetReceived(asset) if asset.asset_type == AssetType::Landmark => {
                bodies.read(asset.id, &asset.data);
            }
            SlSessionEvent::AssetTransferFailed {
                asset_id,
                asset_type: AssetType::Landmark,
                ..
            } => bodies.fail(*asset_id),
            _other => {}
        }
    }
    let now = time.elapsed_secs_f64();
    let late: Vec<Uuid> = bodies
        .asked
        .iter()
        .filter(|(_asset, deadline)| now >= **deadline)
        .map(|(asset, _deadline)| *asset)
        .collect();
    for asset in late {
        bodies.fail(asset);
    }
}

// ---------------------------------------------------------------------------
// The questions.
// ---------------------------------------------------------------------------

/// Make a pick of a place whose region is known and whose parcel is not.
#[derive(Message, Debug, Clone, PartialEq)]
pub(crate) struct PickPlace {
    /// The pick's name.
    pub(crate) name: String,
    /// The region.
    pub(crate) region: RegionHandle,
    /// The place in it.
    pub(crate) position: RegionCoordinates,
}

/// What a lookup is waiting for.
#[derive(Debug, Clone, PartialEq)]
enum Stage {
    /// The landmark's body.
    Body(Uuid),
    /// The id of the parcel at a place.
    Parcel {
        /// The region's id, nil where the handle names it.
        region_id: Uuid,
        /// The region's handle, zero where the id names it.
        region_handle: RegionHandle,
        /// The place in it.
        position: RegionCoordinates,
    },
    /// What the parcel is.
    Details {
        /// The parcel.
        parcel: ParcelKey,
        /// The place in its region.
        position: RegionCoordinates,
    },
}

/// A place being looked up.
#[derive(Debug, Clone, PartialEq)]
struct Lookup {
    /// What it waits for.
    stage: Stage,
    /// What to do then.
    action: LandmarkAction,
    /// The landmark's name, which a pick takes.
    name: String,
    /// Its description, likewise.
    description: String,
    /// The landmark itself; `None` for a place in the teleport history.
    landmark: Option<TrackedLandmark>,
    /// When it is given up.
    deadline: f64,
}

/// The places being looked up.
#[derive(Resource, Debug, Default)]
struct Lookups(Vec<Lookup>);

/// The stage after the body `body`, and its question.
const fn ask_parcel(
    region_id: Uuid,
    region_handle: RegionHandle,
    position: RegionCoordinates,
) -> (Stage, SlCommand) {
    (
        Stage::Parcel {
            region_id,
            region_handle,
            position,
        },
        SlCommand(Command::RequestRemoteParcelId {
            location: position,
            region_id,
            region_handle,
        }),
    )
}

/// [`ask_parcel`] of a landmark's body.
const fn ask_parcel_of(body: &LandmarkAsset) -> (Stage, SlCommand) {
    let (x, y, z) = body.position;
    ask_parcel(
        body.region_id,
        RegionHandle::new(0),
        RegionCoordinates::new(x, y, z),
    )
}

/// The place `position` on the grid: in the region the parcel's own anchor is
/// in. In a region larger than the ordinary the anchor may be in another
/// 256 m square than the place, so there it stands for the place itself.
fn on_grid(details: &ParcelDetails, position: &RegionCoordinates) -> GlobalCoordinates {
    if position.x() >= REGION_METERS || position.y() >= REGION_METERS {
        return details.global_position;
    }
    details
        .global_position
        .split()
        .map_or(details.global_position, |(grid, _anchor)| {
            GlobalCoordinates::from_grid_and_region(grid, *position)
        })
}

/// What an answered lookup writes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct LookupOut<'w> {
    /// The wire.
    commands: MessageWriter<'w, SlCommand>,
    /// The world map.
    map: MessageWriter<'w, OpenWorldMap>,
    /// The picks editor.
    picks: MessageWriter<'w, CreatePick>,
    /// The notices.
    notify: MessageWriter<'w, ShowNotification>,
    /// The clipboard, absent on a headless host.
    clipboard: Option<ResMut<'w, Clipboard>>,
    /// What the maps and the beacon track.
    tracking: ResMut<'w, MapTracking>,
}

impl LookupOut<'_> {
    /// Say that a place cannot be found.
    fn unknown(&mut self) {
        self.notify
            .write(ShowNotification::new("LandmarkLocationUnknown"));
    }

    /// Say that the place `lookup` is about cannot be found, and seek the
    /// landmark no longer.
    fn give_up(&mut self, lookup: &Lookup) {
        if lookup.action == LandmarkAction::Track
            && let Some(landmark) = lookup.landmark
        {
            // Something else tracked meanwhile makes the answer moot.
            if self.tracking.seeking() != Some(landmark) {
                return;
            }
            self.tracking.give_up_landmark(landmark.item);
        }
        self.unknown();
    }

    /// Track the place of `lookup` at `global`, under its name.
    fn track(&mut self, lookup: &Lookup, global: &GlobalCoordinates, up: f32) {
        self.tracking.track_place(TrackedPlace {
            east: global.x(),
            north: global.y(),
            up,
            name: lookup.name.clone(),
            landmark: lookup.landmark,
        });
    }

    /// Do what `lookup` was for, at `position` in the parcel `details`.
    fn finish(&mut self, lookup: &Lookup, details: &ParcelDetails, position: &RegionCoordinates) {
        let global = on_grid(details, position);
        match lookup.action {
            LandmarkAction::ShowOnMap => {
                self.track(lookup, &global, position.z());
                self.map.write(OpenWorldMap {
                    east: global.x(),
                    north: global.y(),
                });
            }
            LandmarkAction::Track => {
                if lookup.landmark.is_some() && self.tracking.seeking() == lookup.landmark {
                    self.track(lookup, &global, position.z());
                }
            }
            LandmarkAction::CopySlurl => match details.sim_name.as_ref() {
                Some(region) => self.copy_slurl(&place_slurl(
                    region,
                    (position.x(), position.y(), position.z()),
                )),
                None => self.unknown(),
            },
            LandmarkAction::CreatePick => {
                self.picks.write(CreatePick {
                    name: lookup.name.clone(),
                    description: lookup.description.clone(),
                    parcel_id: details.parcel_id,
                    snapshot_id: details.snapshot_id,
                    position: global,
                });
            }
        }
    }

    /// Put `slurl` on the clipboard and say so.
    fn copy_slurl(&mut self, slurl: &str) {
        tell_copied_slurl(slurl, self.clipboard.as_deref_mut(), &mut self.notify);
    }
}

/// Put `slurl` on the clipboard and say so.
pub(crate) fn tell_copied_slurl(
    slurl: &str,
    clipboard: Option<&mut Clipboard>,
    notify: &mut MessageWriter<ShowNotification>,
) {
    if let Some(clipboard) = clipboard {
        copy_to_clipboard(clipboard, slurl);
        notify.write(ShowNotification::new("CopySLURL").arg("SLURL", slurl));
    }
}

/// Start looking up the places asked about.
fn start_lookups(
    mut landmarks: MessageReader<LandmarkRequest>,
    mut places: MessageReader<PickPlace>,
    bodies: Res<LandmarkBodies>,
    mut lookups: ResMut<Lookups>,
    time: Res<Time>,
    mut commands: MessageWriter<SlCommand>,
) {
    let deadline = time.elapsed_secs_f64() + ANSWER_SECONDS;
    for request in landmarks.read() {
        let asset = request.item.asset_id;
        let (stage, question) = bodies.get(asset).map_or_else(
            || (Stage::Body(asset), fetch_body(asset)),
            |body| ask_parcel_of(&body),
        );
        commands.write(question);
        lookups.0.push(Lookup {
            stage,
            action: request.action,
            name: request.item.name.clone(),
            description: request.item.description.clone(),
            landmark: Some(TrackedLandmark {
                item: request.item.item_id,
                asset: AssetKey::from(asset),
            }),
            deadline,
        });
    }
    for place in places.read() {
        let (stage, question) = ask_parcel(Uuid::nil(), place.region, place.position);
        commands.write(question);
        lookups.0.push(Lookup {
            stage,
            action: LandmarkAction::CreatePick,
            name: place.name.clone(),
            description: String::new(),
            landmark: None,
            deadline,
        });
    }
}

/// Carry the lookups on by the answers that came.
fn advance_lookups(
    mut events: MessageReader<SlEvent>,
    mut lookups: ResMut<Lookups>,
    time: Res<Time>,
    mut out: LookupOut,
) {
    if lookups.0.is_empty() {
        events.clear();
        return;
    }
    let now = time.elapsed_secs_f64();
    for event in events.read() {
        lookups
            .0
            .retain_mut(|lookup| match advance(lookup, &event.0) {
                Advance::Waits => true,
                Advance::Asks(stage, question) => {
                    lookup.stage = stage;
                    lookup.deadline = now + ANSWER_SECONDS;
                    out.commands.write(*question);
                    true
                }
                Advance::Found(details, position) => {
                    out.finish(lookup, details, &position);
                    false
                }
                Advance::Fails => {
                    out.give_up(lookup);
                    false
                }
            });
    }
    lookups.0.retain(|lookup| {
        let waits = now < lookup.deadline;
        if !waits {
            info!("landmark place: no answer to {:?}", lookup.stage);
            out.give_up(lookup);
        }
        waits
    });
}

/// What an event means to a lookup.
enum Advance<'event> {
    /// Nothing.
    Waits,
    /// The next question.
    Asks(Stage, Box<SlCommand>),
    /// The parcel, and the place in its region.
    Found(&'event ParcelDetails, RegionCoordinates),
    /// The place cannot be found.
    Fails,
}

/// What `event` means to `lookup`.
fn advance<'event>(lookup: &Lookup, event: &'event SlSessionEvent) -> Advance<'event> {
    match (&lookup.stage, event) {
        (Stage::Body(wanted), SlSessionEvent::AssetReceived(asset)) if asset.id == *wanted => {
            parse_landmark(&String::from_utf8_lossy(&asset.data)).map_or(Advance::Fails, |body| {
                let (stage, question) = ask_parcel_of(&body);
                Advance::Asks(stage, Box::new(question))
            })
        }
        (Stage::Body(wanted), SlSessionEvent::AssetTransferFailed { asset_id, .. })
            if asset_id == wanted =>
        {
            Advance::Fails
        }
        (
            Stage::Parcel {
                region_id,
                region_handle,
                position,
            },
            SlSessionEvent::RemoteParcelId {
                parcel_id,
                location,
                region_id: answered_id,
                region_handle: answered_handle,
            },
        ) if region_id == answered_id
            && region_handle == answered_handle
            && position == location =>
        {
            if parcel_id.uuid().is_nil() {
                return Advance::Fails;
            }
            Advance::Asks(
                Stage::Details {
                    parcel: *parcel_id,
                    position: *position,
                },
                Box::new(SlCommand(Command::RequestParcelInfo {
                    parcel_id: *parcel_id,
                })),
            )
        }
        (Stage::Details { parcel, position }, SlSessionEvent::ParcelDetails(details))
            if details.parcel_id == *parcel =>
        {
            Advance::Found(details, *position)
        }
        _unrelated => Advance::Waits,
    }
}

/// Forget what is being asked when the session ends; the bodies stay, as an
/// asset never changes.
fn forget_lookups(
    mut events: MessageReader<SlEvent>,
    mut lookups: ResMut<Lookups>,
    mut bodies: ResMut<LandmarkBodies>,
) {
    let ended = events.read().any(|event| {
        matches!(
            event.0,
            SlSessionEvent::LoggedOut | SlSessionEvent::Disconnected(_)
        )
    });
    if ended {
        lookups.0.clear();
        bodies.asked.clear();
        // What another avatar was refused may be there for the next.
        bodies.known.retain(|_asset, body| body.is_some());
    }
}

/// The landmarks' bodies and places.
#[derive(Debug, Clone, Copy, Default)]
pub struct LandmarkPlacePlugin;

impl Plugin for LandmarkPlacePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LandmarkBodies>()
            .init_resource::<LandmarkCreation>()
            .init_resource::<Lookups>()
            .init_resource::<InventoryModel>()
            .init_resource::<MapTracking>()
            .add_message::<SlEvent>()
            .add_message::<SlCommand>()
            .add_message::<LandmarkRequest>()
            .add_message::<PickPlace>()
            .add_message::<OpenWorldMap>()
            .add_message::<CreatePick>()
            .add_message::<ShowNotification>()
            .add_systems(
                Update,
                (
                    forget_lookups,
                    read_bodies,
                    fetch_landmarks,
                    advance_lookups,
                    start_lookups,
                )
                    .chain(),
            );
    }
}

/// Lets a test say which bodies are known.
#[cfg(test)]
impl LandmarkBodies {
    /// The bodies known to be `known`.
    pub(crate) fn of(known: impl IntoIterator<Item = (Uuid, LandmarkAsset)>) -> Self {
        Self {
            known: known
                .into_iter()
                .map(|(asset, body)| (asset, Some(body)))
                .collect(),
            asked: HashMap::new(),
        }
    }
}

#[cfg(test)]
mod tests;
