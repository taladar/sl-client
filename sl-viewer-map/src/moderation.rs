//! Whom the agent may **moderate**: the two rights every avatar menu's Freeze,
//! Eject and Estate entries are shown under, worked out in one place.
//!
//! - **The land** (`LLAvatarActions::canLandFreezeOrEjectMultiple`): a god, the
//!   owner or a manager of the region's estate, the owner of the parcel the
//!   avatar stands on, or a member of the group owning it with
//!   [`LAND_ADMIN`](group_powers::LAND_ADMIN).
//! - **The estate** (`canEstateKickOrTeleportHomeMultiple`): a god, or the
//!   owner or a manager of the estate of the region the avatar stands in.
//!
//! Both are about where the *avatar* is, which may be a neighbour region, and
//! both hold for a selection when they hold for anyone in it.
//!
//! The menus take [`AvatarModeration::conditions`] into their condition sets
//! and declare their entries with [`menu_command`], so the entries mean the
//! same everywhere; `sl_viewer_people::moderation` asks the same rights again
//! before it prompts.
//!
//! It lives beside the minimap because that is the lowest surface with such a
//! menu, and because it reads what a map does: where everyone stands and whose
//! land that is.
//!
//! # Where this departs from the reference
//!
//! - On group land whose parcel this viewer has not been told of, the
//!   reference selects the parcel to learn which group owns it. Here the
//!   overlay's word that it is a group *of the agent's* is enough, if the agent
//!   has the power in any of its groups. The simulator decides in the end, and
//!   says so when it refuses.
//! - Estate Ban is offered only while the agent has a say in the estate of the
//!   region **it** stands in. The ban is always sent there, so with rights over
//!   the neighbour alone the reference's entry does nothing.
//!
//! Reference (Firestorm, read-only): `llavataractions.cpp`.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use sl_client_bevy::{
    AgentKey, EstateAccessScope, OwnerKey, ParcelInfo, ParcelOwnership, RegionHandle, SlIdentity,
    SlParcel, SlParcelOverlay, SlRegion, SlRegionIdentity, group_powers,
};

use crate::intents::ModerationAction;
use crate::menu::MenuCommand;
use crate::minimap::{global_from_bevy, narrow, origin_global};
use crate::social::{AgentGodLevel, GroupsModel};
use crate::world_api::AvatarState;

/// Condition: someone the menu is about can be frozen and ejected.
pub const COND_MODERATE_LAND: &str = "moderate-land";

/// Condition: someone the menu is about can be kicked and sent home.
pub const COND_MODERATE_ESTATE: &str = "moderate-estate";

/// Condition: someone the menu is about can be banned from the estate.
pub const COND_ESTATE_BAN: &str = "moderate-estate-ban";

/// Every moderation action, in the reference menus' order.
const ACTIONS: [ModerationAction; 5] = [
    ModerationAction::Freeze,
    ModerationAction::Eject,
    ModerationAction::EstateKick,
    ModerationAction::EstateTeleportHome,
    ModerationAction::EstateBan,
];

/// The width of a region in metres.
const REGION_WIDTH: f64 = 256.0;

/// The name a menu entry for `action` emits.
const fn action_name(action: ModerationAction) -> &'static str {
    match action {
        ModerationAction::Freeze => "freeze",
        ModerationAction::Eject => "eject",
        ModerationAction::EstateKick => "estate-kick",
        ModerationAction::EstateTeleportHome => "estate-teleport-home",
        ModerationAction::EstateBan => "estate-ban",
    }
}

/// The moderation action a menu entry's `name` means, if it is one of these.
#[must_use]
pub fn action_named(name: &str) -> Option<ModerationAction> {
    ACTIONS
        .into_iter()
        .find(|action| action_name(*action) == name)
}

/// The menu line for `action`, shown only where the agent has the right to it.
#[must_use]
pub const fn menu_command(action: ModerationAction) -> MenuCommand {
    let name = action_name(action);
    // Each key is spelled inside its `MenuCommand::new`, where the viewer's
    // check that every string of the bundle is still used looks for it.
    match action {
        ModerationAction::Freeze => {
            MenuCommand::new("menu-moderate-freeze", name).visible_when(COND_MODERATE_LAND)
        }
        ModerationAction::Eject => {
            MenuCommand::new("menu-moderate-parcel-eject", name).visible_when(COND_MODERATE_LAND)
        }
        ModerationAction::EstateKick => {
            MenuCommand::new("menu-moderate-estate-kick", name).visible_when(COND_MODERATE_ESTATE)
        }
        ModerationAction::EstateTeleportHome => {
            MenuCommand::new("menu-moderate-estate-teleport-home", name)
                .visible_when(COND_MODERATE_ESTATE)
        }
        ModerationAction::EstateBan => {
            MenuCommand::new("menu-moderate-estate-ban", name).visible_when(COND_ESTATE_BAN)
        }
    }
}

