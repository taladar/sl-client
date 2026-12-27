//! An animation set: the reference's `AOSet` (`aoset.cpp`).
//!
//! A set holds one [`StateData`] per [`AoState`] — the animations that replace
//! one of the default motions (stand, walk, fly, …) — and the set-wide options
//! (override sits, be smart, no stands in mouselook). A state's list is a list
//! of [`Step`]s, each one animation or a group of animations that play
//! together, plus any number of [`Track`]s that play and cycle alongside the
//! list. The `Always` pseudo state overrides no motion and plays for as long
//! as the overrider is on.

use sl_client_bevy::{InventoryKey, Uuid};
use uuid::uuid;

/// `ANIM_AGENT_STAND`.
pub const ANIM_STAND: Uuid = uuid!("2408fe9e-df1d-1d7d-f4ff-1384fa7b350f");
/// `ANIM_AGENT_STAND_1`.
pub const ANIM_STAND_1: Uuid = uuid!("15468e00-3400-bb66-cecc-646d7c14458e");
/// `ANIM_AGENT_STAND_2`.
pub const ANIM_STAND_2: Uuid = uuid!("370f3a20-6ca6-9971-848c-9a01bc42ae3c");
/// `ANIM_AGENT_STAND_3`.
pub const ANIM_STAND_3: Uuid = uuid!("42b46214-4b44-79ae-deb8-0df61424ff4b");
/// `ANIM_AGENT_STAND_4`.
pub const ANIM_STAND_4: Uuid = uuid!("f22fed8b-a5ed-2c93-64d5-bdd8b93c889f");
/// `ANIM_AGENT_WALK`.
pub const ANIM_WALK: Uuid = uuid!("6ed24bd8-91aa-4b12-ccc7-c97c857ab4e0");
/// `ANIM_AGENT_WALK_NEW`.
pub const ANIM_WALK_NEW: Uuid = uuid!("33339176-7ddc-9397-94a4-bf3403cbc8f5");
/// `ANIM_AGENT_FEMALE_WALK`.
pub const ANIM_FEMALE_WALK: Uuid = uuid!("f5fc7433-043d-e819-8298-f519a119b688");
/// `ANIM_AGENT_FEMALE_WALK_NEW`.
pub const ANIM_FEMALE_WALK_NEW: Uuid = uuid!("d60c41d2-7c24-7074-d3fa-6101cea22a51");
/// `ANIM_AGENT_RUN`.
pub const ANIM_RUN: Uuid = uuid!("05ddbff8-aaa9-92a1-2b74-8fe77a29b445");
/// `ANIM_AGENT_RUN_NEW`.
pub const ANIM_RUN_NEW: Uuid = uuid!("1ab1b236-cd08-21e6-0cbc-0d923fc6eca2");
/// `ANIM_AGENT_FEMALE_RUN_NEW`.
pub const ANIM_FEMALE_RUN_NEW: Uuid = uuid!("85995026-eade-5d78-d364-94a64512cb66");
/// `ANIM_AGENT_SIT`.
pub const ANIM_SIT: Uuid = uuid!("1a5fe8ac-a804-8a5d-7cbd-56bd83184568");
/// `ANIM_AGENT_SIT_FEMALE`.
pub const ANIM_SIT_FEMALE: Uuid = uuid!("b1709c8d-ecd3-54a1-4f28-d55ac0840782");
/// `ANIM_AGENT_SIT_GENERIC`: the base pose under an overridden sit.
pub const ANIM_SIT_GENERIC: Uuid = uuid!("245f3c54-f1c0-bf2e-811f-46d8eeb386e7");
/// `ANIM_AGENT_SIT_GROUND`.
pub const ANIM_SIT_GROUND: Uuid = uuid!("1c7600d6-661f-b87b-efe2-d7421eb93c86");
/// `ANIM_AGENT_SIT_GROUND_CONSTRAINED`.
pub const ANIM_SIT_GROUND_CONSTRAINED: Uuid = uuid!("1a2bd58e-87ff-0df8-0b4c-53e047b0bb6e");
/// `ANIM_AGENT_CROUCH`.
pub const ANIM_CROUCH: Uuid = uuid!("201f3fdf-cb1f-dbec-201f-7333e328ae7c");
/// `ANIM_AGENT_CROUCHWALK`.
pub const ANIM_CROUCHWALK: Uuid = uuid!("47f5f6fb-22e5-ae44-f871-73aaaf4a6022");
/// `ANIM_AGENT_LAND`.
pub const ANIM_LAND: Uuid = uuid!("7a17b059-12b2-41b1-570a-186368b6aa6f");
/// `ANIM_AGENT_MEDIUM_LAND`.
pub const ANIM_MEDIUM_LAND: Uuid = uuid!("f4f00d6e-b9fe-9292-f4cb-0ae06ea58d57");
/// `ANIM_AGENT_STANDUP`.
pub const ANIM_STANDUP: Uuid = uuid!("3da1d753-028a-5446-24f3-9c9b856d9422");
/// `ANIM_AGENT_FALLDOWN`.
pub const ANIM_FALLDOWN: Uuid = uuid!("666307d9-a860-572d-6fd4-c3ab8865c094");
/// `ANIM_AGENT_HOVER_DOWN`.
pub const ANIM_HOVER_DOWN: Uuid = uuid!("20f063ea-8306-2562-0b07-5c853b37b31e");
/// `ANIM_AGENT_HOVER_UP`.
pub const ANIM_HOVER_UP: Uuid = uuid!("62c5de58-cb33-5743-3d07-9e4cd4352864");
/// `ANIM_AGENT_FLY`.
pub const ANIM_FLY: Uuid = uuid!("aec4610c-757f-bc4e-c092-c6e9caf18daf");
/// `ANIM_AGENT_FLYSLOW`.
pub const ANIM_FLYSLOW: Uuid = uuid!("2b5a38b2-5e00-3a97-a495-4c826bc443e6");
/// `ANIM_AGENT_HOVER`.
pub const ANIM_HOVER: Uuid = uuid!("4ae8016b-31b9-03bb-c401-b1ea941db41d");
/// `ANIM_AGENT_JUMP`.
pub const ANIM_JUMP: Uuid = uuid!("2305bd75-1ca9-b03b-1faa-b176b8a8c49e");
/// `ANIM_AGENT_PRE_JUMP`.
pub const ANIM_PRE_JUMP: Uuid = uuid!("7a4e87fe-de39-6fcb-6223-024b00893244");
/// `ANIM_AGENT_TURNRIGHT`.
pub const ANIM_TURNRIGHT: Uuid = uuid!("2d6daa51-3192-6794-8e2e-a15f8338ec30");
/// `ANIM_AGENT_TURNLEFT`.
pub const ANIM_TURNLEFT: Uuid = uuid!("56e0ba0d-4a9f-7f27-6117-32f2ebbf6135");
/// `ANIM_AGENT_TYPE`.
pub const ANIM_TYPE: Uuid = uuid!("c541c47f-e0c0-058b-ad1a-d6ae3a4584d9");

