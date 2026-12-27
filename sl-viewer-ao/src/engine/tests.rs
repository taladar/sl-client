//! Tests of the overrider's state machine.

use pretty_assertions::assert_eq;
use sl_client_bevy::InventoryKey;

use super::*;
use crate::set::{ANIM_FLY, Animation, Step, Track};

/// A known animation asset numbered `number`.
const fn asset(number: u128) -> Uuid {
    Uuid::from_u128(number.saturating_add(0xa000))
}

/// A resolved animation of asset `number`.
fn animation(number: u128) -> Animation {
    Animation {
        name: format!("anim {number}"),
        asset_id: Some(asset(number)),
        item_id: InventoryKey::from(Uuid::from_u128(number.saturating_add(0xb000))),
        original_id: InventoryKey::from(Uuid::from_u128(number.saturating_add(0xc000))),
        sort_order: -1,
    }
}

/// A set whose `state` plays the single steps `numbers`.
fn set_with(state: AoState, numbers: &[u128]) -> AoSet {
    let mut set = AoSet::new(Uuid::from_u128(1), "Set");
    if let Some(data) = set.state_mut(state) {
        data.steps = numbers
            .iter()
            .map(|number| Step::single(animation(*number)))
            .collect();
    }
    set
}

/// An engine playing `set`, switched on, with stands switched on after (so
/// the switch-on does not start the stand).
fn engine_with(set: AoSet) -> AoEngine {
    let mut engine = AoEngine::default();
    let index = engine.add_set(set);
    engine.select_set(Some(index), AoContext::default());
    engine.enabled_stands = false;
    engine.enable(true, AoContext::default());
    engine.enabled_stands = true;
    let _actions = engine.take_actions();
    engine
}

#[test]
fn a_walk_is_replaced_and_its_stop_stops_the_override() {
    let mut engine = engine_with(set_with(AoState::Walking, &[1]));
    let context = AoContext::default();
    assert_eq!(
        engine.override_motion(ANIM_WALK, true, context),
        Some(asset(1))
    );
    assert!(engine.suppressed_motions().contains(&ANIM_WALK));
    assert!(engine.is_state_playing(AoState::Walking));
    assert_eq!(
        engine.override_motion(ANIM_WALK, false, context),
        Some(asset(1))
    );
    assert!(!engine.suppressed_motions().contains(&ANIM_WALK));
    assert!(!engine.is_state_playing(AoState::Walking));
}

#[test]
fn nothing_is_overridden_while_off_or_for_an_empty_state() {
    let mut engine = engine_with(set_with(AoState::Walking, &[1]));
    let context = AoContext::default();
    assert_eq!(engine.override_motion(ANIM_RUN, true, context), None);
    engine.enable(false, context);
    assert_eq!(engine.override_motion(ANIM_WALK, true, context), None);
    assert_eq!(engine.last_motion(), ANIM_WALK);
}

#[test]
fn switching_on_mid_walk_swaps_the_walk_and_ignores_its_echoed_stop() {
    let mut engine = AoEngine::default();
    let index = engine.add_set(set_with(AoState::Walking, &[1]));
    engine.select_set(Some(index), AoContext::default());
    let context = AoContext::default();
    assert_eq!(engine.override_motion(ANIM_WALK, true, context), None);
    engine.enable(true, context);
    let actions = engine.take_actions();
    assert!(actions.contains(&AoAction::Stop(ANIM_WALK)));
    assert!(actions.contains(&AoAction::Start(asset(1))));
    // The grid's stop of the Linden walk is not a stop of the override.
    assert_eq!(engine.override_motion(ANIM_WALK, false, context), None);
    assert!(engine.is_state_playing(AoState::Walking));
    // Switching off stops the override and starts the walk again.
    engine.enable(false, context);
    let actions = engine.take_actions();
    assert!(actions.contains(&AoAction::Stop(asset(1))));
    assert!(actions.contains(&AoAction::Start(ANIM_WALK)));
}

#[test]
fn stands_need_the_stand_switch() {
    let mut engine = engine_with(set_with(AoState::Standing, &[1]));
    let context = AoContext::default();
    engine.enabled_stands = false;
    assert_eq!(engine.override_motion(ANIM_STAND, true, context), None);
    engine.enabled_stands = true;
    assert_eq!(
        engine.override_motion(ANIM_STAND, true, context),
        Some(asset(1))
    );
}

#[test]
fn a_sit_needs_override_sits_and_lays_the_generic_sit_under_it() {
    let mut set = set_with(AoState::Sitting, &[1]);
    let context = AoContext {
        sitting_on_object: true,
        seat_animates: false,
    };
    let mut engine = engine_with(set.clone());
    assert_eq!(engine.override_motion(ANIM_SIT, true, context), None);
    set.sit_override = true;
    let mut engine_on = engine_with(set);
    assert_eq!(
        engine_on.override_motion(ANIM_SIT, true, context),
        Some(asset(1))
    );
    assert!(
        engine_on
            .take_actions()
            .contains(&AoAction::Start(ANIM_SIT_GENERIC))
    );
    let _unused = engine.take_actions();
}

