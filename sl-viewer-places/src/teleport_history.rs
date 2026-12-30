//! The **teleport history**: where the agent has been, kept between sessions
//! for each avatar — the reference's `LLTeleportHistoryStorage`.
//!
//! A place is noted at login and after every teleport that arrives, within a
//! region too, and never for a border walked or driven across. It is named for
//! the parcel, or the region where the parcel has no name. Coming back to a
//! place (`SAME_PLACE_METERS`) moves its entry to the front instead of
//! adding another. While RLV hides the location nothing is noted.
//!
//! The Places window lists it ([`history_rows`]) by how many days ago it was,
//! in the time zone picked there ([`HistoryZone`]).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use bevy::prelude::*;
use jiff::ToSpan as _;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};
use sl_client_bevy::{
    GlobalCoordinates, ParcelInfo, RegionCoordinates, RegionHandle, RegionName, SlAgentParcel,
    SlCurrentRegion, SlEvent, SlRegionIdentity, SlSessionEvent,
};
use sl_l10n::CivilDateTime;
use sl_viewer_kit::slt::{current_slt, now_unix};
use sl_viewer_settings::ViewerSettings;

use crate::landmark_place::place_slurl;
use crate::world_api::AgentRegionPosition;
use crate::world_api::rlv::RlvDisplayRules;

/// The file the history is kept in, in the avatar's own directory.
const STORE_FILE: &str = "teleport_history.json";

/// How close two places of one name count as one, in metres
/// (`MAX_GLOBAL_POS_DIFF`).
const SAME_PLACE_METERS: f64 = 5.0;

/// How long an arrival waits before its parcel is read, in seconds: until then
/// the parcel at hand may still be the one just left.
const SETTLE_SECONDS: f64 = 1.0;

/// How long an arrival waits for its parcel, in seconds, before it is named
/// for the region alone.
const PARCEL_WAIT_SECONDS: f64 = 8.0;

/// A place the agent has been.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryEntry {
    /// The parcel's name, or the region's where it has none.
    pub title: String,
    /// The region's name.
    pub region: String,
    /// The region's position on the grid, in regions.
    pub grid: (u32, u32),
    /// Where in the region, in metres.
    pub position: [f32; 3],
    /// When, in seconds since the epoch.
    pub visited: i64,
    /// What names the entry while the viewer runs; not kept.
    #[serde(skip)]
    pub id: u32,
}

impl HistoryEntry {
    /// The region's handle.
    #[must_use]
    pub const fn region_handle(&self) -> RegionHandle {
        RegionHandle::from_grid(self.grid.0, self.grid.1)
    }

    /// The place in the region.
    #[must_use]
    pub const fn local(&self) -> RegionCoordinates {
        let [x, y, z] = self.position;
        RegionCoordinates::new(x, y, z)
    }

    /// The place on the grid, in metres.
    #[must_use]
    pub fn global(&self) -> GlobalCoordinates {
        global_position(self.region_handle(), &self.local())
    }

    /// The place's SLurl, or `None` where the region's name is not one.
    #[must_use]
    pub fn slurl(&self) -> Option<String> {
        let [x, y, z] = self.position;
        let region = RegionName::try_new(self.region.clone()).ok()?;
        Some(place_slurl(&region, (x, y, z)))
    }

    /// The position as the list shows it.
    #[must_use]
    pub fn position_text(&self) -> String {
        let [x, y, z] = self.position;
        format!("{x:.0}, {y:.0}, {z:.0}")
    }

    /// Whether `other` is the same place under the same name.
    fn is_same_place(&self, other: &Self) -> bool {
        let (here, there) = (self.global(), other.global());
        let squared = [
            here.x() - there.x(),
            here.y() - there.y(),
            here.z() - there.z(),
        ]
        .into_iter()
        .map(|difference| difference * difference)
        .sum::<f64>();
        self.title == other.title && squared < SAME_PLACE_METERS * SAME_PLACE_METERS
    }
}

/// `local` of the region `region`, in global metres.
#[must_use]
pub fn global_position(region: RegionHandle, local: &RegionCoordinates) -> GlobalCoordinates {
    let (east, north) = region.global_coordinates();
    GlobalCoordinates::new(
        f64::from(east) + f64::from(local.x()),
        f64::from(north) + f64::from(local.y()),
        f64::from(local.z()),
    )
}

/// The places the agent has been, and the file they are kept in.
#[derive(Resource, Debug, Default)]
pub struct TeleportHistory {
    /// The places, oldest first.
    entries: Vec<HistoryEntry>,
    /// The id the next entry gets.
    next_id: u32,
    /// The file, once the avatar's directory is known.
    path: Option<PathBuf>,
    /// Whether the entries differ from the file.
    dirty: bool,
}

