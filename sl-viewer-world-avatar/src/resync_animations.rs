//! **Resync Animations**: start every animation in view again from the top.
//!
//! Looped animations that were started at different moments — the two halves
//! of a couple dance, the poses of a furniture set, the dancers of a machinima
//! shot — drift apart on each viewer, because each motion's clock starts when
//! this viewer first heard of it. The reference's answer is World ▸ *Resync
//! Animations* (`Ctrl+S`, `Tools.ResyncAnimations`, Firestorm's
//! `FSToolsResyncAnimations`): for every avatar object in view it walks the
//! signalled set (`mPlayingAnimations`) and calls `stopMotion(id, true)` and
//! `startMotion(id)` on each, so every one of them restarts at once.
//!
//! It is purely local: nothing goes on the wire, and only this viewer's
//! picture changes. Pressing it again simply restarts everything again.
//!
//! What a restart does here ([`AnimationPlayback::resync`],
//! and the animesh half, `ControlAvatarState::resync`):
//!
//! - every avatar in view (one with a rendered body), and every animesh in
//!   view (a control avatar is an avatar object to the reference), has each
//!   animation of the set the simulator last stated restarted: sampled from
//!   time zero, eased in again, its walk-speed skew dropped, and stamped as
//!   newly activated in UUID order, the order the reference's walk over its
//!   sorted set pushes them to the front of the active list in;
//! - that includes one the set still lists but that is not playing any more —
//!   stopped locally from the Animation Explorer, or a gesture that has played
//!   out — because the reference's signalled set holds those as well;
//! - an animation the simulator has dropped keeps easing out, and the own
//!   avatar's client-driven locomotion and typing animations (which stand in
//!   for a simulator that says nothing, and which the reference does not
//!   have) are left alone.
//!
//! One deliberate difference: the reference's `stopMotion` and `startMotion` on
//! the own avatar run the agent's hooks for a few built-ins — stopping `away`
//! clears the away state and starting it sets it again, stopping `standup`
//! sends a finish-animation control flag — and route through the animation
//! overrider. A restart here is a restart of playback only and never reaches
//! those, so a resync cannot change the own avatar's state or send anything.

use bevy::prelude::*;
use sl_viewer_world_api::{AvatarState, ObjectState};

use crate::animations::AnimationPlayback;
use crate::animesh::ControlAvatarState;

/// Ask for every animation in view to be restarted.
#[derive(Message, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ResyncAnimations;

/// What a resync reads to tell which avatars and animesh are in view, bundled
/// as one [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct InView<'w> {
    /// The avatars with a rendered body.
    avatars: Res<'w, AvatarState>,
    /// The objects, through which an animesh part resolves to its root.
    objects: Res<'w, ObjectState>,
}

/// Carry out each [`ResyncAnimations`]: restart every avatar's and every
/// animesh's animations at this frame's time. Several requests in one frame
/// restart once, as they would all start at the same moment anyway.
pub(crate) fn resync_animations(
    mut requests: MessageReader<ResyncAnimations>,
    time: Res<Time>,
    in_view: InView,
    mut playback: ResMut<AnimationPlayback>,
    mut control: ResMut<ControlAvatarState>,
) {
    if requests.read().count() == 0 {
        return;
    }
    let now = time.elapsed_secs();
    let avatars = playback.resync(now, |agent| in_view.avatars.body_root_of(agent).is_some());
    let parts = control.parts_in_view(&in_view.objects);
    let animesh = control.resync(now, |part| parts.contains(&part));
    info!("resync animations: restarted {avatars} avatar and {animesh} animesh animations");
}

#[cfg(test)]
mod tests {
    use super::{ResyncAnimations, resync_animations};
    use crate::animations::AnimationPlayback;
    use crate::animesh::ControlAvatarState;
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{AgentKey, Uuid};
    use sl_viewer_world_api::{AvatarState, ObjectState};

    /// An avatar in view.
    fn dancer() -> AgentKey {
        AgentKey::from(Uuid::from_u128(0xA1))
    }

    /// Another avatar in view.
    fn partner() -> AgentKey {
        AgentKey::from(Uuid::from_u128(0xA2))
    }

    /// A looping dance.
    fn dance() -> Uuid {
        Uuid::from_u128(0xDA)
    }

    /// A second animation, with a higher UUID than [`dance`].
    fn smile() -> Uuid {
        Uuid::from_u128(0xF0)
    }

    /// `agent`'s merged set as `(animation, start, recency order)`, in
    /// animation order.
    fn starts(playback: &AnimationPlayback, agent: AgentKey) -> Vec<(Uuid, f32, u64)> {
        let mut set: Vec<(Uuid, f32, u64)> = playback
            .merged_active(agent)
            .into_iter()
            .map(|(id, play)| (id, play.start(), play.order()))
            .collect();
        set.sort_unstable_by_key(|&(id, _start, _order)| id);
        set
    }