/// One animation state of a set, in the reference's order (the enum of
/// `aoset.h`, whose order the floater's state list follows).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AoState {
    /// Standing.
    Standing,
    /// Walking.
    Walking,
    /// Running.
    Running,
    /// Sitting (on an object).
    Sitting,
    /// Sitting on the ground.
    SittingOnGround,
    /// Crouching.
    Crouching,
    /// Crouch walking.
    CrouchWalking,
    /// Landing.
    Landing,
    /// A soft landing.
    SoftLanding,
    /// Standing up.
    StandingUp,
    /// Falling.
    Falling,
    /// Flying down.
    FlyingDown,
    /// Flying up.
    FlyingUp,
    /// Flying.
    Flying,
    /// Flying slowly.
    FlyingSlow,
    /// Hovering.
    Hovering,
    /// Jumping.
    Jumping,
    /// About to jump.
    PreJumping,
    /// Turning right.
    TurningRight,
    /// Turning left.
    TurningLeft,
    /// Typing.
    Typing,
    /// Floating (hovering under water).
    Floating,
    /// Swimming forward (flying under water).
    SwimmingForward,
    /// Swimming up.
    SwimmingUp,
    /// Swimming down.
    SwimmingDown,
    /// Always: overrides no motion, plays while the overrider is on.
    Always,
}

