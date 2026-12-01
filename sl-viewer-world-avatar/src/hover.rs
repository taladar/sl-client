//! The account **hover height**: the offset a resident sets to raise or lower
//! their avatar, taken from the grid and added to where the body is drawn.
//!
//! It is distinct from the shape's `Hover` visual param, which is part of the
//! resolved root drop. The two add, as in the reference
//! (`LLVOAvatar::updateRootPositionAndRotation`).
//!
//! An avatar's offset is the `AppearanceHover` block of its appearance, and an
//! appearance without the block means zero, as from a region that does not
//! support hover height.
//!
//! That goes for our own avatar too. The reference ignores the block there,
//! because it keeps the value in its own settings and sends it at each login.
//! This viewer has no such setting, so the block is what everybody else sees us
//! at. The account's `AgentPreferences` are no substitute: Second Life's
//! `AgentStateUpdate` states a hover height of zero on every arrival, also
//! where a teleport has kept a raised avatar raised (aditi, 2026-12-01).

use bevy::prelude::*;
use sl_client_bevy::{AvatarAppearance, SlEvent, SlSessionEvent};
use sl_viewer_world_api::AvatarState;

use crate::avatars::{PlantedAnchors, replant_body};

/// The offset an appearance states, in metres up, or `None` for an appearance
/// with no visual params, which is discarded whole.
fn appearance_offset(appearance: &AvatarAppearance) -> Option<f32> {
    appearance.has_visual_params().then(|| {
        appearance
            .hover_height
            .as_ref()
            .map(|hover| hover.z)
            .filter(|metres| metres.is_finite())
            .unwrap_or(0.0)
    })
}

