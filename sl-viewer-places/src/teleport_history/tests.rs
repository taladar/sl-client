//! The history's entries, its file, its days, and which arrivals are noted.

use super::*;
use core::time::Duration;
use pretty_assertions::assert_eq;
use sl_client_bevy::{
    GridCoordinates, Maturity, ProductType, RegionFlags, RegionIdentity, RegionTerrainComposition,
    TeleportFlags, Uuid, Vector,
};

/// A boxed error so a test can use `?` rather than `unwrap`.
type TestError = Box<dyn core::error::Error>;

/// 2026-07-15 12:00:00 UTC, which is 05:00 in Second Life Time.
const NOON: i64 = 1_784_116_800;

/// An hour, in seconds.
const HOUR: i64 = 3_600;

/// A day, in seconds.
const DAY: i64 = 86_400;

/// A visit to `title` at `x` metres east in one region, at `visited`.
fn entry(title: &str, x: f32, visited: i64) -> HistoryEntry {
    HistoryEntry {
        title: title.to_owned(),
        region: "Sample Region".to_owned(),
        grid: (1000, 1000),
        position: [x, 64.0, 22.0],
        visited,
        id: 0,
    }
}

/// The titles, oldest first.
fn titles(history: &TeleportHistory) -> Vec<&str> {
    history
        .entries()
        .iter()
        .map(|entry| entry.title.as_str())
        .collect()
}

/// Coming back moves the entry to the front, where it was first noted; a
/// place of another name, or further off, is one of its own.
#[test]
fn coming_back_moves_the_entry() {
    let mut history = TeleportHistory::default();
    history.visit(entry("Beach", 10.0, 1));
    history.visit(entry("Shop", 100.0, 2));
    history.visit(entry("Beach", 13.0, 3));
    assert_eq!(titles(&history), vec!["Shop", "Beach"]);
    let back = history
        .entries()
        .last()
        .map(|last| (last.position, last.visited));
    assert_eq!(back, Some(([10.0, 64.0, 22.0], 3)));
    history.visit(entry("Beach", 15.0, 4));
    history.visit(entry("Pier", 15.0, 5));
    assert_eq!(titles(&history), vec!["Shop", "Beach", "Beach", "Pier"]);
}

/// The file gives back what was written, below what was noted before it was
/// read.
#[test]
fn the_file_keeps_the_history() -> Result<(), TestError> {
    let text = serde_json::to_string(&vec![entry("Old", 10.0, 1), entry("Beach", 50.0, 2)])?;
    let saved: Vec<HistoryEntry> = serde_json::from_str(&text)?;
    let mut history = TeleportHistory::default();
    history.visit(entry("Beach", 50.0, 9));
    history.load(PathBuf::from("unused"), saved);
    assert_eq!(titles(&history), vec!["Old", "Beach"]);
    assert_eq!(history.entries().last().map(|last| last.visited), Some(9));
    assert!(
        history.dirty,
        "what was noted before is not in the file yet"
    );
    // Each has an id of its own.
    let ids: HashSet<u32> = history.entries().iter().map(|entry| entry.id).collect();
    assert_eq!(ids.len(), 2);
    Ok(())
}

/// Removing and clearing say whether there is something to write.
#[test]
fn removing_marks_the_file_stale() -> Result<(), TestError> {
    let mut history = TeleportHistory::default();
    history.load(PathBuf::from("unused"), vec![entry("Old", 10.0, 1)]);
    assert!(!history.dirty);
    history.remove(u32::MAX);
    assert!(!history.dirty);
    let id = history.entries().first().ok_or("no entry")?.id;
    history.remove(id);
    assert!(history.dirty && history.entries().is_empty());
    history.dirty = false;
    history.clear();
    assert!(!history.dirty, "there was nothing to clear");
    Ok(())
}

/// The headings of the visits at `visited`, seen from [`NOON`].
fn groups(visited: &[i64], zone: HistoryZone) -> Vec<AgeGroup> {
    let entries: Vec<HistoryEntry> = visited.iter().map(|at| entry("Place", 1.0, *at)).collect();
    history_rows(
        &entries,
        &HistoryView {
            filter: "",
            open: &HashSet::new(),
            zone,
            local: &TimeZone::UTC,
            now: NOON,
        },
    )
    .into_iter()
    .filter_map(|row| match row {
        HistoryRow::Group(group, _open) => Some(group),
        HistoryRow::Entry(_) => None,
    })
    .collect()
}