impl AoState {
    /// Every state, in the reference's order.
    pub const ALL: [Self; 26] = [
        Self::Standing,
        Self::Walking,
        Self::Running,
        Self::Sitting,
        Self::SittingOnGround,
        Self::Crouching,
        Self::CrouchWalking,
        Self::Landing,
        Self::SoftLanding,
        Self::StandingUp,
        Self::Falling,
        Self::FlyingDown,
        Self::FlyingUp,
        Self::Flying,
        Self::FlyingSlow,
        Self::Hovering,
        Self::Jumping,
        Self::PreJumping,
        Self::TurningRight,
        Self::TurningLeft,
        Self::Typing,
        Self::Floating,
        Self::SwimmingForward,
        Self::SwimmingUp,
        Self::SwimmingDown,
        Self::Always,
    ];

    /// The state's position in [`Self::ALL`].
    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|state| *state == self)
            .unwrap_or_default()
    }

    /// Every name the state goes by: the Firestorm name first, then the
    /// ZHAO-II names a notecard may use (`stateNames` in `AOSet::AOSet`).
    #[must_use]
    pub const fn names(self) -> &'static [&'static str] {
        match self {
            Self::Standing => &["Standing", "Stand.1", "Stand.2", "Stand.3"],
            Self::Walking => &["Walking", "Walk.N"],
            Self::Running => &["Running"],
            Self::Sitting => &["Sitting", "Sit.N"],
            Self::SittingOnGround => &["Sitting On Ground", "Sit.G"],
            Self::Crouching => &["Crouching", "Crouch"],
            Self::CrouchWalking => &["Crouch Walking", "Walk.C"],
            Self::Landing => &["Landing", "Land.N"],
            Self::SoftLanding => &["Soft Landing"],
            Self::StandingUp => &["Standing Up", "Stand.U"],
            Self::Falling => &["Falling"],
            Self::FlyingDown => &["Flying Down", "Hover.D"],
            Self::FlyingUp => &["Flying Up", "Hover.U"],
            Self::Flying => &["Flying", "Fly.N"],
            Self::FlyingSlow => &["Flying Slow"],
            Self::Hovering => &["Hovering", "Hover.N"],
            Self::Jumping => &["Jumping", "Jump.N"],
            Self::PreJumping => &["Pre Jumping", "Jump.P"],
            Self::TurningRight => &["Turning Right", "Turn.R"],
            Self::TurningLeft => &["Turning Left", "Turn.L"],
            Self::Typing => &["Typing"],
            Self::Floating => &["Floating", "Swim.H"],
            Self::SwimmingForward => &["Swimming Forward", "Swim.N"],
            Self::SwimmingUp => &["Swimming Up", "Swim.U"],
            Self::SwimmingDown => &["Swimming Down", "Swim.D"],
            Self::Always => &["Always"],
        }
    }

    /// The state's own name, its folder's and the floater's.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self.names().first() {
            Some(name) => name,
            None => "",
        }
    }

    /// The state a name stands for, any of its names matching exactly
    /// (`getStateByName`).
    #[must_use]
    pub fn by_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|state| state.names().contains(&name))
    }

    /// The default motion the state overrides (`stateUUIDs`): the swimming
    /// states share the flying ones', which [`Self::by_motion`] skips, and
    /// `Always` has none.
    #[must_use]
    pub const fn motion(self) -> Option<Uuid> {
        Some(match self {
            Self::Standing => ANIM_STAND,
            Self::Walking => ANIM_WALK,
            Self::Running => ANIM_RUN,
            Self::Sitting => ANIM_SIT,
            Self::SittingOnGround => ANIM_SIT_GROUND_CONSTRAINED,
            Self::Crouching => ANIM_CROUCH,
            Self::CrouchWalking => ANIM_CROUCHWALK,
            Self::Landing => ANIM_LAND,
            Self::SoftLanding => ANIM_MEDIUM_LAND,
            Self::StandingUp => ANIM_STANDUP,
            Self::Falling => ANIM_FALLDOWN,
            Self::FlyingDown | Self::SwimmingDown => ANIM_HOVER_DOWN,
            Self::FlyingUp | Self::SwimmingUp => ANIM_HOVER_UP,
            Self::Flying | Self::SwimmingForward => ANIM_FLY,
            Self::FlyingSlow => ANIM_FLYSLOW,
            Self::Hovering | Self::Floating => ANIM_HOVER,
            Self::Jumping => ANIM_JUMP,
            Self::PreJumping => ANIM_PRE_JUMP,
            Self::TurningRight => ANIM_TURNRIGHT,
            Self::TurningLeft => ANIM_TURNLEFT,
            Self::Typing => ANIM_TYPE,
            Self::Always => return None,
        })
    }

    /// The state overriding `motion` above water (`getStateByRemapID`): the
    /// first state naming it, so flying rather than swimming; the
    /// unconstrained ground sit is the constrained one's.
    #[must_use]
    pub fn by_motion(motion: Uuid) -> Option<Self> {
        let motion = if motion == ANIM_SIT_GROUND {
            ANIM_SIT_GROUND_CONSTRAINED
        } else {
            motion
        };
        Self::ALL
            .into_iter()
            .find(|state| state.motion() == Some(motion))
    }

    /// The under-water state of a flying motion (`mapSwimming`).
    #[must_use]
    pub const fn swimming(motion: Uuid) -> Option<Self> {
        match motion {
            ANIM_HOVER => Some(Self::Floating),
            ANIM_FLY => Some(Self::SwimmingForward),
            ANIM_HOVER_UP => Some(Self::SwimmingUp),
            ANIM_HOVER_DOWN => Some(Self::SwimmingDown),
            _other => None,
        }
    }
}

