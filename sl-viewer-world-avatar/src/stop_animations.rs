//! **Stop animating me**: the way out of an animation nobody will stop.
//!
//! Both grids keep a script's animation playing after its object is gone, and
//! on Second Life an `llSetAnimationOverride` posture stays until it is reset
//! (`book/src/gridspec/avatars.md` § Animations, measured by the `animations`
//! conformance case). The reference's answer is `LLAgent::stopCurrentAnimations`,
//! offered under Avatar ▸ Avatar Health as *Stop Avatar Animations*
//! (`Tools.StopAllAnimations` with `stop`) and *Stop Avatar Animations & Revoke
//! Permissions* (with `stoprevoke`). It does, in this order:
//!
//! 1. stops every animation of the own avatar's signalled set except
//!    `do_not_disturb` and `sit_ground_constrained`, locally and in one
//!    `AgentAnimation` (none is sent for an empty list) — the ground sit stays
//!    because viewers read whether an avatar sits from that animation;
//! 2. sends the **reset**: one `AgentAnimation` stopping the nil id
//!    (`sendAnimationStateReset`), measured to clear Second Life's posture
//!    override and to change nothing on OpenSim;
//! 3. for the revoking variant, and only while `RevokePermsOnStopAnimation` is
//!    on (the default), revokes `TRIGGER_ANIMATION` and `OVERRIDE_ANIMATIONS`
//!    from every script in the region (`RevokePermissions` naming the region's
//!    id), and stands the avatar up if it sits on an object, since the sit's
//!    auto-granted permission is gone with it;
//! 4. starts `stand` again, unless the avatar sits on the ground, because
//!    viewers are confused by an avatar with no animation at all.
//!
//! The reference's two Firestorm extras are left out on purpose: its
//! `FSPlayDefaultBentoAnimation` is off by default and this viewer has no such
//! option, and it re-asserts the animation overrider's *Always* animations,
//! which waits for an overrider (`viewer-animation-overrider`).

use bevy::prelude::*;
use sl_client_bevy::{
    AnimationKey, Command, ObjectKey, ScriptPermissions, SlAgentParcel, SlCommand, SlCurrentRegion,
    SlIdentity, SlRegionIdentity, Uuid,
};
use sl_viewer_settings::ViewerSettings;

use crate::animations::AnimationPlayback;

/// Whether *Stop Avatar Animations & Revoke Permissions* revokes the animation
/// permissions scripts hold — the reference's `RevokePermsOnStopAnimation`, on
/// by default there too. With it off, both entries only stop.
pub const SETTING_REVOKE_PERMS_ON_STOP_ANIMATION: &str = "RevokePermsOnStopAnimation";

/// The settings section the setting is stored in.
const ANIMATION_SECTION: &[&str] = &["animation"];

/// The built-ins a stop leaves playing, by their [`sl_anim`] registry names:
/// `ANIM_AGENT_DO_NOT_DISTURB` and `ANIM_AGENT_SIT_GROUND_CONSTRAINED`.
const KEPT_ANIMATIONS: [&str; 2] = ["do_not_disturb", "sit_ground_constrained"];

/// The built-in whose presence means the avatar sits on the ground, which the
/// reference does not stand back up after a stop.
const GROUND_SIT: &str = "sit_ground_constrained";

/// The built-in started again after a stop.
const STAND: &str = "stand";

/// Ask for the own avatar's animations to be stopped.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct StopOwnAnimations {
    /// Whether this is the revoking variant. It revokes only while
    /// [`SETTING_REVOKE_PERMS_ON_STOP_ANIMATION`] is on.
    pub revoke: bool,
}

/// Registers [`SETTING_REVOKE_PERMS_ON_STOP_ANIMATION`].
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        ANIMATION_SECTION,
        SETTING_REVOKE_PERMS_ON_STOP_ANIMATION,
        sl_settings::SettingValue::Bool(true),
        "setting-desc-RevokePermsOnStopAnimation",
    );
}

/// The id of the built-in named `name`; every name used here is one, which a
/// unit test holds.
fn builtin(name: &str) -> Option<Uuid> {
    sl_anim::builtin_animation_by_name(name).map(|builtin| builtin.id)
}

/// What a stop does to a signalled set.
#[derive(Debug, Clone, PartialEq, Eq)]
struct StopPlan {
    /// The animations to stop, in the order given.
    stops: Vec<Uuid>,
    /// Whether `stand` is started again afterwards.
    restore_stand: bool,
}