/// Every heading is reached, by days of the calendar and then by months.
#[test]
fn visits_are_grouped_by_age() {
    let days: Vec<i64> = [0, 1, 2, 3, 4, 5, 6, 40, 200]
        .into_iter()
        .map(|days: i64| NOON.saturating_sub(days.saturating_mul(DAY)))
        .rev()
        .collect();
    assert_eq!(groups(&days, HistoryZone::Utc), AgeGroup::ALL.to_vec());
    // A clock set back leaves visits in the future.
    assert_eq!(
        groups(&[NOON.saturating_add(DAY)], HistoryZone::Utc),
        vec![AgeGroup::Today]
    );
}

/// The day changes at midnight of the zone picked: at 05:00 Second Life Time,
/// six hours ago was yesterday there and today in UTC.
#[test]
fn the_day_is_the_zones() {
    let six_hours_ago = NOON.saturating_sub(HOUR.saturating_mul(6));
    assert_eq!(
        groups(&[six_hours_ago], HistoryZone::Slt),
        vec![AgeGroup::Yesterday]
    );
    assert_eq!(
        groups(&[six_hours_ago], HistoryZone::Utc),
        vec![AgeGroup::Today]
    );
}

/// The zones' clocks, and their setting's values.
#[test]
fn the_zones_tell_the_time() {
    let hour = |zone: HistoryZone, local: &TimeZone| zone.civil(NOON, local).hour;
    let east = TimeZone::fixed(jiff::tz::offset(2));
    assert_eq!(hour(HistoryZone::Utc, &east), 12);
    assert_eq!(hour(HistoryZone::Slt, &east), 5);
    assert_eq!(hour(HistoryZone::Local, &east), 14);
    for zone in [HistoryZone::Utc, HistoryZone::Slt, HistoryZone::Local] {
        assert_eq!(HistoryZone::from_setting(zone.setting()), zone);
    }
    assert_eq!(HistoryZone::from_setting("moon"), HistoryZone::Slt);
}

/// Newest first under its heading; a closed heading keeps its places back, and
/// a filter opens every heading it leaves something under.
#[test]
fn rows_follow_the_headings_and_the_filter() {
    let mut history = TeleportHistory::default();
    history.visit(entry(
        "Old Beach",
        1.0,
        NOON.saturating_sub(DAY.saturating_mul(3)),
    ));
    history.visit(entry("Shop", 50.0, NOON.saturating_sub(HOUR)));
    history.visit(entry("Beach", 100.0, NOON));
    let open = AgeGroup::first_open();
    let rows = |filter: &str| {
        history_rows(
            history.entries(),
            &HistoryView {
                filter,
                open: &open,
                zone: HistoryZone::Utc,
                local: &TimeZone::UTC,
                now: NOON,
            },
        )
    };
    assert_eq!(
        rows(""),
        vec![
            HistoryRow::Group(AgeGroup::Today, true),
            HistoryRow::Entry(2),
            HistoryRow::Entry(1),
            HistoryRow::Group(AgeGroup::ThreeDays, false),
        ]
    );
    assert_eq!(
        rows(" bEACH"),
        vec![
            HistoryRow::Group(AgeGroup::Today, true),
            HistoryRow::Entry(2),
            HistoryRow::Group(AgeGroup::ThreeDays, true),
            HistoryRow::Entry(0),
        ]
    );
}

/// The place's own coordinates and SLurl.
#[test]
fn an_entry_names_its_place() {
    let place = entry("Beach", 12.6, 1);
    let global = place.global();
    assert_eq!((global.x().round(), global.y()), (256_013.0, 256_064.0));
    assert_eq!(place.position_text(), "13, 64, 22");
    assert_eq!(
        place.slurl().as_deref(),
        Some("https://maps.secondlife.com/secondlife/Sample%20Region/13/64/22")
    );
}

/// The region the tests stand in.
fn region() -> RegionHandle {
    RegionHandle::from_grid(1000, 1000)
}

/// Its identity.
pub(crate) fn identity() -> SlRegionIdentity {
    SlRegionIdentity(RegionIdentity {
        sim_name: RegionName::try_new("Sample Region").ok(),
        region_id: Uuid::from_u128(0x77),
        region_handle: region(),
        grid_coordinates: GridCoordinates::new(1000, 1000),
        region_flags: RegionFlags::default(),
        region_flags_extended: None,
        region_protocols: 0,
        maturity: Maturity::Pg,
        product: ProductType::Unknown,
        product_sku: String::new(),
        product_name: String::new(),
        colo_name: String::new(),
        cpu_class_id: 0,
        cpu_ratio: 0,
        sim_owner: Uuid::nil(),
        is_estate_manager: false,
        water_height: 20.0,
        billable_factor: 1.0,
        terrain: RegionTerrainComposition {
            detail_textures: [Uuid::nil(); 4],
            start_heights: [0.0; 4],
            height_ranges: [0.0; 4],
        },
    })
}