#[test]
fn a_smart_sit_backs_off_for_an_animating_seat() {
    let mut set = set_with(AoState::Sitting, &[1]);
    set.sit_override = true;
    set.smart = true;
    let mut engine = engine_with(set);
    let seated = AoContext {
        sitting_on_object: true,
        seat_animates: false,
    };
    engine.set_now(0.0);
    assert_eq!(
        engine.override_motion(ANIM_SIT, true, seated),
        Some(asset(1))
    );
    let _started = engine.take_actions();
    let animating = AoContext {
        sitting_on_object: true,
        seat_animates: true,
    };
    engine.tick(0.15, animating);
    let actions = engine.take_actions();
    assert!(actions.contains(&AoAction::Stop(asset(1))));
    assert!(actions.contains(&AoAction::Stop(ANIM_SIT_GENERIC)));
    assert!(!engine.is_state_playing(AoState::Sitting));
}

#[test]
fn a_ground_sit_on_an_object_is_left_alone() {
    let mut engine = engine_with(set_with(AoState::SittingOnGround, &[1]));
    let on_object = AoContext {
        sitting_on_object: true,
        seat_animates: false,
    };
    assert_eq!(
        engine.override_motion(ANIM_SIT_GROUND_CONSTRAINED, true, on_object),
        None
    );
    assert!(!engine.take_actions().contains(&AoAction::Start(asset(1))));
    // On the ground it is overridden — as a transient motion, by starting
    // the override beside the Linden one the viewer needs to see.
    assert_eq!(
        engine.override_motion(ANIM_SIT_GROUND_CONSTRAINED, true, AoContext::default()),
        None
    );
    assert!(engine.take_actions().contains(&AoAction::Start(asset(1))));
}

#[test]
fn a_transient_motion_plays_beside_rather_than_instead() {
    let mut engine = engine_with(set_with(AoState::Landing, &[1]));
    assert_eq!(
        engine.override_motion(ANIM_LAND, true, AoContext::default()),
        None
    );
    assert!(engine.take_actions().contains(&AoAction::Start(asset(1))));
    assert!(!engine.suppressed_motions().contains(&ANIM_LAND));
}

#[test]
fn a_cycling_state_moves_on_with_its_timer() {
    let mut set = set_with(AoState::Standing, &[1, 2, 3]);
    if let Some(data) = set.state_mut(AoState::Standing) {
        data.cycle = true;
        data.cycle_time = 10.0;
    }
    let mut engine = engine_with(set);
    let context = AoContext::default();
    engine.set_now(0.0);
    // Cycling moves on from the first step at once, as the reference does.
    assert_eq!(
        engine.override_motion(ANIM_STAND, true, context),
        Some(asset(2))
    );
    let _started = engine.take_actions();
    engine.tick(5.0, context);
    assert_eq!(engine.take_actions(), Vec::new());
    engine.tick(10.0, context);
    assert_eq!(
        engine.take_actions(),
        vec![AoAction::Start(asset(3)), AoAction::Stop(asset(2))]
    );
    engine.tick(20.0, context);
    assert_eq!(
        engine.take_actions(),
        vec![AoAction::Start(asset(1)), AoAction::Stop(asset(3))]
    );
}

#[test]
fn next_and_previous_step_through_a_state_that_does_not_cycle() {
    let mut engine = engine_with(set_with(AoState::Standing, &[1, 2]));
    let context = AoContext::default();
    assert_eq!(
        engine.override_motion(ANIM_STAND, true, context),
        Some(asset(1))
    );
    let _started = engine.take_actions();
    engine.cycle(CycleMode::Any, false, context);
    assert_eq!(engine.take_actions(), Vec::new());
    engine.cycle(CycleMode::Next, true, context);
    assert_eq!(
        engine.take_actions(),
        vec![AoAction::Start(asset(2)), AoAction::Stop(asset(1))]
    );
    engine.cycle(CycleMode::Previous, true, context);
    assert_eq!(
        engine.take_actions(),
        vec![AoAction::Start(asset(1)), AoAction::Stop(asset(2))]
    );
}

#[test]
fn a_group_plays_its_members_together() {
    let mut set = AoSet::new(Uuid::from_u128(1), "Set");
    if let Some(data) = set.state_mut(AoState::Walking) {
        data.steps.push(Step {
            name: "Group 1".to_owned(),
            inventory_id: Uuid::from_u128(9),
            sort_order: 0,
            is_group: true,
            members: vec![animation(1), animation(2)],
        });
    }
    let mut engine = engine_with(set);
    assert_eq!(
        engine.override_motion(ANIM_WALK, true, AoContext::default()),
        Some(asset(1))
    );
    assert!(engine.take_actions().contains(&AoAction::Start(asset(2))));
    engine.override_motion(ANIM_WALK, false, AoContext::default());
    assert!(engine.take_actions().contains(&AoAction::Stop(asset(2))));
}