/// What a stop does to the signalled set `signalled`: stop all of it but the
/// [`KEPT_ANIMATIONS`], and start `stand` again unless the avatar sits on the
/// ground.
fn plan_stop(signalled: &[Uuid]) -> StopPlan {
    let kept: Vec<Uuid> = KEPT_ANIMATIONS.into_iter().filter_map(builtin).collect();
    let ground_sit = builtin(GROUND_SIT);
    StopPlan {
        stops: signalled
            .iter()
            .copied()
            .filter(|id| !kept.contains(id))
            .collect(),
        restore_stand: !signalled.iter().any(|&id| Some(id) == ground_sit),
    }
}

/// The animation permissions a revoke takes back: the only two a simulator
/// honours in a `RevokePermissions`.
const fn animation_permissions() -> ScriptPermissions {
    ScriptPermissions(ScriptPermissions::TRIGGER_ANIMATION | ScriptPermissions::OVERRIDE_ANIMATIONS)
}

/// What a stop reads of the own agent, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct OwnAgent<'w, 's> {
    /// Who the own agent is.
    identity: Res<'w, SlIdentity>,
    /// Whether it sits on an object.
    parcel: Res<'w, SlAgentParcel>,
    /// The region it is in, whose id a region-wide revoke names.
    regions: Query<'w, 's, &'static SlRegionIdentity, With<SlCurrentRegion>>,
    /// Whether the revoking stop revokes.
    settings: Option<Res<'w, ViewerSettings>>,
}