/// Where an avatar stands: a region, and metres from its south-west corner.
#[derive(Debug, Clone, Copy)]
struct Standpoint {
    /// The region.
    region: RegionHandle,
    /// Metres east.
    x: f32,
    /// Metres north.
    y: f32,
}

/// What the agent's rights over others are read from.
///
/// Every resource is optional and grants nothing while absent, so a host
/// without the world (the gallery, a unit test) opens its menus without the
/// moderation entries. The avatar mirror is passed in, because half the menus
/// hold it mutably.
#[derive(Debug, SystemParam)]
pub struct AvatarModeration<'w, 's> {
    /// Who the agent is and which region it is in.
    identity: Option<Res<'w, SlIdentity>>,
    /// The god level the simulator last granted.
    god_level: Option<Res<'w, AgentGodLevel>>,
    /// The agent's powers in its groups.
    groups: Option<Res<'w, GroupsModel>>,
    /// Whose land each square is.
    overlay: Option<Res<'w, SlParcelOverlay>>,
    /// The regions the client knows, with their estate where it was told.
    regions: Query<'w, 's, (&'static SlRegion, Option<&'static SlRegionIdentity>)>,
    /// The parcels the client was told of, under their region.
    parcels: Query<'w, 's, (&'static SlParcel, &'static ChildOf)>,
    /// Where each avatar is drawn.
    transforms: Query<'w, 's, &'static GlobalTransform>,
}

impl AvatarModeration<'_, '_> {
    /// The agent itself.
    fn own(&self) -> Option<AgentKey> {
        self.identity.as_ref()?.agent_id
    }

    /// Whether the agent is a god, who may do all of it anywhere.
    fn is_god(&self) -> bool {
        self.god_level
            .as_ref()
            .is_some_and(|god_level| god_level.is_god())
    }

    /// Where `agent` stands, if it is in a region the client knows.
    fn standpoint(&self, avatars: &AvatarState, agent: AgentKey) -> Option<Standpoint> {
        let anchor = avatars.root_entity_of(agent)?;
        let translation = self.transforms.get(anchor).ok()?.translation();
        let (east, north, _up) = global_from_bevy(origin_global(avatars.origin), translation);
        self.regions.iter().find_map(|(region, _identity)| {
            let (west, south) = origin_global(Some(region.handle));
            let (x, y) = (east - west, north - south);
            let inside = 0.0..REGION_WIDTH;
            (inside.contains(&x) && inside.contains(&y)).then(|| Standpoint {
                region: region.handle,
                x: narrow(x),
                y: narrow(y),
            })
        })
    }

    /// The region `agent` stands in: where a request about it has to go.
    #[must_use]
    pub fn region_of(&self, avatars: &AvatarState, agent: AgentKey) -> Option<RegionHandle> {
        self.standpoint(avatars, agent)
            .map(|standpoint| standpoint.region)
    }

    /// The owner of the estate `region` belongs to, when the grid said.
    #[must_use]
    pub fn estate_owner(&self, region: RegionHandle) -> Option<AgentKey> {
        self.regions
            .iter()
            .find(|(known, _identity)| known.handle == region)
            .and_then(|(_known, identity)| identity?.0.owner())
            .map(AgentKey::from)
    }

    /// Whether the agent owns or manages the estate of `region`.
    fn runs_estate_of(&self, region: RegionHandle) -> bool {
        let owns = self
            .estate_owner(region)
            .is_some_and(|owner| self.own() == Some(owner));
        owns || self.regions.iter().any(|(known, identity)| {
            known.handle == region && identity.is_some_and(|identity| identity.0.is_estate_manager)
        })
    }

    /// The parcel at `at`, if the client was told of it.
    fn parcel_at(&self, at: Standpoint) -> Option<&ParcelInfo> {
        self.parcels.iter().find_map(|(parcel, child_of)| {
            let (region, _identity) = self.regions.get(child_of.parent()).ok()?;
            (region.handle == at.region && parcel.0.contains_point(at.x, at.y)).then_some(&parcel.0)
        })
    }

