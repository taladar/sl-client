//! The display filter over a world holding a nearby stranger, a distant
//! resident and the user, under the restrictions each test sends.

use bevy::ecs::system::SystemState;
use bevy::prelude::*;
use pretty_assertions::assert_eq;
use sl_client_bevy::{AgentKey, SlIdentity, Uuid};
use sl_rlv::{RlvHoverTextPlace, RlvState, anonym, parse_chat_line};

use super::RlvDisplayFilter;
use crate::AvatarState;
use crate::rlv::RlvDisplayRules;
use crate::world_vocabulary::AvatarEntities;

/// The error every test returns.
type TestError = Box<dyn core::error::Error>;

/// The object every restriction comes from.
const COLLAR: Uuid = Uuid::from_u128(1);
/// The user.
const OWN: Uuid = Uuid::from_u128(2);
/// A resident standing nearby.
const NEARBY: Uuid = Uuid::from_u128(3);
/// A resident somewhere else on the grid.
const DISTANT: Uuid = Uuid::from_u128(4);
/// The nearby resident's legacy name.
const NEARBY_NAME: &str = "Nearby Resident";

/// A world under the restrictions of `line`, sent by [`COLLAR`].
fn world_holding(line: &str) -> Result<World, TestError> {
    let mut state = RlvState::new();
    for command in parse_chat_line(line).ok_or("not an RLV line")? {
        state.apply(COLLAR, &command?);
    }
    let mut world = World::new();
    world.insert_resource(RlvDisplayRules::of(&state));
    world.insert_resource(SlIdentity {
        agent_id: Some(AgentKey::from(OWN)),
        ..SlIdentity::default()
    });
    let mut avatars = AvatarState::default();
    avatars.coarse.insert(
        AgentKey::from(NEARBY),
        AvatarEntities {
            anchor: Entity::PLACEHOLDER,
            label: Entity::PLACEHOLDER,
        },
    );
    avatars.note_legacy_name(AgentKey::from(NEARBY), NEARBY_NAME);
    world.insert_resource(avatars);
    Ok(world)
}

/// Run `check` with the world's filter and name cache.
fn with_filter<T>(
    world: &mut World,
    check: impl FnOnce(&RlvDisplayFilter, &AvatarState) -> T,
) -> Result<T, TestError> {
    let mut state = SystemState::<(RlvDisplayFilter, Res<AvatarState>)>::new(world);
    let (filter, avatars) = state.get(world)?;
    Ok(check(&filter, &avatars))
}

/// With nothing held every name comes through as it was.
#[test]
fn nothing_held_names_everyone() -> Result<(), TestError> {
    let mut world = world_holding("@notify:1=add")?;
    let names = with_filter(&mut world, |filter, avatars| {
        (
            filter
                .sender_name(avatars, AgentKey::from(NEARBY), "Shown")
                .into_owned(),
            filter.filter_text("Nearby Resident waves", avatars),
        )
    })?;
    assert_eq!(
        names,
        ("Shown".to_owned(), "Nearby Resident waves".to_owned())
    );
    Ok(())
}

/// `@shownames` turns a nearby sender into their anonym, and leaves alone
/// someone too far away to be picked out, and the user.
#[test]
fn shownames_anonymises_only_nearby_senders() -> Result<(), TestError> {
    let mut world = world_holding("@shownames=n")?;
    let (nearby, distant, own) = with_filter(&mut world, |filter, avatars| {
        (
            filter
                .sender_name(avatars, AgentKey::from(NEARBY), "Shown")
                .into_owned(),
            filter
                .sender_name(avatars, AgentKey::from(DISTANT), "Far Away")
                .into_owned(),
            filter
                .sender_name(avatars, AgentKey::from(OWN), "Me")
                .into_owned(),
        )
    })?;
    assert_eq!(nearby, anonym::anonym(NEARBY_NAME));
    assert_eq!(distant, "Far Away");
    assert_eq!(own, "Me");
    Ok(())
}

/// An alert's words lose a nearby resident's name under `@shownames`.
#[test]
fn free_text_loses_nearby_names() -> Result<(), TestError> {
    let mut world = world_holding("@shownames=n")?;
    let text = with_filter(&mut world, |filter, avatars| {
        filter.filter_text("Nearby Resident has entered", avatars)
    })?;
    assert_eq!(text, format!("{} has entered", anonym::anonym(NEARBY_NAME)));
    Ok(())
}

/// `@showhovertextworld` hides an object's floating text in the world and
/// keeps it on a HUD; `@shownames` takes the names out of what is drawn.
#[test]
fn hover_text_is_hidden_or_filtered() -> Result<(), TestError> {
    let object = Uuid::from_u128(9);
    let mut world = world_holding("@showhovertextworld=n")?;
    let (in_world, on_hud) = with_filter(&mut world, |filter, avatars| {
        (
            filter.hover_text(object, RlvHoverTextPlace::World, "Sale", avatars),
            filter.hover_text(object, RlvHoverTextPlace::Hud, "Sale", avatars),
        )
    })?;
    assert_eq!(in_world, None);
    assert_eq!(on_hud.as_deref(), Some("Sale"));

    let mut world = world_holding("@shownames=n")?;
    let text = with_filter(&mut world, |filter, avatars| {
        filter.hover_text(
            object,
            RlvHoverTextPlace::World,
            "Owned by Nearby Resident",
            avatars,
        )
    })?;
    assert_eq!(
        text,
        Some(format!("Owned by {}", anonym::anonym(NEARBY_NAME)))
    );
    Ok(())
}