#[test]
fn tracks_play_alongside_and_cycle_on_their_own() {
    let mut set = set_with(AoState::Walking, &[1]);
    if let Some(data) = set.state_mut(AoState::Walking) {
        let mut track = Track::new("Track 1", Uuid::from_u128(7));
        track.animations = vec![animation(5), animation(6)];
        track.cycle = true;
        track.cycle_time = 3.0;
        data.tracks.push(track);
    }
    let mut engine = engine_with(set);
    let context = AoContext::default();
    engine.set_now(0.0);
    engine.override_motion(ANIM_WALK, true, context);
    assert!(engine.take_actions().contains(&AoAction::Start(asset(6))));
    assert_eq!(engine.timer_count(), 1);
    engine.tick(3.0, context);
    assert_eq!(
        engine.take_actions(),
        vec![AoAction::Start(asset(5)), AoAction::Stop(asset(6))]
    );
    engine.override_motion(ANIM_WALK, false, context);
    assert!(engine.take_actions().contains(&AoAction::Stop(asset(5))));
    assert_eq!(engine.timer_count(), 0);
}

#[test]
fn always_plays_while_on_and_is_reasserted() {
    let mut engine = AoEngine::default();
    let index = engine.add_set(set_with(AoState::Always, &[4]));
    engine.select_set(Some(index), AoContext::default());
    engine.enable(true, AoContext::default());
    assert_eq!(engine.take_actions(), vec![AoAction::Start(asset(4))]);
    assert!(engine.is_state_playing(AoState::Always));
    let mut signalled = BTreeSet::new();
    signalled.insert(asset(4));
    engine.reassert_always(Some(&signalled));
    assert_eq!(engine.take_actions(), Vec::new());
    engine.reassert_always(Some(&BTreeSet::new()));
    assert_eq!(engine.take_actions(), vec![AoAction::Start(asset(4))]);
    engine.enable(false, AoContext::default());
    assert!(engine.take_actions().contains(&AoAction::Stop(asset(4))));
}

#[test]
fn under_water_a_fly_swims() {
    let mut set = set_with(AoState::Flying, &[1]);
    if let Some(data) = set.state_mut(AoState::SwimmingForward) {
        data.steps.push(Step::single(animation(2)));
    }
    let mut engine = engine_with(set);
    let context = AoContext::default();
    assert_eq!(
        engine.override_motion(ANIM_FLY, true, context),
        Some(asset(1))
    );
    let _started = engine.take_actions();
    engine.set_under_water(true, context);
    let actions = engine.take_actions();
    assert!(actions.contains(&AoAction::Stop(asset(1))));
    assert!(actions.contains(&AoAction::Start(asset(2))));
    assert_eq!(engine.current_state(), Some(AoState::SwimmingForward));
}

#[test]
fn mouselook_stands_down_when_the_set_says_so() {
    let mut set = set_with(AoState::Standing, &[1]);
    set.mouselook_stand_disable = true;
    let mut engine = engine_with(set);
    let context = AoContext::default();
    engine.override_motion(ANIM_STAND, true, context);
    let _started = engine.take_actions();
    engine.set_mouselook(true, context);
    let actions = engine.take_actions();
    assert!(actions.contains(&AoAction::Stop(asset(1))));
    assert!(actions.contains(&AoAction::Start(ANIM_STAND)));
    engine.set_mouselook(false, context);
    assert!(engine.take_actions().contains(&AoAction::Start(asset(1))));
}

#[test]
fn a_region_change_restarts_the_last_motion() {
    let mut engine = engine_with(set_with(AoState::Walking, &[1]));
    engine.override_motion(ANIM_WALK, true, AoContext::default());
    let _started = engine.take_actions();
    engine.region_changed();
    assert_eq!(engine.take_actions(), vec![AoAction::Start(ANIM_WALK)]);
}

#[test]
fn selecting_another_set_swaps_what_plays() {
    let mut engine = engine_with(set_with(AoState::Walking, &[1]));
    let second = engine.add_set(set_with(AoState::Walking, &[2]));
    let context = AoContext::default();
    engine.override_motion(ANIM_WALK, true, context);
    let _started = engine.take_actions();
    engine.select_set(Some(second), context);
    let actions = engine.take_actions();
    assert!(actions.contains(&AoAction::Stop(asset(1))));
    assert!(actions.contains(&AoAction::Start(asset(2))));
}

#[test]
fn double_click_plays_a_step_of_the_current_state() {
    let mut engine = engine_with(set_with(AoState::Walking, &[1, 2]));
    engine.override_motion(ANIM_WALK, true, AoContext::default());
    let _started = engine.take_actions();
    engine.play_step(1, None);
    assert_eq!(
        engine.take_actions(),
        vec![AoAction::Start(asset(2)), AoAction::Stop(asset(1))]
    );
    engine.play_step(1, None);
    assert_eq!(engine.take_actions(), Vec::new());
}