impl TeleportHistory {
    /// The places, oldest first.
    #[must_use]
    pub fn entries(&self) -> &[HistoryEntry] {
        &self.entries
    }

    /// The place named `id`.
    #[must_use]
    pub fn entry(&self, id: u32) -> Option<&HistoryEntry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// Note a visit. A place already noted under the same name is moved to the
    /// front, and stays where it was.
    pub fn visit(&mut self, mut entry: HistoryEntry) {
        if let Some(index) = self
            .entries
            .iter()
            .position(|known| known.is_same_place(&entry))
        {
            let known = self.entries.remove(index);
            entry.grid = known.grid;
            entry.position = known.position;
        }
        entry.id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.entries.push(entry);
        self.dirty = true;
    }

    /// Forget one place.
    pub fn remove(&mut self, id: u32) {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.id != id);
        self.dirty |= self.entries.len() != before;
    }

    /// Forget every place.
    pub fn clear(&mut self) {
        self.dirty |= !self.entries.is_empty();
        self.entries.clear();
    }

    /// Take the file's entries in, below what this session has noted already.
    fn load(&mut self, path: PathBuf, saved: Vec<HistoryEntry>) {
        let noted = std::mem::take(&mut self.entries);
        for entry in saved {
            self.visit(entry);
        }
        // Read from the file, so not a change to it.
        self.dirty = false;
        for entry in noted {
            self.visit(entry);
        }
        self.path = Some(path);
    }
}

// ---------------------------------------------------------------------------
// The file.
// ---------------------------------------------------------------------------

/// Read the history once the avatar's directory is known.
fn load_history(mut history: ResMut<TeleportHistory>, settings: Option<Res<ViewerSettings>>) {
    if history.path.is_some() {
        return;
    }
    let Some(directory) = settings
        .as_deref()
        .filter(|settings| settings.account_loaded())
        .and_then(ViewerSettings::account_dir)
    else {
        return;
    };
    let path = directory.join(STORE_FILE);
    let saved = read_store(&path);
    history.load(path, saved);
}

/// The entries in the file at `path`: none where there is no file yet, and
/// none, with a warning, where it cannot be read.
fn read_store(path: &Path) -> Vec<HistoryEntry> {
    if !path.exists() {
        return Vec::new();
    }
    let read = fs_err::read_to_string(path)
        .map_err(|error| error.to_string())
        .and_then(|text| {
            serde_json::from_str::<Vec<HistoryEntry>>(&text).map_err(|error| error.to_string())
        });
    match read {
        Ok(entries) => entries,
        Err(error) => {
            warn!(path = %path.display(), %error, "could not read the teleport history");
            Vec::new()
        }
    }
}

/// Write the history after a change.
fn save_history(mut history: ResMut<TeleportHistory>) {
    if !history.dirty {
        return;
    }
    let Some(path) = history.path.clone() else {
        return;
    };
    // Not tried again until the next change, so that a full disk is not told
    // of in every frame.
    history.bypass_change_detection().dirty = false;
    let written = serde_json::to_string_pretty(&history.entries)
        .map_err(|error| error.to_string())
        .and_then(|text| fs_err::write(&path, text).map_err(|error| error.to_string()));
    if let Err(error) = written {
        warn!(path = %path.display(), %error, "could not write the teleport history");
    }
}

// ---------------------------------------------------------------------------
// Arrivals.
// ---------------------------------------------------------------------------

/// An arrival not noted yet.
#[derive(Debug, Clone, PartialEq)]
struct Arrival {
    /// The region arrived in, or `None` for the one the agent is in.
    region: Option<RegionHandle>,
    /// Where, if the arrival said so.
    position: Option<RegionCoordinates>,
    /// When the region's name and the position were first both known.
    placed_at: Option<f64>,
}

/// What the recorder waits on.
#[derive(Resource, Debug, Default)]
struct ArrivalWatch {
    /// Whether the login's own arrival was seen.
    logged_in: bool,
    /// The arrival being resolved. A newer one replaces it, as in the
    /// reference, where a teleport from a place just reached is noted by its
    /// end alone.
    pending: Option<Arrival>,
}

/// Where the agent is, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct Whereabouts<'w, 's> {
    /// The agent's position in its region.
    position: Option<Res<'w, AgentRegionPosition>>,
    /// The parcel it stands on.
    parcel: Option<Res<'w, SlAgentParcel>>,
    /// The region it is in.
    regions: Query<'w, 's, &'static SlRegionIdentity, With<SlCurrentRegion>>,
    /// What RLV hides.
    rules: Option<Res<'w, RlvDisplayRules>>,
}