/// Carry out each [`StopOwnAnimations`]; see the module documentation for the
/// steps and their order.
pub(crate) fn stop_own_animations(
    mut requests: MessageReader<StopOwnAnimations>,
    time: Res<Time>,
    agent: OwnAgent,
    mut playback: ResMut<AnimationPlayback>,
    mut writer: MessageWriter<SlCommand>,
) {
    let OwnAgent {
        identity,
        parcel,
        regions,
        settings,
    } = agent;
    for request in requests.read() {
        let Some(own) = identity.agent_id else {
            warn!("asked to stop the own avatar's animations before logging in");
            continue;
        };
        let plan = plan_stop(&playback.signalled_animations(own));
        playback.stop_locally(own, &plan.stops, time.elapsed_secs());
        if !plan.stops.is_empty() {
            writer.write(SlCommand(Command::SetAnimations(
                plan.stops
                    .iter()
                    .map(|&id| (AnimationKey::from(id), false))
                    .collect(),
            )));
        }
        writer.write(SlCommand(Command::StopAnimation(AnimationKey::from(
            Uuid::nil(),
        ))));
        let revoke = request.revoke
            && settings.as_deref().is_none_or(|settings| {
                settings
                    .store()
                    .get_bool(SETTING_REVOKE_PERMS_ON_STOP_ANIMATION)
                    .unwrap_or(true)
            });
        if revoke {
            match regions.iter().next().map(|region| region.0.region_id) {
                Some(region_id) if !region_id.is_nil() => {
                    writer.write(SlCommand(Command::RevokeScriptPermissions {
                        object_id: ObjectKey::from(region_id),
                        permissions: animation_permissions(),
                    }));
                    if parcel.0.seated_on.is_some() {
                        writer.write(SlCommand(Command::Stand));
                    }
                }
                _unknown => warn!(
                    "the current region's id is not known yet, so the animation permissions \
                     scripts hold could not be revoked"
                ),
            }
        }
        if plan.restore_stand
            && let Some(stand) = builtin(STAND)
        {
            writer.write(SlCommand(Command::PlayAnimation(AnimationKey::from(stand))));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        GROUND_SIT, KEPT_ANIMATIONS, SETTING_REVOKE_PERMS_ON_STOP_ANIMATION, STAND,
        StopOwnAnimations, StopPlan, builtin, plan_stop, register_settings, stop_own_animations,
    };
    use crate::animations::AnimationPlayback;
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, Command, GridCoordinates, Maturity, ObjectKey, ProductType, RegionHandle,
        RegionIdentity, RegionName, RegionTerrainComposition, SlAgentParcel, SlCommand,
        SlCurrentRegion, SlIdentity, SlRegionIdentity, Uuid,
    };
    use sl_viewer_settings::ViewerSettings;

    /// A boxed error so tests can use `?`.
    type TestError = Box<dyn core::error::Error>;

    /// The own agent of the test app.
    fn own() -> AgentKey {
        AgentKey::from(Uuid::from_u128(0xA1))
    }

    /// The region the test app is in.
    fn region_id() -> Uuid {
        Uuid::from_u128(0xBEEF)
    }

    /// A dance a script started.
    fn dance() -> Uuid {
        Uuid::from_u128(0xDA)
    }

    /// The id of the built-in `name`, or an error naming it.
    fn named(name: &str) -> Result<Uuid, TestError> {
        Ok(builtin(name).ok_or_else(|| format!("`{name}` is not a built-in"))?)
    }

    /// One command as the tests compare it ([`Command`] has no `PartialEq`).
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Sent {
        /// `SetAnimations`, as `(animation, start)` pairs.
        Animations(Vec<(Uuid, bool)>),
        /// `StopAnimation`.
        Stop(Uuid),
        /// `PlayAnimation`.
        Play(Uuid),
        /// `RevokeScriptPermissions`, target and bits.
        Revoke(Uuid, i32),
        /// `Stand`.
        Stand,
        /// Anything else, by name.
        Other(String),
    }

    impl From<Command> for Sent {
        fn from(command: Command) -> Self {
            match command {
                Command::SetAnimations(pairs) => Self::Animations(
                    pairs
                        .into_iter()
                        .map(|(animation, start)| (animation.uuid(), start))
                        .collect(),
                ),
                Command::StopAnimation(animation) => Self::Stop(animation.uuid()),
                Command::PlayAnimation(animation) => Self::Play(animation.uuid()),
                Command::RevokeScriptPermissions {
                    object_id,
                    permissions,
                } => Self::Revoke(object_id.uuid(), permissions.0),
                Command::Stand => Self::Stand,
                other => Self::Other(format!("{other:?}")),
            }
        }
    }

    /// Every name the stop looks up is a built-in, so none of them silently
    /// never matches.
    #[test]
    fn every_named_animation_is_a_builtin() -> Result<(), TestError> {
        for name in KEPT_ANIMATIONS.into_iter().chain([GROUND_SIT, STAND]) {
            let _id = named(name)?;
        }
        Ok(())
    }

    /// Everything but do-not-disturb and the ground sit is stopped, and
    /// `stand` comes back while the avatar is not on the ground.
    #[test]
    fn the_plan_keeps_do_not_disturb_and_the_ground_sit() -> Result<(), TestError> {
        let stand = named(STAND)?;
        let busy = named("do_not_disturb")?;
        assert_eq!(
            plan_stop(&[stand, dance(), busy]),
            StopPlan {
                stops: vec![stand, dance()],
                restore_stand: true,
            }
        );
        let ground = named(GROUND_SIT)?;
        assert_eq!(
            plan_stop(&[ground, dance()]),
            StopPlan {
                stops: vec![dance()],
                restore_stand: false,
            }
        );
        assert_eq!(
            plan_stop(&[]),
            StopPlan {
                stops: Vec::new(),
                restore_stand: true,
            }
        );
        Ok(())
    }

    /// The current region of the test app.
    fn region() -> RegionIdentity {
        RegionIdentity {
            sim_name: RegionName::try_new("Stop Region").ok(),
            region_id: region_id(),
            region_handle: RegionHandle::from_grid(1000, 1000),
            grid_coordinates: GridCoordinates::new(1000, 1000),
            region_flags: sl_client_bevy::RegionFlags::default(),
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
        }
    }

    /// An app with the stop system, logged in as [`own`] in [`region`], its
    /// signalled set `signalled`, sitting on an object when `seated`.
    fn app(signalled: &[Uuid], seated: bool) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_message::<StopOwnAnimations>()
            .add_message::<SlCommand>()
            .insert_resource(SlIdentity {
                agent_id: Some(own()),
                ..SlIdentity::default()
            })
            .insert_resource(ViewerSettings::declared_for_test(&[register_settings]))
            .add_systems(Update, stop_own_animations);
        let mut parcel = SlAgentParcel::default();
        if seated {
            parcel.0.seated_on = Some(ObjectKey::from(Uuid::from_u128(0x5EA7)));
        }
        app.insert_resource(parcel);
        let mut playback = AnimationPlayback::default();
        let pairs: Vec<(Uuid, i32)> = signalled.iter().map(|&id| (id, 1)).collect();
        playback.apply_signalled(own(), &pairs, 0.0);
        app.insert_resource(playback);
        let _region = app
            .world_mut()
            .spawn((SlRegionIdentity(region()), SlCurrentRegion));
        app
    }

    /// Ask the app for one stop and return what it sent.
    fn stop(app: &mut App, revoke: bool) -> Vec<Sent> {
        let _id = app.world_mut().write_message(StopOwnAnimations { revoke });
        app.update();
        app.world_mut()
            .resource_mut::<Messages<SlCommand>>()
            .drain()
            .map(|command| Sent::from(command.0))
            .collect()
    }

    /// The plain stop: the set's stop, the reset and `stand` again, and the
    /// set eases out locally at once.
    #[test]
    fn the_stop_sends_the_stops_the_reset_and_stand() -> Result<(), TestError> {
        let stand = named(STAND)?;
        let mut app = app(&[stand, dance()], false);
        let sent = stop(&mut app, false);
        let mut stops = vec![stand, dance()];
        stops.sort_unstable();
        assert_eq!(
            sent,
            vec![
                Sent::Animations(stops.into_iter().map(|id| (id, false)).collect()),
                Sent::Stop(Uuid::nil()),
                Sent::Play(stand),
            ]
        );
        let playback = app.world().resource::<AnimationPlayback>();
        assert!(
            !playback.is_playing(own(), stand) && !playback.is_playing(own(), dance()),
            "nothing of the set is left playing"
        );
        let mut stated = vec![stand, dance()];
        stated.sort_unstable();
        assert_eq!(
            playback.signalled_animations(own()),
            stated,
            "the stated set is the simulator's to change"
        );
        // So a second stop, before the simulator says anything, stops it all
        // again, as the reference's does.
        let again = stop(&mut app, false);
        assert_eq!(again.first(), sent.first());
        Ok(())
    }

    /// The revoking stop also revokes the animation permissions region-wide,
    /// and stands an avatar up from an object.
    #[test]
    fn the_revoking_stop_revokes_in_the_region_and_stands_up() -> Result<(), TestError> {
        let stand = named(STAND)?;
        let mut app = app(&[dance()], true);
        assert_eq!(
            stop(&mut app, true),
            vec![
                Sent::Animations(vec![(dance(), false)]),
                Sent::Stop(Uuid::nil()),
                Sent::Revoke(region_id(), 0x10 | 0x8000),
                Sent::Stand,
                Sent::Play(stand),
            ]
        );
        Ok(())
    }

    /// The plain stop never revokes, even with the preference on.
    #[test]
    fn the_plain_stop_never_revokes() -> Result<(), TestError> {
        let stand = named(STAND)?;
        let mut app = app(&[], true);
        assert_eq!(
            stop(&mut app, false),
            vec![Sent::Stop(Uuid::nil()), Sent::Play(stand)]
        );
        Ok(())
    }

    /// With the preference off, the revoking stop only stops; an empty set
    /// sends no stop list at all.
    #[test]
    fn the_preference_turns_the_revoke_off() -> Result<(), TestError> {
        let stand = named(STAND)?;
        let mut app = app(&[], true);
        app.world_mut().resource_mut::<ViewerSettings>().set(
            sl_settings::Scope::Global,
            SETTING_REVOKE_PERMS_ON_STOP_ANIMATION,
            sl_settings::SettingValue::Bool(false),
        );
        assert_eq!(
            stop(&mut app, true),
            vec![Sent::Stop(Uuid::nil()), Sent::Play(stand)]
        );
        Ok(())
    }

    /// A ground-sitting avatar keeps its ground sit and is not stood back up.
    #[test]
    fn a_ground_sit_survives_the_stop() -> Result<(), TestError> {
        let ground = named(GROUND_SIT)?;
        let mut app = app(&[ground, dance()], false);
        assert_eq!(
            stop(&mut app, false),
            vec![
                Sent::Animations(vec![(dance(), false)]),
                Sent::Stop(Uuid::nil()),
            ]
        );
        let playback = app.world().resource::<AnimationPlayback>();
        assert!(
            playback.is_playing(own(), ground),
            "the ground sit keeps playing"
        );
        assert!(!playback.is_playing(own(), dance()), "the dance is stopped");
        Ok(())
    }
}