/// What RLV hides under `@showloc=n`.
pub(crate) fn hidden_location() -> Result<RlvDisplayRules, TestError> {
    let mut state = sl_rlv::RlvState::new();
    state.apply(
        Uuid::from_u128(0x0B),
        &sl_rlv::RlvCommand::parse_field("showloc=n")?,
    );
    Ok(RlvDisplayRules::of(&state))
}

/// An app that stands in [`region`] and has noted its login.
fn app() -> App {
    let mut app = App::new();
    app.add_plugins(TeleportHistoryPlugin)
        .init_resource::<Time>()
        .insert_resource(AgentRegionPosition::at(
            region(),
            Vector {
                x: 10.0,
                y: 20.0,
                z: 30.0,
            },
        ));
    app.world_mut().spawn((SlCurrentRegion, identity()));
    wait(&mut app, PARCEL_WAIT_SECONDS);
    app
}

/// Run a frame, one after `seconds`, and one more.
fn wait(app: &mut App, seconds: f64) {
    app.update();
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_secs_f64(seconds));
    app.update();
}

/// The login is noted once, by the region's name where no parcel came.
#[test]
fn the_login_is_noted() {
    let mut app = app();
    wait(&mut app, PARCEL_WAIT_SECONDS);
    let history = app.world().resource::<TeleportHistory>();
    assert_eq!(titles(history), vec!["Sample Region"]);
    assert_eq!(
        history
            .entries()
            .first()
            .map(|entry| (entry.grid, entry.position)),
        Some(((1000, 1000), [10.0, 20.0, 30.0]))
    );
}

/// A teleport within the region is noted where it landed, one that failed not
/// at all, and a border crossed neither.
#[test]
fn arrivals_are_noted() {
    let mut app = app();
    app.world_mut()
        .write_message(SlEvent(SlSessionEvent::TeleportLocal {
            position: RegionCoordinates::new(200.0, 100.0, 25.0),
            look_at: Vector {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
            flags: TeleportFlags(0),
        }));
    wait(&mut app, PARCEL_WAIT_SECONDS);
    let places = |app: &App| {
        app.world()
            .resource::<TeleportHistory>()
            .entries()
            .iter()
            .map(|entry| (entry.grid, entry.position))
            .collect::<Vec<_>>()
    };
    let within = vec![
        ((1000, 1000), [10.0, 20.0, 30.0]),
        ((1000, 1000), [200.0, 100.0, 25.0]),
    ];
    assert_eq!(places(&app), within);

    // Off to the next region, which says no: the agent is still here.
    let next = RegionHandle::from_grid(1001, 1000);
    let finished = || {
        SlEvent(SlSessionEvent::TeleportFinished {
            region_handle: next,
            sim: std::net::SocketAddr::from(([127, 0, 0, 1], 9000)),
            maturity: Maturity::Pg,
            flags: TeleportFlags(0),
        })
    };
    app.world_mut().write_message(finished());
    wait(&mut app, PARCEL_WAIT_SECONDS);
    assert_eq!(places(&app), within);
    app.world_mut()
        .write_message(SlEvent(SlSessionEvent::TeleportFailed {
            reason: "no".to_owned(),
            alert_info: None,
        }));
    app.update();

    // Walked across, nothing is noted.
    app.insert_resource(AgentRegionPosition::at(
        next,
        Vector {
            x: 1.0,
            y: 2.0,
            z: 3.0,
        },
    ));
    wait(&mut app, PARCEL_WAIT_SECONDS);
    assert_eq!(places(&app), within);

    // Teleported there, it is.
    app.world_mut().write_message(finished());
    wait(&mut app, PARCEL_WAIT_SECONDS);
    assert_eq!(places(&app).last(), Some(&((1001, 1000), [1.0, 2.0, 3.0])));
}

/// Nothing is noted while RLV hides the location.
#[test]
fn a_hidden_location_is_not_noted() -> Result<(), TestError> {
    let mut app = App::new();
    app.add_plugins(TeleportHistoryPlugin)
        .init_resource::<Time>()
        .insert_resource(hidden_location()?);
    app.insert_resource(AgentRegionPosition::at(
        region(),
        Vector {
            x: 1.0,
            y: 2.0,
            z: 3.0,
        },
    ));
    app.world_mut().spawn((SlCurrentRegion, identity()));
    wait(&mut app, PARCEL_WAIT_SECONDS);
    assert_eq!(app.world().resource::<TeleportHistory>().entries().len(), 0);
    Ok(())
}