/// One animation of a step or a track: a link in the set's folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Animation {
    /// The link's name.
    pub name: String,
    /// The animation asset, once the linked item is known.
    pub asset_id: Option<Uuid>,
    /// The link itself.
    pub item_id: InventoryKey,
    /// The item it links to.
    pub original_id: InventoryKey,
    /// Its place, from the link's description (`-1` for none).
    pub sort_order: i32,
}

/// One entry of a state's list: a single animation, or a group whose
/// animations play together (`AOAnimationStep`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// Its name: the animation's, or the group's.
    pub name: String,
    /// The single animation's link, or the group's folder.
    pub inventory_id: Uuid,
    /// Its place in the list (`-1` for none).
    pub sort_order: i32,
    /// Whether it is a group (a subfolder of the state's).
    pub is_group: bool,
    /// Its animations: one for a single animation.
    pub members: Vec<Animation>,
}

impl Step {
    /// A single-animation step for `animation`.
    #[must_use]
    pub fn single(animation: Animation) -> Self {
        Self {
            name: animation.name.clone(),
            inventory_id: animation.item_id.uuid(),
            sort_order: animation.sort_order,
            is_group: false,
            members: vec![animation],
        }
    }

    /// The step's animations whose assets are known
    /// (`getAnimationsForStep`).
    #[must_use]
    pub fn assets(&self) -> Vec<Uuid> {
        self.members
            .iter()
            .filter_map(|member| member.asset_id)
            .collect()
    }
}

/// A track: a list of animations that plays alongside the state's list and
/// cycles on its own (`AOTrack`).
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    /// Its name.
    pub name: String,
    /// Its folder.
    pub folder_id: Uuid,
    /// Whether it cycles.
    pub cycle: bool,
    /// Whether it cycles in a random order.
    pub random: bool,
    /// Seconds between its animations, `0` for no timed cycling.
    pub cycle_time: f32,
    /// Its animations.
    pub animations: Vec<Animation>,
    /// The animation it is on.
    pub current: usize,
    /// The animation it plays, while it plays.
    pub playing: Option<Uuid>,
}

impl Track {
    /// An empty track named `name` in `folder_id`.
    #[must_use]
    pub fn new(name: &str, folder_id: Uuid) -> Self {
        Self {
            name: name.to_owned(),
            folder_id,
            cycle: false,
            random: false,
            cycle_time: 0.0,
            animations: Vec::new(),
            current: 0,
            playing: None,
        }
    }

    /// The animation to play next (`getAnimationForTrack`): the next one
    /// (or a random one) when cycling, else the one it is on.
    pub fn next_animation(&mut self, below: &mut impl FnMut(usize) -> usize) -> Option<Uuid> {
        let count = self.animations.len();
        if count == 0 {
            return None;
        }
        if self.cycle {
            self.current = if self.random {
                below(count)
            } else {
                self.current.saturating_add(1)
            };
        }
        if self.current >= count {
            self.current = 0;
        }
        self.animations
            .get(self.current)
            .and_then(|animation| animation.asset_id)
    }
}