/// Note where the agent is after its login and after each teleport.
fn record_arrivals(
    mut events: MessageReader<SlEvent>,
    mut watch: ResMut<ArrivalWatch>,
    mut history: ResMut<TeleportHistory>,
    whereabouts: Whereabouts,
    time: Res<Time>,
) {
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::TeleportFinished { region_handle, .. } => {
                watch.pending = Some(Arrival {
                    region: Some(*region_handle),
                    position: None,
                    placed_at: None,
                });
            }
            SlSessionEvent::TeleportLocal { position, .. } => {
                watch.pending = Some(Arrival {
                    region: None,
                    position: Some(*position),
                    placed_at: None,
                });
            }
            SlSessionEvent::TeleportFailed { .. } => watch.pending = None,
            SlSessionEvent::LoggedOut | SlSessionEvent::Disconnected(_) => {
                *watch = ArrivalWatch::default();
            }
            _other => {}
        }
    }
    let Some((region, stands)) = whereabouts
        .position
        .as_deref()
        .and_then(AgentRegionPosition::current)
    else {
        return;
    };
    if !watch.logged_in {
        watch.logged_in = true;
        if watch.pending.is_none() {
            watch.pending = Some(Arrival {
                region: None,
                position: None,
                placed_at: None,
            });
        }
    }
    let Some(arrival) = watch.pending.as_mut() else {
        return;
    };
    if arrival.region.is_some_and(|wanted| wanted != region) {
        return;
    }
    let Some(name) = whereabouts
        .regions
        .iter()
        .next()
        .and_then(|identity| identity.0.sim_name.as_ref())
        .map(ToString::to_string)
    else {
        return;
    };
    let now = time.elapsed_secs_f64();
    let waited = now - *arrival.placed_at.get_or_insert(now);
    let position = arrival
        .position
        .unwrap_or_else(|| RegionCoordinates::new(stands.x, stands.y, stands.z));
    let parcel = whereabouts
        .parcel
        .as_deref()
        .and_then(|parcel| parcel.current.as_ref())
        .filter(|parcel| parcel.contains_point(position.x(), position.y()));
    if waited < SETTLE_SECONDS || (parcel.is_none() && waited < PARCEL_WAIT_SECONDS) {
        return;
    }
    watch.pending = None;
    if whereabouts
        .rules
        .is_some_and(|rules| !rules.can_show_location())
    {
        return;
    }
    let grid = region.global_coordinates();
    history.visit(HistoryEntry {
        title: place_title(parcel, &name),
        region: name,
        grid: (grid.0 / 256, grid.1 / 256),
        position: [position.x(), position.y(), position.z()],
        visited: now_unix(),
        id: 0,
    });
}

/// What a place is called: its parcel's name, or its region's.
pub(crate) fn place_title(parcel: Option<&ParcelInfo>, region: &str) -> String {
    parcel
        .map(|parcel| parcel.name.trim())
        .filter(|name| !name.is_empty())
        .unwrap_or(region)
        .to_owned()
}

// ---------------------------------------------------------------------------
// The list.
// ---------------------------------------------------------------------------

/// The time zone the history's days and times are in (`FSTPHistoryTZ`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistoryZone {
    /// Coordinated Universal Time.
    Utc,
    /// Second Life Time, the US Pacific coast's.
    #[default]
    Slt,
    /// The computer's own.
    Local,
}

impl HistoryZone {
    /// The setting's value for it.
    #[must_use]
    pub const fn setting(self) -> &'static str {
        match self {
            Self::Utc => "utc",
            Self::Slt => "slt",
            Self::Local => "local",
        }
    }

    /// The zone the setting's value names, Second Life Time for any other.
    #[must_use]
    pub fn from_setting(value: &str) -> Self {
        match value {
            "utc" => Self::Utc,
            "local" => Self::Local,
            _slt => Self::Slt,
        }
    }

    /// What the clock showed in this zone at `unix`, the computer being in
    /// `local`.
    #[must_use]
    pub fn civil(self, unix: i64, local: &TimeZone) -> CivilDateTime {
        let zone = match self {
            Self::Slt => return current_slt(unix),
            Self::Utc => TimeZone::UTC,
            Self::Local => local.clone(),
        };
        let clock = jiff::Timestamp::from_second(unix)
            .unwrap_or_default()
            .to_zoned_datetime(zone);
        let part = |value: i8| u8::try_from(value).unwrap_or(0);
        CivilDateTime {
            year: i32::from(clock.year()),
            month: part(clock.month()),
            day: part(clock.day()),
            hour: part(clock.hour()),
            minute: part(clock.minute()),
            second: part(clock.second()),
        }
    }

    /// The zone's name beside a time.
    #[must_use]
    pub const fn suffix(self) -> &'static str {
        match self {
            Self::Utc => " UTC",
            Self::Slt => " SLT",
            Self::Local => "",
        }
    }
}

