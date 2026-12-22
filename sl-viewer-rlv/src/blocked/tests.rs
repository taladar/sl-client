//! The blocked-object feed's decisions, without an app.

use pretty_assertions::{assert_eq, assert_ne};
use sl_client_bevy::ExperienceKey;
use sl_proto::{AttachmentLocation, AttachmentResourcesReport, ScriptedObjectInfo};
use sl_rlv::{RlvBehaviour, RlvCommand, RlvExperiencePolicy, RlvOutcome, RlvState};
use sl_viewer_world_api::rlv::RlvSession;
use uuid::Uuid;

use super::{RlvExperienceAttachWatch, report_attachments, resolve_blocked_object};

/// A boxed error so tests can use `?` instead of the disallowed `unwrap`.
type TestError = Box<dyn core::error::Error>;

/// An experience rated General.
const GENERAL: Uuid = Uuid::from_u128(0xe1);
/// An experience rated Moderate.
const MODERATE: Uuid = Uuid::from_u128(0xe2);
/// The temporary attachment the General experience attached.
const CUFFS: Uuid = Uuid::from_u128(0xc1);
/// A worn object of the same name as something else.
const HAT: Uuid = Uuid::from_u128(0xc2);

/// The reference's defaults: Moderate and up, temporary attachments on.
fn policy() -> RlvExperiencePolicy {
    RlvExperiencePolicy::new(true, 2, "")
}

/// A report listing `objects` at one point.
fn report(objects: &[(Uuid, &str)]) -> AttachmentResourcesReport {
    AttachmentResourcesReport {
        attachments: vec![AttachmentLocation {
            location: "ATTACH_RHAND".to_owned(),
            objects: objects
                .iter()
                .map(|(id, name)| ScriptedObjectInfo {
                    id: *id,
                    name: (*name).to_owned(),
                    ..ScriptedObjectInfo::default()
                })
                .collect(),
        }],
        ..AttachmentResourcesReport::default()
    }
}

/// Apply one command from `object`.
fn apply(state: &mut RlvState, object: Uuid, field: &str) -> Result<RlvOutcome, TestError> {
    Ok(state.apply(object, &RlvCommand::parse_field(field)?))
}

#[test]
fn an_attach_waits_for_its_rating_and_asks_for_it_once() {
    let mut watch = RlvExperienceAttachWatch::default();
    let mut state = RlvState::new();
    watch.note_attach(ExperienceKey::from(GENERAL), "Cuffs");
    watch.note_attach(ExperienceKey::from(GENERAL), "Gag");
    let (ask, blocked) = watch.settle(&mut state, &policy(), 0.0);
    assert_eq!(ask, vec![ExperienceKey::from(GENERAL)]);
    assert!(!blocked);
    // Still waiting: not asked again.
    let (ask, blocked) = watch.settle(&mut state, &policy(), 1.0);
    assert_eq!(ask, Vec::<ExperienceKey>::new());
    assert!(!blocked);
    assert_eq!(state.blocked_objects().entries().count(), 0);

    watch.note_maturity(ExperienceKey::from(GENERAL), 13);
    let (ask, blocked) = watch.settle(&mut state, &policy(), 2.0);
    assert!(ask.is_empty());
    assert!(blocked);
    let names: Vec<&str> = state
        .blocked_objects()
        .entries()
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(names, vec!["Cuffs", "Gag"]);
    assert!(state.blocked_objects().has_unresolved());
}

#[test]
fn an_allowed_experience_blocks_nothing() {
    let mut watch = RlvExperienceAttachWatch::default();
    let mut state = RlvState::new();
    watch.note_maturity(ExperienceKey::from(MODERATE), 21);
    watch.note_attach(ExperienceKey::from(MODERATE), "Cuffs");
    let (ask, blocked) = watch.settle(&mut state, &policy(), 0.0);
    assert!(ask.is_empty());
    assert!(!blocked);
    assert_eq!(state.blocked_objects().entries().count(), 0);
}

#[test]
fn the_report_is_read_in_its_own_order() {
    let mut two_points = report(&[(CUFFS, "Cuffs")]);
    two_points.attachments.push(AttachmentLocation {
        location: "ATTACH_HEAD".to_owned(),
        objects: report(&[(HAT, "Hat")])
            .attachments
            .into_iter()
            .flat_map(|location| location.objects)
            .collect(),
    });
    let listed: Vec<(Uuid, &str)> = report_attachments(&two_points).collect();
    assert_eq!(listed, vec![(CUFFS, "Cuffs"), (HAT, "Hat")]);
}

#[test]
fn the_named_object_is_cleared_and_then_refused() -> Result<(), TestError> {
    let mut session = RlvSession::default();
    // What it said before the report named it.
    assert!(apply(session.state_mut(), CUFFS, "fly=n")?.succeeded());
    session
        .state_mut()
        .blocked_objects_mut()
        .add_unresolved("Cuffs", 0.0);
    let revision = session.revision();

    // A report without it resolves nothing.
    assert!(!resolve_blocked_object(
        &mut session,
        &report(&[(HAT, "Hat")]),
        None
    ));
    assert!(session.state().has_behaviour(RlvBehaviour::Fly));

    assert!(resolve_blocked_object(
        &mut session,
        &report(&[(HAT, "Hat"), (CUFFS, "Cuffs")]),
        None
    ));
    assert!(!session.state().has_behaviour(RlvBehaviour::Fly));
    assert!(session.state().blocked_objects().is_blocked(CUFFS));
    assert_ne!(session.revision(), revision);
    assert_eq!(
        apply(session.state_mut(), CUFFS, "fly=n")?,
        RlvOutcome::FailedBlocked
    );
    // Nothing left to resolve: a later report changes nothing.
    assert!(!resolve_blocked_object(
        &mut session,
        &report(&[(CUFFS, "Cuffs")]),
        None
    ));
    Ok(())
}
