//! Tests of the AO window's pure parts.

use pretty_assertions::assert_eq;

use super::*;
use crate::set::{Animation, Step, Track};

/// An animation named `name`, item `number`.
fn animation(number: u128, name: &str) -> Animation {
    Animation {
        name: name.to_owned(),
        asset_id: Some(Uuid::from_u128(number.saturating_add(0x100))),
        item_id: InventoryKey::from(Uuid::from_u128(number)),
        original_id: InventoryKey::from(Uuid::from_u128(number.saturating_add(0x200))),
        sort_order: 0,
    }
}

/// A walk state: `Strut`, a group `Pair` of two and `Saunter`; `Strut`
/// playing.
fn walk() -> StateData {
    let mut state = StateData::new(AoState::Walking);
    state.steps.push(Step::single(animation(1, "Strut")));
    state.steps.push(Step {
        name: "Pair".to_owned(),
        inventory_id: Uuid::from_u128(0x50),
        sort_order: 1,
        is_group: true,
        members: vec![animation(2, "Left"), animation(3, "Right")],
    });
    state.steps.push(Step::single(animation(4, "Saunter")));
    state.current = 0;
    state.playing = vec![Uuid::from_u128(0x101)];
    state
}

#[test]
fn a_collapsed_group_is_one_row_and_the_playing_step_is_bold() {
    let rows = list_rows(&walk(), None, &BTreeSet::new());
    let texts: Vec<&str> = rows.iter().map(|row| row.text.as_str()).collect();
    assert_eq!(texts, vec!["Strut", "[+] Pair", "Saunter"]);
    let playing: Vec<bool> = rows.iter().map(|row| row.playing).collect();
    assert_eq!(playing, vec![true, false, false]);
    assert_eq!(rows.get(1).map(|row| row.original), Some(None));
    assert_eq!(
        rows.first().and_then(|row| row.original),
        Some(InventoryKey::from(Uuid::from_u128(0x201)))
    );
}

#[test]
fn an_expanded_group_lists_its_members_indented() {
    let rows = list_rows(&walk(), None, &BTreeSet::from([Uuid::from_u128(0x50)]));
    let refs: Vec<RowRef> = rows.iter().map(|row| row.row).collect();
    assert_eq!(
        refs,
        vec![
            RowRef::Step(0),
            RowRef::Step(1),
            RowRef::Member(1, 0),
            RowRef::Member(1, 1),
            RowRef::Step(2),
        ]
    );
    assert_eq!(rows.get(1).map(|row| row.text.as_str()), Some("[-] Pair"));
    assert_eq!(rows.get(2).map(|row| row.text.as_str()), Some("      Left"));
}

#[test]
fn a_track_lists_its_animations() {
    let mut state = walk();
    let mut track = Track::new("Tail", Uuid::from_u128(0x60));
    track.animations = vec![animation(7, "Wag"), animation(8, "Swish")];
    track.current = 1;
    track.playing = Some(Uuid::from_u128(0x108));
    state.tracks.push(track);
    let rows = list_rows(&state, Some(0), &BTreeSet::new());
    let shown: Vec<(RowRef, bool)> = rows.iter().map(|row| (row.row, row.playing)).collect();
    assert_eq!(
        shown,
        vec![(RowRef::Track(0, 0), false), (RowRef::Track(0, 1), true)]
    );
    assert_eq!(list_rows(&state, Some(3), &BTreeSet::new()), Vec::new());
}

#[test]
fn the_buttons_follow_the_selection() {
    let rows = list_rows(&walk(), None, &BTreeSet::from([Uuid::from_u128(0x50)]));
    assert_eq!(
        row_buttons(&rows, &BTreeSet::new(), 3),
        RowButtons::default()
    );
    assert_eq!(
        row_buttons(&rows, &BTreeSet::from([0]), 3),
        RowButtons {
            up: false,
            down: true,
            rename: false,
            delete: true,
        }
    );
    assert_eq!(
        row_buttons(&rows, &BTreeSet::from([1]), 3),
        RowButtons {
            up: true,
            down: true,
            rename: true,
            delete: true,
        }
    );
    // A member neither moves nor renames.
    assert_eq!(
        row_buttons(&rows, &BTreeSet::from([2]), 3),
        RowButtons {
            delete: true,
            ..RowButtons::default()
        }
    );
    assert_eq!(
        row_buttons(&rows, &BTreeSet::from([4]), 3),
        RowButtons {
            up: true,
            down: false,
            rename: false,
            delete: true,
        }
    );
    assert_eq!(
        row_buttons(&rows, &BTreeSet::from([0, 4]), 3),
        RowButtons {
            delete: true,
            ..RowButtons::default()
        }
    );
}

#[test]
fn a_new_set_name_must_be_valid_and_new() {
    let sets = vec![AoSet::new(Uuid::from_u128(1), "Default")];
    assert_eq!(
        refuse_set_name("Default", &sets).map(|notice| notice.template),
        Some("NewAONameCantExist")
    );
    assert_eq!(
        refuse_set_name("Bad:name", &sets).map(|notice| notice.template),
        Some("NewAOCantContainNonASCII")
    );
    assert_eq!(
        refuse_set_name("Gr\u{fc}n", &sets).map(|notice| notice.template),
        Some("NewAOCantContainNonASCII")
    );
    assert_eq!(
        refuse_set_name("Dance", &sets).map(|notice| notice.template),
        None
    );
}

#[test]
fn the_cycle_time_shows_no_needless_fraction() {
    assert_eq!(cycle_time_text(0.0), "0");
    assert_eq!(cycle_time_text(15.0), "15");
    assert_eq!(cycle_time_text(2.5), "2.5");
    assert_eq!(cycle_time_text(0.25), "0.25");
}