    /// Two avatars that started one dance seconds apart start it again at one
    /// moment, and keep the sequence number they were stated with, so the next
    /// statement leaves them running.
    #[test]
    fn a_resync_restarts_every_avatar_at_one_moment() {
        let mut playback = AnimationPlayback::default();
        playback.apply_signalled(dancer(), &[(dance(), 3)], 1.0);
        playback.apply_signalled(partner(), &[(dance(), 7)], 4.5);
        assert_eq!(playback.resync(10.0, |_agent| true), 2);
        for agent in [dancer(), partner()] {
            let set = starts(&playback, agent);
            assert_eq!(set.len(), 1, "one animation for {agent}");
            assert!(
                set.iter()
                    .all(|&(_id, start, _order)| (start - 10.0).abs() < f32::EPSILON),
                "{agent} restarted at the resync: {set:?}"
            );
        }
        // The simulator restating the set as it was changes nothing.
        playback.apply_signalled(dancer(), &[(dance(), 3)], 12.0);
        assert!(
            starts(&playback, dancer())
                .iter()
                .all(|&(_id, start, _order)| (start - 10.0).abs() < f32::EPSILON),
            "an unchanged statement does not restart it a second time"
        );
    }

    /// Within one avatar, the highest UUID is the most recently activated
    /// afterwards, whatever the order before.
    #[test]
    fn the_restart_activates_in_uuid_order() {
        let mut playback = AnimationPlayback::default();
        playback.apply_signalled(dancer(), &[(smile(), 1)], 0.0);
        playback.apply_signalled(dancer(), &[(smile(), 1), (dance(), 1)], 2.0);
        let before = starts(&playback, dancer());
        assert!(
            before.first().map(|&(_id, _start, order)| order)
                > before.get(1).map(|&(_id, _start, order)| order),
            "the dance, started last, is the more recent before: {before:?}"
        );
        let _restarted = playback.resync(5.0, |_agent| true);
        let after = starts(&playback, dancer());
        assert!(
            after.first().map(|&(_id, _start, order)| order)
                < after.get(1).map(|&(_id, _start, order)| order),
            "the higher UUID is the more recent after: {after:?}"
        );
    }

    /// A local stop is undone by a resync while the simulator still lists the
    /// animation; one the simulator dropped keeps easing out.
    #[test]
    fn a_resync_starts_the_signalled_set_and_nothing_else() {
        let mut playback = AnimationPlayback::default();
        playback.apply_signalled(dancer(), &[(dance(), 1), (smile(), 1)], 0.0);
        playback.apply_signalled(dancer(), &[(dance(), 1)], 1.0);
        playback.stop_locally(dancer(), &[dance()], 2.0);
        assert!(
            !playback.is_playing(dancer(), dance()),
            "the dance was stopped locally"
        );
        assert!(
            !playback.is_playing(dancer(), smile()),
            "the smile was dropped"
        );
        assert_eq!(playback.resync(3.0, |_agent| true), 1);
        assert!(
            playback.is_playing(dancer(), dance()),
            "the locally stopped dance plays again"
        );
        assert!(
            !playback.is_playing(dancer(), smile()),
            "the dropped smile is not started again"
        );
        assert_eq!(playback.signalled_animations(dancer()), vec![dance()]);
    }

    /// An avatar that is not in view is not restarted.
    #[test]
    fn only_avatars_in_view_are_restarted() {
        let mut playback = AnimationPlayback::default();
        playback.apply_signalled(dancer(), &[(dance(), 1)], 0.0);
        playback.apply_signalled(partner(), &[(dance(), 1)], 0.0);
        assert_eq!(playback.resync(6.0, |agent| agent == dancer()), 1);
        assert_eq!(starts(&playback, dancer()), vec![(dance(), 6.0, 2)]);
        assert_eq!(starts(&playback, partner()), vec![(dance(), 0.0, 1)]);
    }

    /// The system asks the world which avatars are in view: one without a
    /// rendered body, as every avatar of a bare app is, is left alone however
    /// many requests arrive. What a restart does is covered above.
    #[test]
    fn the_system_leaves_avatars_out_of_view_alone() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_message::<ResyncAnimations>()
            .init_resource::<AvatarState>()
            .init_resource::<ObjectState>()
            .init_resource::<ControlAvatarState>()
            .add_systems(Update, resync_animations);
        let mut playback = AnimationPlayback::default();
        playback.apply_signalled(dancer(), &[(dance(), 1)], 0.0);
        app.insert_resource(playback);
        app.update();
        let _first = app.world_mut().write_message(ResyncAnimations);
        let _second = app.world_mut().write_message(ResyncAnimations);
        app.update();
        let playback = app.world().resource::<AnimationPlayback>();
        assert_eq!(
            starts(playback, dancer()),
            vec![(dance(), 0.0, 0)],
            "an avatar without a rendered body is not in view"
        );
    }
}
