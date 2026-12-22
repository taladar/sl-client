//! The blocked-object list and the experience policy that fills it.

use pretty_assertions::assert_eq;
use uuid::Uuid;

use super::{
    BLOCKED_OBJECT_RESOLVE_SECONDS, DEFAULT_BLOCKED_EXPERIENCES,
    DEFAULT_EXPERIENCE_MATURITY_THRESHOLD, RlvBlockedObjects, RlvExperiencePolicy,
};
use crate::RlvCommand;
use crate::state::{RlvOutcome, RlvState};

/// A boxed error so tests can use `?` instead of the disallowed `unwrap`.
type TestError = Box<dyn core::error::Error>;

/// The experience under test.
const EXPERIENCE: Uuid = Uuid::from_u128(0xe0);
/// The temporary attachment the experience put on the agent.
const TEMP: Uuid = Uuid::from_u128(1);
/// An ordinary collar.
const COLLAR: Uuid = Uuid::from_u128(2);

/// `SIM_ACCESS_PG`.
const PG: i32 = 13;
/// `SIM_ACCESS_MATURE`.
const MATURE: i32 = 21;
/// `SIM_ACCESS_ADULT`.
const ADULT: i32 = 42;

/// Apply one command from `object`.
fn apply(state: &mut RlvState, object: Uuid, field: &str) -> Result<RlvOutcome, TestError> {
    Ok(state.apply(object, &RlvCommand::parse_field(field)?))
}

#[test]
fn the_threshold_maps_onto_the_three_ratings() {
    let policy = |threshold| RlvExperiencePolicy::new(true, threshold, "");
    // 0 allows nothing — not even an Adult experience.
    for maturity in [PG, MATURE, ADULT] {
        assert!(!policy(0).is_allowed(EXPERIENCE, maturity));
    }
    assert!(policy(1).is_allowed(EXPERIENCE, PG));
    assert!(!policy(2).is_allowed(EXPERIENCE, PG));
    assert!(policy(2).is_allowed(EXPERIENCE, MATURE));
    assert!(!policy(3).is_allowed(EXPERIENCE, MATURE));
    assert!(policy(3).is_allowed(EXPERIENCE, ADULT));
    // Every other value is Adult, as in the reference.
    assert!(!policy(7).is_allowed(EXPERIENCE, MATURE));
    assert!(policy(-1).is_allowed(EXPERIENCE, ADULT));
    // An unrated experience (0, as a missing one reads) is below every
    // threshold.
    assert!(!policy(1).is_allowed(EXPERIENCE, 0));
}

#[test]
fn temporary_attachments_off_allows_no_experience() {
    let policy = RlvExperiencePolicy::new(false, 1, "");
    assert!(!policy.is_allowed(EXPERIENCE, ADULT));
}

#[test]
fn the_blocked_list_is_compared_as_written() {
    let id = EXPERIENCE.to_string();
    let listed = RlvExperiencePolicy::new(true, 1, &format!("{DEFAULT_BLOCKED_EXPERIENCES};{id}"));
    assert!(!listed.is_allowed(EXPERIENCE, ADULT));
    // The same id in capitals is a different string, and blocks nothing.
    let shouted = RlvExperiencePolicy::new(true, 1, &id.to_uppercase());
    assert!(shouted.is_allowed(EXPERIENCE, ADULT));
}

#[test]
fn the_reference_defaults_allow_a_moderate_experience_not_on_the_list() {
    let policy = RlvExperiencePolicy::new(
        true,
        DEFAULT_EXPERIENCE_MATURITY_THRESHOLD,
        DEFAULT_BLOCKED_EXPERIENCES,
    );
    assert!(policy.is_allowed(EXPERIENCE, MATURE));
    assert!(!policy.is_allowed(EXPERIENCE, PG));
    let listed = Uuid::parse_str(DEFAULT_BLOCKED_EXPERIENCES).ok();
    assert!(listed.is_some_and(|listed| !policy.is_allowed(listed, ADULT)));
}