/// Take every avatar's hover offset from its appearance and re-plant the bodies
/// it moves. Nothing is written while an offset is unchanged.
pub(crate) fn ingest_hover_offsets(
    mut events: MessageReader<SlEvent>,
    mut state: ResMut<AvatarState>,
    mut anchors: PlantedAnchors,
) {
    for event in events.read() {
        let SlSessionEvent::AvatarAppearance(appearance) = &event.0 else {
            continue;
        };
        let agent = appearance.avatar_id;
        let Some(offset) = appearance_offset(appearance) else {
            continue;
        };
        if (state.hover_offset(agent) - offset).abs() <= f32::EPSILON {
            continue;
        }
        let lift = state.set_hover_offset(agent, offset);
        debug!("hover offset of {agent}: {offset} m");
        replant_body(&state, &mut anchors, agent, lift);
    }
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, AvatarAppearance, SlEvent, SlSessionEvent, TextureEntry, Uuid, Vector,
    };
    use sl_viewer_world_api::{
        AvatarAnchor, AvatarEntities, AvatarInterp, AvatarMotion, AvatarState,
    };

    use super::ingest_hover_offsets;

    /// One of the two avatars.
    const BYSTANDER: u128 = 7;
    /// The avatar whose appearance arrives.
    const OTHER: u128 = 8;

    /// The agent key of one of the two test avatars.
    fn agent(id: u128) -> AgentKey {
        AgentKey::from(Uuid::from_u128(id))
    }

    /// An app running the ingest, with both avatars spawned at the origin and
    /// dead-reckoned. Returns the two anchors, the bystander's first.
    fn app() -> (App, Entity, Entity) {
        let mut app = App::new();
        app.add_message::<SlEvent>();
        app.init_resource::<AvatarState>();
        app.add_systems(Update, ingest_hover_offsets);
        let [bystander, other] = [BYSTANDER, OTHER].map(|id| {
            let object =
                sl_viewer_world_objects::objects::fixture_object(sl_client_bevy::pcode::AVATAR);
            let motion = AvatarMotion::from_object(&object, true);
            let interp = AvatarInterp::seeded(&motion, 0.0, Vec3::ZERO);
            let world = app.world_mut();
            let anchor = world
                .spawn((Transform::default(), AvatarAnchor, interp))
                .id();
            let label = world.spawn_empty().id();
            let _previous = world
                .resource_mut::<AvatarState>()
                .objects
                .insert(agent(id), AvatarEntities { anchor, label });
            anchor
        });
        (app, bystander, other)
    }

    /// Deliver `event` and run a frame.
    fn deliver(app: &mut App, event: SlSessionEvent) {
        let _written = app.world_mut().write_message(SlEvent(event));
        app.update();
    }

    /// An appearance of avatar `id` with `params` visual params and the
    /// `AppearanceHover` block `hover`.
    fn appearance(id: u128, params: usize, hover: Option<f32>) -> SlSessionEvent {
        SlSessionEvent::AvatarAppearance(Box::new(AvatarAppearance {
            avatar_id: agent(id),
            is_trial: false,
            texture_entry: TextureEntry { faces: Vec::new() },
            visual_params: vec![128; params],
            appearance_version: None,
            cof_version: None,
            appearance_flags: None,
            hover_height: hover.map(|z| Vector { x: 0.0, y: 0.0, z }),
            attachments: Vec::new(),
        }))
    }

    /// How high the anchor stands, after checking the dead-reckoner's
    /// interpolation agrees, as it writes the anchor from that every frame.
    fn height(app: &App, anchor: Entity) -> Option<f32> {
        let transform = app.world().get::<Transform>(anchor)?;
        let interp = app.world().get::<AvatarInterp>(anchor)?;
        assert_eq!(interp.rendered_translation, transform.translation);
        assert_eq!(interp.target_translation, transform.translation);
        Some(transform.translation.y)
    }

    /// An avatar stands at the height its appearance states, and back at zero
    /// when a later appearance states none. One with no visual params, or one
    /// of another avatar, changes nothing.
    #[test]
    fn an_avatar_follows_its_appearance() {
        let (mut app, bystander, other) = app();
        deliver(&mut app, appearance(OTHER, 218, Some(0.5)));
        assert_eq!(height(&app, other), Some(0.5));
        assert_eq!(height(&app, bystander), Some(0.0));
        deliver(&mut app, appearance(OTHER, 0, None));
        assert_eq!(height(&app, other), Some(0.5));
        deliver(&mut app, appearance(OTHER, 218, None));
        assert_eq!(height(&app, other), Some(0.0));
    }

    /// The offset lowers both drops an anchor is placed by: the standing one,
    /// resolved or at rest, and the seated one. A sphere has no seat drop and
    /// stays where its seat puts it.
    #[test]
    fn the_offset_is_taken_off_the_standing_and_seated_drops() {
        let mut state = AvatarState::default();
        let lift = state.set_hover_offset(agent(OTHER), 0.5);
        assert_eq!(lift.to_bits(), 0.5_f32.to_bits());
        assert_eq!(
            state.plant_drop(agent(OTHER), 1.0).to_bits(),
            0.5_f32.to_bits()
        );
        let _previous = state.root_drops.insert(agent(OTHER), 2.0);
        assert_eq!(
            state.plant_drop(agent(OTHER), 1.0).to_bits(),
            1.5_f32.to_bits()
        );

        let mut world = World::new();
        let anchor = world.spawn_empty().id();
        let label = world.spawn_empty().id();
        let _previous = state
            .objects
            .insert(agent(OTHER), AvatarEntities { anchor, label });
        let object =
            sl_viewer_world_objects::objects::fixture_object(sl_client_bevy::pcode::AVATAR);
        let _previous = state.seated.insert(
            agent(OTHER),
            sl_viewer_world_api::SeatedTarget {
                seat: object.scoped_parent_id(),
                offset: Transform::default(),
            },
        );
        let seat_drops = |state: &AvatarState| -> Vec<u32> {
            state
                .seated_placements()
                .map(|(_, _, _, drop)| drop.to_bits())
                .collect()
        };
        assert_eq!(seat_drops(&state), vec![0.0_f32.to_bits()]);
        let _previous = state.seat_drops.insert(agent(OTHER), 1.0);
        assert_eq!(seat_drops(&state), vec![0.5_f32.to_bits()]);
    }
}