/// How long ago a visit was, the list's headings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgeGroup {
    /// Today.
    Today,
    /// Yesterday.
    Yesterday,
    /// Two days ago.
    TwoDays,
    /// Three days ago.
    ThreeDays,
    /// Four days ago.
    FourDays,
    /// Five days ago.
    FiveDays,
    /// Six days ago and more.
    SixDays,
    /// A month ago and more.
    Month,
    /// Six months ago and more.
    SixMonths,
}

impl AgeGroup {
    /// The headings, newest first.
    pub const ALL: [Self; 9] = [
        Self::Today,
        Self::Yesterday,
        Self::TwoDays,
        Self::ThreeDays,
        Self::FourDays,
        Self::FiveDays,
        Self::SixDays,
        Self::Month,
        Self::SixMonths,
    ];

    /// The Fluent key of the heading.
    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Today => "places-history-today",
            Self::Yesterday => "places-history-yesterday",
            Self::TwoDays => "places-history-two-days",
            Self::ThreeDays => "places-history-three-days",
            Self::FourDays => "places-history-four-days",
            Self::FiveDays => "places-history-five-days",
            Self::SixDays => "places-history-six-days",
            Self::Month => "places-history-month",
            Self::SixMonths => "places-history-six-months",
        }
    }

    /// The headings open when the window is first shown.
    #[must_use]
    pub fn first_open() -> HashSet<Self> {
        HashSet::from([Self::Today, Self::Yesterday])
    }

    /// The heading a visit on `visited` belongs under on the day `today`. A
    /// visit in the future, the clock having been set back, is today's.
    fn of(visited: jiff::civil::Date, today: jiff::civil::Date) -> Self {
        let days = visited
            .until(today)
            .map_or(0, |span| i64::from(span.get_days()));
        let months_back = |months: i64| today.checked_sub(months.months()).unwrap_or(today);
        match days {
            i64::MIN..=0 => Self::Today,
            1 => Self::Yesterday,
            2 => Self::TwoDays,
            3 => Self::ThreeDays,
            4 => Self::FourDays,
            5 => Self::FiveDays,
            _older if visited > months_back(1) => Self::SixDays,
            _older if visited > months_back(6) => Self::Month,
            _older => Self::SixMonths,
        }
    }
}

/// A row of the history list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    variant_size_differences,
    reason = "a four-byte id beside two one-byte flags; boxing it would cost more than it saves"
)]
pub enum HistoryRow {
    /// A heading, and whether it is open.
    Group(AgeGroup, bool),
    /// The place of this id.
    Entry(u32),
}

/// How the history is listed.
#[derive(Debug, Clone, Copy)]
pub struct HistoryView<'a> {
    /// The filter, matched against the title in any case.
    pub filter: &'a str,
    /// The headings opened.
    pub open: &'a HashSet<AgeGroup>,
    /// The time zone the days are counted in.
    pub zone: HistoryZone,
    /// The computer's own time zone.
    pub local: &'a TimeZone,
    /// Now, in seconds since the epoch.
    pub now: i64,
}

/// The list: the headings that hold anything, newest first, and the places
/// under the open ones. Every heading is open while a filter is typed.
#[must_use]
pub fn history_rows(entries: &[HistoryEntry], view: &HistoryView<'_>) -> Vec<HistoryRow> {
    let date = |unix: i64| {
        let civil = view.zone.civil(unix, view.local);
        jiff::civil::Date::new(
            i16::try_from(civil.year).unwrap_or(1970),
            i8::try_from(civil.month).unwrap_or(1),
            i8::try_from(civil.day).unwrap_or(1),
        )
        .unwrap_or_default()
    };
    let today = date(view.now);
    let filter = view.filter.trim().to_lowercase();
    let mut newest: Vec<&HistoryEntry> = entries
        .iter()
        .filter(|entry| filter.is_empty() || entry.title.to_lowercase().contains(&filter))
        .collect();
    newest.reverse();
    let mut rows = Vec::new();
    for group in AgeGroup::ALL {
        let mut members = newest
            .iter()
            .filter(|entry| AgeGroup::of(date(entry.visited), today) == group)
            .peekable();
        if members.peek().is_none() {
            continue;
        }
        let open = !filter.is_empty() || view.open.contains(&group);
        rows.push(HistoryRow::Group(group, open));
        if open {
            rows.extend(members.map(|entry| HistoryRow::Entry(entry.id)));
        }
    }
    rows
}

// ---------------------------------------------------------------------------
// Plugin.
// ---------------------------------------------------------------------------

/// Notes where the agent has been and keeps it between sessions.
#[derive(Debug, Clone, Copy, Default)]
pub struct TeleportHistoryPlugin;

impl Plugin for TeleportHistoryPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<TeleportHistory>()
            .init_resource::<ArrivalWatch>()
            .add_message::<SlEvent>()
            .add_systems(
                Update,
                (load_history, record_arrivals, save_history).chain(),
            );
    }
}

#[cfg(test)]
pub(crate) mod tests;