#[test]
fn an_entry_resolves_by_name_and_only_the_first() {
    let mut list = RlvBlockedObjects::default();
    list.add_unresolved("Cuffs", 0.0);
    list.add_unresolved("Cuffs", 0.0);
    assert!(list.has_unresolved());
    let other = Uuid::from_u128(3);
    let report = [(COLLAR, "Collar"), (TEMP, "Cuffs"), (other, "Cuffs")];
    assert_eq!(list.resolve(report, |_| None), Some(TEMP));
    assert!(list.is_blocked(TEMP));
    assert!(!list.is_blocked(other));
    // The next report resolves the second entry, skipping the blocked one.
    assert_eq!(list.resolve(report, |_| None), Some(other));
    assert!(!list.has_unresolved());
    assert_eq!(list.resolve(report, |_| None), None);
}

#[test]
fn a_streamed_object_must_be_a_temporary_attachment() {
    let mut list = RlvBlockedObjects::default();
    list.add_unresolved("Cuffs", 0.0);
    // Worn from inventory: the same name is not the object the experience
    // attached.
    assert_eq!(list.resolve([(COLLAR, "Cuffs")], |_| Some(false)), None);
    assert_eq!(list.resolve([(TEMP, "Cuffs")], |_| Some(true)), Some(TEMP));
}

#[test]
fn an_unresolved_entry_expires_and_a_resolved_one_stays() {
    let mut list = RlvBlockedObjects::default();
    list.add_unresolved("Cuffs", 10.0);
    list.add_unresolved("Hat", 10.0);
    assert_eq!(list.resolve([(TEMP, "Cuffs")], |_| None), Some(TEMP));
    list.expire(10.0 + BLOCKED_OBJECT_RESOLVE_SECONDS - 1.0);
    assert_eq!(list.entries().count(), 2);
    list.expire(10.0 + BLOCKED_OBJECT_RESOLVE_SECONDS);
    assert_eq!(list.entries().count(), 1);
    assert!(list.is_blocked(TEMP));
    list.remove(TEMP);
    assert_eq!(list.entries().count(), 0);
}

#[test]
fn a_blocked_object_may_only_remove_and_clear() -> Result<(), TestError> {
    let mut state = RlvState::new();
    // What it said before the report named it stays held until the consumer
    // clears it.
    assert_eq!(apply(&mut state, TEMP, "fly=n")?, RlvOutcome::Success);
    assert_eq!(apply(&mut state, TEMP, "sendim=n")?, RlvOutcome::Success);
    state.blocked_objects_mut().add_unresolved("Cuffs", 0.0);
    assert_eq!(
        state
            .blocked_objects_mut()
            .resolve([(TEMP, "Cuffs")], |_| None),
        Some(TEMP)
    );
    for field in [
        "tplm=n",
        "version=2222",
        "tpto:1/2/3=force",
        "setdebug_x:1=force",
    ] {
        assert_eq!(apply(&mut state, TEMP, field)?, RlvOutcome::FailedBlocked);
    }
    assert_eq!(apply(&mut state, TEMP, "fly=y")?, RlvOutcome::Success);
    assert!(!state.has_behaviour(crate::RlvBehaviour::Fly));
    assert_eq!(apply(&mut state, TEMP, "clear")?, RlvOutcome::Success);
    assert!(!state.has_behaviour(crate::RlvBehaviour::Sendim));
    // Anyone else is unaffected.
    assert_eq!(apply(&mut state, COLLAR, "tplm=n")?, RlvOutcome::Success);
    Ok(())
}

#[test]
fn the_block_is_refused_ahead_of_a_disabled_keyword() -> Result<(), TestError> {
    let mut state = RlvState::new();
    assert!(state.set_behaviour_blocked("fly", crate::RlvParamKind::AddRem, true));
    state.blocked_objects_mut().add_unresolved("Cuffs", 0.0);
    state
        .blocked_objects_mut()
        .resolve([(TEMP, "Cuffs")], |_| None);
    assert_eq!(apply(&mut state, TEMP, "fly=n")?, RlvOutcome::FailedBlocked);
    assert_eq!(
        apply(&mut state, COLLAR, "fly=n")?,
        RlvOutcome::FailedDisabled
    );
    Ok(())
}