/// One state of a set (`AOState`).
#[derive(Debug, Clone, PartialEq)]
pub struct StateData {
    /// Which state.
    pub state: AoState,
    /// Its folder in the set's, once made.
    pub folder_id: Option<Uuid>,
    /// Whether the list cycles.
    pub cycle: bool,
    /// Whether it cycles in a random order.
    pub random: bool,
    /// Seconds between its steps, `0` for no timed cycling.
    pub cycle_time: f32,
    /// Its list.
    pub steps: Vec<Step>,
    /// Its tracks.
    pub tracks: Vec<Track>,
    /// The step it is on.
    pub current: usize,
    /// The animations it plays now.
    pub playing: Vec<Uuid>,
}

impl StateData {
    /// An empty state.
    #[must_use]
    pub const fn new(state: AoState) -> Self {
        Self {
            state,
            folder_id: None,
            cycle: false,
            random: false,
            cycle_time: 0.0,
            steps: Vec::new(),
            tracks: Vec::new(),
            current: 0,
            playing: Vec::new(),
        }
    }

    /// Whether it has anything to play.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.steps.is_empty() && self.tracks.is_empty()
    }

    /// The step to play next (`getAnimationsForState`): the next one (or a
    /// random one) when cycling, else the one it is on.
    pub fn next_animations(&mut self, below: &mut impl FnMut(usize) -> usize) -> Vec<Uuid> {
        let count = self.steps.len();
        if count == 0 {
            return Vec::new();
        }
        if self.cycle {
            self.current = if self.random {
                below(count)
            } else {
                self.current.saturating_add(1)
            };
        }
        if self.current >= count {
            self.current = 0;
        }
        self.steps
            .get(self.current)
            .map(Step::assets)
            .unwrap_or_default()
    }

    /// The step it is on, kept in range.
    #[must_use]
    pub fn current_step(&self) -> Option<&Step> {
        self.steps.get(self.current).or_else(|| self.steps.first())
    }
}

/// An animation set (`AOSet`).
#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the set folder's three independent options, and whether it was read in full"
)]
pub struct AoSet {
    /// Its folder in `#AO`.
    pub folder_id: Uuid,
    /// Its name.
    pub name: String,
    /// Override Sits (`:SO`).
    pub sit_override: bool,
    /// Be smart: back off for a seat's own animation (`:SM`).
    pub smart: bool,
    /// Disable Stands in Mouselook (`:DM`).
    pub mouselook_stand_disable: bool,
    /// Whether every one of its folders was read.
    pub complete: bool,
    /// The motion it overrides now.
    pub motion: Option<Uuid>,
    /// Its states, in [`AoState::ALL`] order.
    pub states: Vec<StateData>,
}

impl AoSet {
    /// An empty set (`AOSet::AOSet`).
    #[must_use]
    pub fn new(folder_id: Uuid, name: &str) -> Self {
        Self {
            folder_id,
            name: name.to_owned(),
            sit_override: false,
            smart: false,
            mouselook_stand_disable: false,
            complete: false,
            motion: None,
            states: AoState::ALL.into_iter().map(StateData::new).collect(),
        }
    }

    /// One of its states.
    #[must_use]
    pub fn state(&self, state: AoState) -> Option<&StateData> {
        self.states.get(state.index())
    }

    /// One of its states, to change.
    pub fn state_mut(&mut self, state: AoState) -> Option<&mut StateData> {
        self.states.get_mut(state.index())
    }

    /// Whether any animation of it is still to be resolved to its asset.
    #[must_use]
    pub fn has_unresolved(&self) -> bool {
        self.states.iter().any(|state| {
            state
                .steps
                .iter()
                .flat_map(|step| &step.members)
                .chain(state.tracks.iter().flat_map(|track| &track.animations))
                .any(|animation| animation.asset_id.is_none())
        })
    }