    /// Whether the land at `at` is the agent's own, or a group's in which the
    /// agent holds `power` (`LLViewerParcelMgr::isParcelOwnedByAgent`, short of
    /// its god bypass).
    fn holds_land(&self, at: Standpoint, power: u64) -> bool {
        let groups = self.groups.as_deref();
        if let Some(parcel) = self.parcel_at(at) {
            return match parcel.owner {
                OwnerKey::Agent(owner) => self.own() == Some(owner),
                OwnerKey::Group(group) => {
                    groups.is_some_and(|groups| groups.has_power(group, power))
                }
            };
        }
        let ownership = self
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.grid_of(at.region)?.cell_at_region_local(at.x, at.y))
            .map(|cell| cell.ownership);
        match ownership {
            Some(ParcelOwnership::SelfOwned) => true,
            Some(ParcelOwnership::Group) => {
                groups.is_some_and(|groups| groups.has_power_in_any(power))
            }
            _other => false,
        }
    }

    /// Whether the agent may freeze and eject `agent`.
    fn may_eject(&self, avatars: &AvatarState, agent: AgentKey) -> bool {
        self.is_god()
            || self.standpoint(avatars, agent).is_some_and(|at| {
                self.runs_estate_of(at.region) || self.holds_land(at, group_powers::LAND_ADMIN)
            })
    }

    /// Whether the agent may kick `agent` and send it home.
    fn may_kick(&self, avatars: &AvatarState, agent: AgentKey) -> bool {
        self.is_god()
            || self
                .region_of(avatars, agent)
                .is_some_and(|region| self.runs_estate_of(region))
    }

    /// Whether ejecting any of `agents` can also ban it from its parcel: the
    /// parcel's own ban list, which being an estate manager does not open.
    #[must_use]
    pub fn may_ban_from_parcel(&self, avatars: &AvatarState, agents: &[AgentKey]) -> bool {
        self.is_god()
            || agents.iter().any(|agent| {
                self.standpoint(avatars, *agent)
                    .is_some_and(|at| self.holds_land(at, group_powers::LAND_MANAGE_BANNED))
            })
    }

    /// The estate an Estate Ban is about, that of the region the agent stands
    /// in: its owner, if known, and what *all estates* means to this agent.
    /// `None` where the agent has no say in it.
    #[must_use]
    pub fn ban_reach(&self) -> Option<(Option<AgentKey>, EstateAccessScope)> {
        let region = self.identity.as_ref()?.region_handle?;
        let owner = self.estate_owner(region);
        if self.is_god() || (owner.is_some() && owner == self.own()) {
            Some((owner, EstateAccessScope::AllEstates))
        } else if self.runs_estate_of(region) {
            Some((owner, EstateAccessScope::ManagedEstates))
        } else {
            None
        }
    }

    /// Those of `agents` the agent may do `action` to, each once and never the
    /// agent itself.
    #[must_use]
    pub fn permitted(
        &self,
        action: ModerationAction,
        avatars: &AvatarState,
        agents: &[AgentKey],
    ) -> Vec<AgentKey> {
        let mut permitted: Vec<AgentKey> = Vec::new();
        for agent in agents {
            let may = match action {
                ModerationAction::Freeze | ModerationAction::Eject => {
                    self.may_eject(avatars, *agent)
                }
                ModerationAction::EstateKick | ModerationAction::EstateTeleportHome => {
                    self.may_kick(avatars, *agent)
                }
                ModerationAction::EstateBan => {
                    self.may_kick(avatars, *agent) && self.ban_reach().is_some()
                }
            };
            if may && self.own() != Some(*agent) && !permitted.contains(agent) {
                permitted.push(*agent);
            }
        }
        permitted
    }

    /// The conditions that hold for a menu about `agents`.
    #[must_use]
    pub fn conditions(&self, avatars: &AvatarState, agents: &[AgentKey]) -> Vec<&'static str> {
        [
            (ModerationAction::Freeze, COND_MODERATE_LAND),
            (ModerationAction::EstateKick, COND_MODERATE_ESTATE),
            (ModerationAction::EstateBan, COND_ESTATE_BAN),
        ]
        .into_iter()
        .filter(|(action, _condition)| !self.permitted(*action, avatars, agents).is_empty())
        .map(|(_action, condition)| condition)
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ACTIONS, AvatarModeration, COND_ESTATE_BAN, COND_MODERATE_ESTATE, COND_MODERATE_LAND,
        action_name, action_named,
    };
    use crate::coords::sl_to_bevy_vec;
    use crate::social::{AgentGodLevel, GroupsModel};
    use crate::world_api::{AvatarEntities, AvatarState};
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::prelude::*;
    use core::net::{Ipv4Addr, SocketAddr};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, Direction, EstateAccessScope, GridCoordinates, GroupKey, GroupMembership,
        LandArea, LandingType, LindenAmount, Maturity, OwnerKey, ParcelCategory, ParcelInfo,
        ParcelOverlayGrid, ParcelRequestResult, ParcelStatus, ProductType, RegionCoordinates,
        RegionFlags, RegionHandle, RegionIdentity, RegionLocalParcelId, RegionTerrainComposition,
        SlIdentity, SlParcel, SlParcelOverlay, SlRegion, SlRegionIdentity, TextureKey, Uuid,
        Vector, group_powers,
    };

    /// A boxed error so tests can use `?` instead of the disallowed
    /// `unwrap` / `expect`.
    type TestError = Box<dyn core::error::Error>;

    /// The agent itself.
    const OWN: u128 = 1;
    /// An avatar in the agent's region.
    const HERE: u128 = 2;
    /// An avatar in the region to the east.
    const EAST: u128 = 3;
    /// Somebody else, who owns things.
    const OTHER: u128 = 9;

    /// The overlay byte of somebody else's land.
    const LAND_OTHER: u8 = 1;
    /// The overlay byte of a group's land.
    const LAND_GROUP: u8 = 2;
    /// The overlay byte of the agent's own land.
    const LAND_OWN: u8 = 3;

    /// A stable test agent.
    fn agent(id: u128) -> AgentKey {
        AgentKey::from(Uuid::from_u128(id))
    }

    /// The region the agent is in.
    const fn home() -> RegionHandle {
        RegionHandle::from_grid(1000, 1000)
    }

    /// The region to the east of it.
    const fn east() -> RegionHandle {
        RegionHandle::from_grid(1001, 1000)
    }

    /// A region's identity, of an estate of `owner`'s that the agent manages
    /// or not.
    fn identity(region_handle: RegionHandle, owner: u128, manager: bool) -> SlRegionIdentity {
        SlRegionIdentity(RegionIdentity {
            sim_name: None,
            region_id: Uuid::nil(),
            region_handle,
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
            sim_owner: Uuid::from_u128(owner),
            is_estate_manager: manager,
            water_height: 20.0,
            billable_factor: 1.0,
            terrain: RegionTerrainComposition {
                detail_textures: [Uuid::nil(); 4],
                start_heights: [0.0; 4],
                height_ranges: [0.0; 4],
            },
        })
    }

    /// A parcel of `owner`'s covering its whole region.
    fn parcel(owner: OwnerKey) -> SlParcel {
        SlParcel(ParcelInfo {
            sequence_id: 0,
            request_result: ParcelRequestResult::Single,
            snap_selection: false,
            self_count: 0,
            other_count: 0,
            public_count: 0,
            local_id: RegionLocalParcelId(7),
            owner,
            group: None,
            auction_id: 0,
            claim_date: 0,
            claim_price: LindenAmount(0),
            rent_price: LindenAmount(0),
            aabb_min: RegionCoordinates::new(0.0, 0.0, 0.0),
            aabb_max: RegionCoordinates::new(256.0, 256.0, 0.0),
            area: LandArea(0),
            bitmap: vec![0xFF; 512],
            status: ParcelStatus::Leased,
            category: ParcelCategory::None,
            max_prims: 0,
            sim_wide_max_prims: 0,
            sim_wide_total_prims: 0,
            total_prims: 0,
            owner_prims: 0,
            group_prims: 0,
            other_prims: 0,
            selected_prims: 0,
            parcel_prim_bonus: 1.0,
            other_clean_time: 0,
            raw_parcel_flags: 0,
            sale_price: None,
            name: String::new(),
            description: String::new(),
            music_url: None,
            media_url: None,
            media_id: None,
            media_auto_scale: false,
            auth_buyer_id: None,
            snapshot_id: None,
            pass_price: LindenAmount(0),
            pass_hours: 0.0,
            user_location: RegionCoordinates::new(0.0, 0.0, 0.0),
            user_look_at: Direction::new(1.0, 0.0, 0.0),
            landing_type: LandingType::Anywhere,
            region_push_override: false,
            region_deny_anonymous: false,
            region_deny_identified: false,
            region_deny_transacted: false,
            region_deny_age_unverified: false,
            region_allow_access_override: false,
            parcel_environment_version: -1,
            region_allow_environment_override: false,
            see_avs: None,
            any_av_sounds: None,
            group_av_sounds: None,
            media_data: None,
            media_sharing: None,
            obscure_moap: None,
        })
    }

    /// Two regions side by side in estates of others, with the agent and
    /// [`HERE`] in the first and [`EAST`] in the second, over land of others.
    struct Scene {
        /// The world they are in.
        app: App,
        /// The agent's region.
        home: Entity,
        /// The region to the east.
        east: Entity,
    }

    impl Scene {
        /// The two regions and everyone in them.
        fn new() -> Self {
            let mut app = App::new();
            app.init_resource::<GroupsModel>()
                .init_resource::<AgentGodLevel>()
                .init_resource::<SlParcelOverlay>()
                .insert_resource(SlIdentity {
                    agent_id: Some(agent(OWN)),
                    region_handle: Some(home()),
                    ..SlIdentity::default()
                });
            let sim = SocketAddr::from((Ipv4Addr::LOCALHOST, 9000));
            let mut region = |handle| {
                app.world_mut()
                    .spawn((SlRegion { handle, sim }, identity(handle, OTHER, false)))
                    .id()
            };
            let (home_entity, east_entity) = (region(home()), region(east()));
            let mut avatars = AvatarState::default();
            avatars.origin = Some(home());
            for (id, x) in [(OWN, 10.0), (HERE, 100.0), (EAST, 300.0)] {
                let at = sl_to_bevy_vec(&Vector {
                    x,
                    y: 50.0,
                    z: 25.0,
                });
                let anchor = app
                    .world_mut()
                    .spawn(GlobalTransform::from_translation(at))
                    .id();
                let _new = avatars.objects.insert(
                    agent(id),
                    AvatarEntities {
                        anchor,
                        label: anchor,
                    },
                );
            }
            app.insert_resource(avatars);
            Self {
                app,
                home: home_entity,
                east: east_entity,
            }
        }

        /// Cover `region` with land of the class `byte` names.
        fn overlay(&mut self, region: RegionHandle, byte: u8) -> Result<(), TestError> {
            let mut grid = ParcelOverlayGrid::new(64);
            grid.ingest_chunk(0, &[byte; 4096])?;
            self.app
                .world_mut()
                .resource_mut::<SlParcelOverlay>()
                .insert_grid_for_test(region, grid);
            Ok(())
        }

        /// Put the agent in `group` with `powers`.
        fn join(&mut self, group: GroupKey, powers: u64) {
            self.app
                .world_mut()
                .resource_mut::<GroupsModel>()
                .apply_memberships(&[GroupMembership {
                    group_id: group,
                    group_powers: powers,
                    accept_notices: false,
                    group_insignia_id: TextureKey::from(Uuid::nil()),
                    contribution: LandArea(0),
                    group_name: String::new(),
                }]);
        }

        /// Ask something of the rights.
        fn ask<T: 'static>(
            &mut self,
            question: impl Fn(&AvatarModeration, &AvatarState) -> T + Send + Sync + 'static,
        ) -> Result<T, TestError> {
            self.app
                .world_mut()
                .run_system_once(move |rights: AvatarModeration, avatars: Res<AvatarState>| {
                    question(&rights, &avatars)
                })
                .map_err(|error| format!("{error:?}").into())
        }

        /// The conditions of a menu about `ids`.
        fn conditions(&mut self, ids: &'static [u128]) -> Result<Vec<&'static str>, TestError> {
            self.ask(move |rights, avatars| {
                let agents: Vec<AgentKey> = ids.iter().copied().map(agent).collect();
                rights.conditions(avatars, &agents)
            })
        }
    }

    /// Every action's name leads back to it, and no other name does.
    #[test]
    fn actions_are_named_both_ways() {
        for action in ACTIONS {
            assert_eq!(action_named(action_name(action)), Some(action));
        }
        assert_eq!(action_named("block"), None);
    }

    /// On others' land in others' estates the agent may do nothing, and a god
    /// may do everything, but never to itself.
    #[test]
    fn a_stranger_has_no_rights_and_a_god_has_all() -> Result<(), TestError> {
        let mut scene = Scene::new();
        scene.overlay(home(), LAND_OTHER)?;
        assert_eq!(scene.conditions(&[HERE, EAST])?, Vec::<&str>::new());
        scene.app.insert_resource(AgentGodLevel(200));
        assert_eq!(
            scene.conditions(&[HERE])?,
            vec![COND_MODERATE_LAND, COND_MODERATE_ESTATE, COND_ESTATE_BAN]
        );
        assert_eq!(scene.conditions(&[OWN])?, Vec::<&str>::new());
        Ok(())
    }

    /// Owning the land gives Freeze and Eject on it, the parcel's ban list
    /// with them, and nothing over the estate or the next region.
    #[test]
    fn a_land_owner_may_eject_from_their_land_only() -> Result<(), TestError> {
        let mut scene = Scene::new();
        scene.overlay(home(), LAND_OWN)?;
        assert_eq!(scene.conditions(&[HERE])?, vec![COND_MODERATE_LAND]);
        assert_eq!(scene.conditions(&[EAST])?, Vec::<&str>::new());
        assert!(scene.ask(|rights, avatars| rights.may_ban_from_parcel(avatars, &[agent(HERE)]))?);
        Ok(())
    }

    /// An estate manager may do all of it in the region they manage, except
    /// open the ban list of a parcel that is not theirs.
    #[test]
    fn a_manager_runs_their_own_estate() -> Result<(), TestError> {
        let mut scene = Scene::new();
        let region = scene.home;
        scene
            .app
            .world_mut()
            .entity_mut(region)
            .insert(identity(home(), OTHER, true));
        assert_eq!(
            scene.conditions(&[EAST, HERE])?,
            vec![COND_MODERATE_LAND, COND_MODERATE_ESTATE, COND_ESTATE_BAN]
        );
        assert_eq!(scene.conditions(&[EAST])?, Vec::<&str>::new());
        assert_eq!(
            scene.ask(|rights, avatars| {
                rights.permitted(
                    crate::intents::ModerationAction::EstateKick,
                    avatars,
                    &[agent(EAST), agent(HERE), agent(HERE), agent(OWN)],
                )
            })?,
            vec![agent(HERE)]
        );
        assert!(!scene.ask(|rights, avatars| rights.may_ban_from_parcel(avatars, &[agent(HERE)]))?);
        assert_eq!(
            scene.ask(|rights, _avatars| rights.ban_reach())?,
            Some((Some(agent(OTHER)), EstateAccessScope::ManagedEstates))
        );
        Ok(())
    }

    /// Rights in the next region hold for who stands there, and that region is
    /// where the request goes; the ban, which goes to the agent's own region,
    /// is not offered.
    #[test]
    fn owning_the_neighbour_estate_reaches_who_stands_there() -> Result<(), TestError> {
        let mut scene = Scene::new();
        let region = scene.east;
        scene
            .app
            .world_mut()
            .entity_mut(region)
            .insert(identity(east(), OWN, false));
        assert_eq!(
            scene.conditions(&[EAST])?,
            vec![COND_MODERATE_LAND, COND_MODERATE_ESTATE]
        );
        assert_eq!(scene.conditions(&[HERE])?, Vec::<&str>::new());
        assert_eq!(
            scene.ask(|rights, avatars| rights.region_of(avatars, agent(EAST)))?,
            Some(east())
        );
        Ok(())
    }

    /// Group land takes the group's own power, which the parcel names; where
    /// only the overlay is known, a power in any group is taken for it.
    #[test]
    fn group_land_asks_for_the_groups_power() -> Result<(), TestError> {
        let (mine, theirs) = (
            GroupKey::from(Uuid::from_u128(0x51)),
            GroupKey::from(Uuid::from_u128(0x52)),
        );
        let mut scene = Scene::new();
        scene.overlay(home(), LAND_GROUP)?;
        scene.join(mine, group_powers::LAND_MANAGE_BANNED);
        assert_eq!(scene.conditions(&[HERE])?, Vec::<&str>::new());
        scene.join(mine, group_powers::LAND_ADMIN);
        assert_eq!(scene.conditions(&[HERE])?, vec![COND_MODERATE_LAND]);
        assert!(!scene.ask(|rights, avatars| rights.may_ban_from_parcel(avatars, &[agent(HERE)]))?);

        let region = scene.home;
        let land = scene
            .app
            .world_mut()
            .spawn((parcel(OwnerKey::Group(theirs)), ChildOf(region)))
            .id();
        assert_eq!(scene.conditions(&[HERE])?, Vec::<&str>::new());
        scene
            .app
            .world_mut()
            .entity_mut(land)
            .insert(parcel(OwnerKey::Group(mine)));
        assert_eq!(scene.conditions(&[HERE])?, vec![COND_MODERATE_LAND]);
        Ok(())
    }
}