    /// Fill in the assets of the animations not resolved yet
    /// (`resolveAssetUUID`), from the items they link to.
    pub fn resolve(&mut self, mut asset_of: impl FnMut(InventoryKey) -> Option<Uuid>) {
        for state in &mut self.states {
            for animation in state
                .steps
                .iter_mut()
                .flat_map(|step| &mut step.members)
                .chain(
                    state
                        .tracks
                        .iter_mut()
                        .flat_map(|track| &mut track.animations),
                )
            {
                if animation.asset_id.is_none() {
                    animation.asset_id = asset_of(animation.original_id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// An animation named `name` with asset `asset`.
    fn anim(name: &str, asset: u128) -> Animation {
        Animation {
            name: name.to_owned(),
            asset_id: Some(Uuid::from_u128(asset)),
            item_id: InventoryKey::from(Uuid::from_u128(asset.wrapping_add(1000))),
            original_id: InventoryKey::from(Uuid::from_u128(asset.wrapping_add(2000))),
            sort_order: -1,
        }
    }

    #[test]
    fn states_answer_to_their_zhao_names() {
        assert_eq!(AoState::by_name("Stand.2"), Some(AoState::Standing));
        assert_eq!(AoState::by_name("Swim.H"), Some(AoState::Floating));
        assert_eq!(
            AoState::by_name("Sitting On Ground"),
            Some(AoState::SittingOnGround)
        );
        assert_eq!(AoState::by_name("standing"), None);
        assert_eq!(AoState::ALL.len(), 26);
        assert_eq!(AoState::Always.index(), 25);
    }

    #[test]
    fn motions_map_to_flying_not_swimming_and_ground_sit_folds() {
        assert_eq!(AoState::by_motion(ANIM_FLY), Some(AoState::Flying));
        assert_eq!(AoState::by_motion(ANIM_HOVER), Some(AoState::Hovering));
        assert_eq!(
            AoState::by_motion(ANIM_SIT_GROUND),
            Some(AoState::SittingOnGround)
        );
        assert_eq!(AoState::by_motion(ANIM_STAND_1), None);
        assert_eq!(AoState::by_motion(Uuid::nil()), None);
        assert_eq!(AoState::swimming(ANIM_FLY), Some(AoState::SwimmingForward));
        assert_eq!(AoState::swimming(ANIM_WALK), None);
    }

    #[test]
    fn a_cycling_state_steps_and_wraps_and_a_still_one_stays() {
        let mut state = StateData::new(AoState::Standing);
        state.steps = vec![Step::single(anim("a", 1)), Step::single(anim("b", 2))];
        let mut never = |_count: usize| 0;
        assert_eq!(state.next_animations(&mut never), vec![Uuid::from_u128(1)]);
        state.cycle = true;
        assert_eq!(state.next_animations(&mut never), vec![Uuid::from_u128(2)]);
        assert_eq!(state.next_animations(&mut never), vec![Uuid::from_u128(1)]);
        state.random = true;
        let mut last = |count: usize| count.saturating_sub(1);
        assert_eq!(state.next_animations(&mut last), vec![Uuid::from_u128(2)]);
    }

    #[test]
    fn a_group_plays_its_resolved_members_together() {
        let mut second = anim("b", 2);
        second.asset_id = None;
        let step = Step {
            name: "Group 1".to_owned(),
            inventory_id: Uuid::from_u128(9),
            sort_order: 0,
            is_group: true,
            members: vec![anim("a", 1), second, anim("c", 3)],
        };
        assert_eq!(step.assets(), vec![Uuid::from_u128(1), Uuid::from_u128(3)]);
    }

    #[test]
    fn resolving_fills_the_unknown_assets_from_the_linked_items() {
        let mut set = AoSet::new(Uuid::from_u128(5), "Set");
        let mut missing = anim("a", 1);
        missing.asset_id = None;
        let original = missing.original_id;
        if let Some(state) = set.state_mut(AoState::Walking) {
            state.steps.push(Step::single(missing));
        }
        assert!(set.has_unresolved());
        set.resolve(|item| (item == original).then(|| Uuid::from_u128(77)));
        assert!(!set.has_unresolved());
        assert_eq!(
            set.state(AoState::Walking)
                .and_then(StateData::current_step)
                .map(Step::assets),
            Some(vec![Uuid::from_u128(77)])
        );
    }

    #[test]
    fn a_track_cycles_on_its_own() {
        let mut track = Track::new("Tail", Uuid::from_u128(4));
        assert_eq!(track.next_animation(&mut |_count| 0), None);
        track.animations = vec![anim("x", 10), anim("y", 11)];
        assert_eq!(
            track.next_animation(&mut |_count| 0),
            Some(Uuid::from_u128(10))
        );
        track.cycle = true;
        assert_eq!(
            track.next_animation(&mut |_count| 0),
            Some(Uuid::from_u128(11))
        );
        assert_eq!(
            track.next_animation(&mut |_count| 0),
            Some(Uuid::from_u128(10))
        );
    }
}
