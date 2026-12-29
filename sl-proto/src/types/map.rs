//! Estates, region info updates, and world-map items.

use std::net::SocketAddr;

use super::Maturity;
use crate::types::merge::merge_unedited;
use sl_types::key::{AgentKey, ObjectKey, TextureKey};
use sl_types::lsl::Rotation;
use sl_types::lsl::Vector;
use sl_types::map::{GridCoordinates, GridRectangle, RegionCoordinates, RegionName};
use sl_wire::{GlobalCoordinates, RegionFlags, RegionHandle};
use uuid::Uuid;

/// A change to one of an estate's access lists, applied via
/// [`Session::update_estate_access`](crate::Session::update_estate_access)
/// (`EstateOwnerMessage` method `estateaccessdelta`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum EstateAccessDelta {
    /// Add an agent to the allowed-access list.
    AllowedAgentAdd,
    /// Remove an agent from the allowed-access list.
    AllowedAgentRemove,
    /// Add a group to the allowed-group list.
    AllowedGroupAdd,
    /// Remove a group from the allowed-group list.
    AllowedGroupRemove,
    /// Add an agent to the ban list.
    BannedAgentAdd,
    /// Remove an agent from the ban list.
    BannedAgentRemove,
    /// Add an estate manager.
    ManagerAdd,
    /// Remove an estate manager.
    ManagerRemove,
}

impl EstateAccessDelta {
    /// The `estateaccessdelta` flag bit for this change (matching the reference
    /// viewer's `ESTATE_ACCESS_*` constants).
    #[must_use]
    pub const fn to_u32(self) -> u32 {
        match self {
            Self::AllowedAgentAdd => 1 << 2,
            Self::AllowedAgentRemove => 1 << 3,
            Self::AllowedGroupAdd => 1 << 4,
            Self::AllowedGroupRemove => 1 << 5,
            Self::BannedAgentAdd => 1 << 6,
            Self::BannedAgentRemove => 1 << 7,
            Self::ManagerAdd => 1 << 8,
            Self::ManagerRemove => 1 << 9,
        }
    }

    /// The change an `estateaccessdelta` flag value names, or [`None`] for a
    /// value that names none.
    ///
    /// The viewer ORs a "no reply" bit onto the change, and may in principle
    /// send more than one change at a time, so the value is matched on the
    /// change bits it carries rather than compared whole — first match wins,
    /// in the order the changes are declared.
    ///
    /// [`None`] rather than a default, for the reason
    /// [`PermissionField::from_code`](crate::PermissionField::from_code)
    /// returns one: there is no "the default estate list", and guessing wrong
    /// bans somebody nobody asked to ban.
    #[must_use]
    pub const fn from_u32(flags: u32) -> Option<Self> {
        // A `match` cannot test bits, and the list is short enough that the
        // chain reads as the table it is.
        if flags & Self::AllowedAgentAdd.to_u32() != 0 {
            Some(Self::AllowedAgentAdd)
        } else if flags & Self::AllowedAgentRemove.to_u32() != 0 {
            Some(Self::AllowedAgentRemove)
        } else if flags & Self::AllowedGroupAdd.to_u32() != 0 {
            Some(Self::AllowedGroupAdd)
        } else if flags & Self::AllowedGroupRemove.to_u32() != 0 {
            Some(Self::AllowedGroupRemove)
        } else if flags & Self::BannedAgentAdd.to_u32() != 0 {
            Some(Self::BannedAgentAdd)
        } else if flags & Self::BannedAgentRemove.to_u32() != 0 {
            Some(Self::BannedAgentRemove)
        } else if flags & Self::ManagerAdd.to_u32() != 0 {
            Some(Self::ManagerAdd)
        } else if flags & Self::ManagerRemove.to_u32() != 0 {
            Some(Self::ManagerRemove)
        } else {
            None
        }
    }

    /// Every change an `estateaccessdelta` flag value names, in the order
    /// OpenSim applies them. The reference viewer's estate ban sends two in one
    /// value: onto the ban list and off the allowed one.
    pub fn all_in(flags: u32) -> impl Iterator<Item = Self> {
        [
            Self::AllowedAgentAdd,
            Self::AllowedAgentRemove,
            Self::AllowedGroupAdd,
            Self::AllowedGroupRemove,
            Self::BannedAgentAdd,
            Self::BannedAgentRemove,
            Self::ManagerAdd,
            Self::ManagerRemove,
        ]
        .into_iter()
        .filter(move |delta| flags & delta.to_u32() != 0)
    }

    /// Which of the estate's four lists this change edits.
    #[must_use]
    pub const fn list(self) -> EstateAccessKind {
        match self {
            Self::AllowedAgentAdd | Self::AllowedAgentRemove => EstateAccessKind::AllowedAgents,
            Self::AllowedGroupAdd | Self::AllowedGroupRemove => EstateAccessKind::AllowedGroups,
            Self::BannedAgentAdd | Self::BannedAgentRemove => EstateAccessKind::BannedAgents,
            Self::ManagerAdd | Self::ManagerRemove => EstateAccessKind::Managers,
        }
    }

    /// Whether this change adds to its list (rather than removing from it).
    #[must_use]
    pub const fn is_add(self) -> bool {
        matches!(
            self,
            Self::AllowedAgentAdd | Self::AllowedGroupAdd | Self::BannedAgentAdd | Self::ManagerAdd
        )
    }
}

/// The `estateaccessdelta` bit asking the simulator not to answer with the
/// changed lists (`ESTATE_ACCESS_NO_REPLY`), set on all but the last of a run
/// of changes.
pub const ESTATE_ACCESS_NO_REPLY: u32 = 1 << 10;

/// Which estates an access change applies to, for
/// [`Session::ban_from_estate`](crate::Session::ban_from_estate).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EstateAccessScope {
    /// The estate of the region the agent is in.
    #[default]
    ThisEstate,
    /// Every estate of this estate's owner: what the owner itself (or a god)
    /// asks for (`ESTATE_ACCESS_APPLY_TO_ALL_ESTATES`).
    AllEstates,
    /// Every estate of this estate's owner that the agent manages
    /// (`ESTATE_ACCESS_APPLY_TO_MANAGED_ESTATES`).
    ManagedEstates,
}

impl EstateAccessScope {
    /// The `estateaccessdelta` flag bit for this scope.
    #[must_use]
    pub const fn to_u32(self) -> u32 {
        match self {
            Self::ThisEstate => 0,
            Self::AllEstates => 1 << 0,
            Self::ManagedEstates => 1 << 1,
        }
    }
}

/// Which estate access list a [`Event::EstateAccessList`](crate::Event::EstateAccessList) carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum EstateAccessKind {
    /// The allowed-agents list.
    AllowedAgents,
    /// The allowed-groups list.
    AllowedGroups,
    /// The banned-agents list.
    BannedAgents,
    /// The estate-managers list.
    Managers,
}

/// An estate's configuration, parsed from an `EstateOwnerMessage`
/// `estateupdateinfo` reply to
/// [`Session::request_estate_info`](crate::Session::request_estate_info).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EstateInfo {
    /// The estate name.
    pub estate_name: String,
    /// The estate owner's id.
    pub estate_owner: Uuid,
    /// The estate id.
    pub estate_id: u32,
    /// The estate's flags: its bits of the region flag space.
    pub estate_flags: RegionFlags,
    /// The sun position (when the estate uses a fixed sun).
    pub sun_position: u32,
    /// The parent estate id.
    pub parent_estate: u32,
    /// The estate covenant's notecard id (`None` if there is no covenant).
    pub covenant_id: Option<Uuid>,
    /// When the covenant last changed (Unix timestamp).
    pub covenant_timestamp: u32,
    /// The estate's abuse-report email address.
    pub abuse_email: String,
}

/// An estate's covenant summary, from an `EstateCovenantReply` in response to
/// [`Session::request_estate_covenant`](crate::Session::request_estate_covenant)
/// (`EstateCovenantRequest`). The covenant text itself is an asset fetched
/// separately via the notecard [`covenant_id`](EstateCovenant::covenant_id).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EstateCovenant {
    /// The covenant notecard's asset id (`None` if the estate has no covenant).
    pub covenant_id: Option<Uuid>,
    /// When the covenant last changed (Unix timestamp).
    pub covenant_timestamp: u32,
    /// The estate name.
    pub estate_name: String,
    /// The estate owner's id.
    pub estate_owner_id: Uuid,
}

/// A region's telehub configuration, from a `TelehubInfo` reply to
/// [`Session::request_telehub_info`](crate::Session::request_telehub_info)
/// (and after each telehub-management command). A telehub routes incoming
/// teleports to one of its spawn points.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TelehubInfo {
    /// The telehub object's id (`None` when the region has no telehub).
    pub object_id: Option<ObjectKey>,
    /// The telehub object's name (empty when there is no telehub).
    pub object_name: String,
    /// The telehub object's region-local position (a fallback the viewer uses
    /// when it cannot find the object itself).
    pub position: Vector,
    /// The telehub object's rotation.
    pub rotation: Rotation,
    /// The spawn points, each relative to the telehub position. Incoming
    /// teleports are routed to one of these.
    pub spawn_points: Vec<Vector>,
}

/// The settings to apply to a region via
/// [`Session::set_region_info`](crate::Session::set_region_info)
/// (`EstateOwnerMessage` method `setregioninfo`). Start from
/// [`RegionInfoUpdate::default`] and set the fields to change.
#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool is a distinct region toggle in the setregioninfo wire message"
)]
#[derive(serde::Serialize, serde::Deserialize)]
pub struct RegionInfoUpdate {
    /// Block terraforming by non-owners.
    pub block_terraform: bool,
    /// Block flying.
    pub block_fly: bool,
    /// Allow damage (enable combat).
    pub allow_damage: bool,
    /// Allow residents to resell land.
    pub allow_land_resell: bool,
    /// The maximum concurrent agents.
    pub agent_limit: i32,
    /// The object (prim) bonus multiplier.
    pub object_bonus: f32,
    /// The region maturity rating.
    pub maturity: Maturity,
    /// Restrict pushing (no-push).
    pub restrict_pushobject: bool,
    /// Allow parcel join/subdivide by owners.
    pub allow_parcel_changes: bool,
    /// Block flying over the region's height cap. Only the
    /// `DispatchRegionInfo` capability carries it; over UDP it is not sent.
    pub block_fly_over: bool,
    /// Keep the region's parcels out of search. Only the
    /// `DispatchRegionInfo` capability carries it; over UDP it is not sent.
    pub block_parcel_search: bool,
}

impl Default for RegionInfoUpdate {
    fn default() -> Self {
        Self {
            block_terraform: false,
            block_fly: false,
            allow_damage: false,
            allow_land_resell: true,
            agent_limit: 40,
            object_bonus: 1.0,
            maturity: Maturity::Pg,
            restrict_pushobject: false,
            allow_parcel_changes: true,
            block_fly_over: false,
            block_parcel_search: false,
        }
    }
}

impl RegionInfoUpdate {
    /// The same settings as a `DispatchRegionInfo` POST carries them.
    #[must_use]
    pub const fn to_dispatch(&self) -> sl_wire::RegionInfoDispatch {
        sl_wire::RegionInfoDispatch {
            block_terraform: self.block_terraform,
            block_fly: self.block_fly,
            block_fly_over: self.block_fly_over,
            allow_damage: self.allow_damage,
            allow_land_resell: self.allow_land_resell,
            agent_limit: self.agent_limit,
            prim_bonus: self.object_bonus,
            sim_access: self.maturity.to_sim_access(),
            restrict_pushobject: self.restrict_pushobject,
            allow_parcel_changes: self.allow_parcel_changes,
            block_parcel_search: self.block_parcel_search,
        }
    }

    /// The settings a `DispatchRegionInfo` POST carries — the server side of
    /// [`RegionInfoUpdate::to_dispatch`].
    #[must_use]
    pub const fn from_dispatch(dispatch: &sl_wire::RegionInfoDispatch) -> Self {
        Self {
            block_terraform: dispatch.block_terraform,
            block_fly: dispatch.block_fly,
            allow_damage: dispatch.allow_damage,
            allow_land_resell: dispatch.allow_land_resell,
            agent_limit: dispatch.agent_limit,
            object_bonus: dispatch.prim_bonus,
            maturity: Maturity::from_sim_access(dispatch.sim_access),
            restrict_pushobject: dispatch.restrict_pushobject,
            allow_parcel_changes: dispatch.allow_parcel_changes,
            block_fly_over: dispatch.block_fly_over,
            block_parcel_search: dispatch.block_parcel_search,
        }
    }
}

merge_unedited! {
    /// The three-way merge the Region / Estate form's **Region** tab needs.
    ///
    /// `setregioninfo` carries the whole form, so an estate manager with three
    /// boxes ticked and an agent limit typed would otherwise re-assert every
    /// field as the region stood when the floater last read it — reverting
    /// whatever another manager saved in between, and losing their own pending
    /// edits the moment the simulator pushes that save to the region.
    RegionInfoUpdate {
        block_terraform,
        block_fly,
        allow_damage,
        allow_land_resell,
        agent_limit,
        object_bonus,
        maturity,
        restrict_pushobject,
        allow_parcel_changes,
        block_fly_over,
        block_parcel_search,
    }
}

/// The region-debug toggles to apply via
/// [`Session::set_region_debug`](crate::Session::set_region_debug)
/// (`EstateOwnerMessage` method `setregiondebug`). Each disables a subsystem
/// region-wide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct RegionDebugUpdate {
    /// Disable all scripts region-wide.
    pub disable_scripts: bool,
    /// Disable object collisions region-wide.
    pub disable_collisions: bool,
    /// Disable object physics region-wide.
    pub disable_physics: bool,
}

merge_unedited! {
    /// The three-way merge the Region / Estate form's **Debug** tab needs, for
    /// the same reason as [`RegionInfoUpdate::merge_unedited`]: `setregiondebug`
    /// carries all three toggles at once.
    RegionDebugUpdate {
        disable_scripts,
        disable_collisions,
        disable_physics,
    }
}

/// The region-terrain settings to apply via
/// [`Session::set_region_terrain`](crate::Session::set_region_terrain). This
/// sends the reference viewer's four `EstateOwnerMessage`s in sequence:
/// `setregionterrain` (water height + raise/lower limits + sun), `texturedetail`
/// (the four ground detail texture ids), `textureheights` (the per-corner
/// elevation bands), and `texturecommit` (apply).
///
/// (Not `Eq`: several fields are `f32`.)
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RegionTerrainUpdate {
    /// The water height, in metres.
    pub water_height: f32,
    /// The maximum a terrain edit may raise the ground, in metres.
    pub terrain_raise_limit: f32,
    /// The maximum a terrain edit may lower the ground, in metres.
    pub terrain_lower_limit: f32,
    /// Whether the region uses the estate's sun position rather than its own.
    pub use_estate_sun: bool,
    /// Whether the region's sun is fixed (rather than cycling).
    pub fixed_sun: bool,
    /// The fixed sun hour (0–24), used when [`Self::fixed_sun`] is set.
    pub sun_hour: f32,
    /// The four ground/detail texture ids (lowest to highest elevation).
    pub detail_textures: [Uuid; 4],
    /// The per-corner blend start heights, in the same `00, 01, 10, 11` corner
    /// slot order as the `RegionHandshake` and the reference
    /// `height_start_spin_0..3` (so slot `i` here is `textureheights` index `i` —
    /// no reordering versus [`RegionTerrainComposition`](crate::RegionTerrainComposition)).
    pub start_heights: [f32; 4],
    /// The per-corner blend height ranges, in the same slot order as
    /// [`Self::start_heights`].
    pub height_ranges: [f32; 4],
}

impl Default for RegionTerrainUpdate {
    fn default() -> Self {
        Self {
            water_height: 20.0,
            terrain_raise_limit: 4.0,
            terrain_lower_limit: -4.0,
            use_estate_sun: true,
            fixed_sun: false,
            sun_hour: 0.0,
            detail_textures: [Uuid::nil(); 4],
            start_heights: [0.0; 4],
            height_ranges: [0.0; 4],
        }
    }
}

merge_unedited! {
    /// The three-way merge the Region / Estate form's **Terrain** tab needs.
    ///
    /// The widest of the three: nine fields, three of them arrays of four — the
    /// detail textures behind a picker each, the two per-corner bands behind a
    /// number field each — all re-sent together by `setregionterrain` /
    /// `texturedetail` / `textureheights`.
    ///
    /// An array is merged **whole**: retyping one corner makes all four that
    /// manager's, since a partial array has no meaning to compare against.
    RegionTerrainUpdate {
        water_height,
        terrain_raise_limit,
        terrain_lower_limit,
        use_estate_sun,
        fixed_sun,
        sun_hour,
        detail_textures,
        start_heights,
        height_ranges,
    }
}

/// The estate settings to apply via
/// [`Session::set_estate_info`](crate::Session::set_estate_info)
/// (`EstateOwnerMessage` method `estatechangeinfo`). The `flags` are the full
/// estate flag bitfield (build it from the current estate flags and the toggles
/// with [`RegionFlags::with`]); the simulator applies the whole field, so
/// preserve the bits the UI does not expose.
///
/// (Not `Eq`: `sun_hour` is `f32`.)
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EstateInfoUpdate {
    /// The estate name (unchanged by this UI, but the wire message carries it).
    pub estate_name: String,
    /// The full estate flag bitfield to apply.
    pub flags: RegionFlags,
    /// The estate's fixed sun hour (0–24); only meaningful with a fixed sun.
    pub sun_hour: f32,
}

/// What to do to a user being removed from the agent's land via
/// [`Session::eject_user`](crate::Session::eject_user) (`EjectUser`). The wire
/// `Flags` field is `0` for a plain eject and `0x1` to also add the user to the
/// parcel ban list, matching the reference viewer's `handleEjectAvatar`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EjectAction {
    /// Eject the user from the land (send them away).
    Eject,
    /// Eject the user *and* add them to the parcel ban list.
    EjectAndBan,
}

impl EjectAction {
    /// The `EjectUser` `Flags` wire value for this action.
    #[must_use]
    pub const fn to_wire(self) -> u32 {
        match self {
            Self::Eject => 0x0,
            Self::EjectAndBan => 0x1,
        }
    }

    /// The action for an `EjectUser` `Flags` wire value, or `None` if `flags` is
    /// not a recognised eject flag. The inverse of [`EjectAction::to_wire`].
    #[must_use]
    pub const fn from_wire(flags: u32) -> Option<Self> {
        match flags {
            0x0 => Some(Self::Eject),
            0x1 => Some(Self::EjectAndBan),
            _ => None,
        }
    }
}

/// Whether to freeze or unfreeze a user on the agent's land via
/// [`Session::freeze_user`](crate::Session::freeze_user) (`FreezeUser`). The
/// wire `Flags` field is `0` to freeze and `0x1` to unfreeze, matching the
/// reference viewer's `handleFreezeAvatar`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FreezeAction {
    /// Freeze the user (prevent them from moving or acting).
    Freeze,
    /// Unfreeze the user.
    Unfreeze,
}

impl FreezeAction {
    /// The `FreezeUser` `Flags` wire value for this action.
    #[must_use]
    pub const fn to_wire(self) -> u32 {
        match self {
            Self::Freeze => 0x0,
            Self::Unfreeze => 0x1,
        }
    }

    /// The action for a `FreezeUser` `Flags` wire value, or `None` if `flags` is
    /// not a recognised freeze flag. The inverse of [`FreezeAction::to_wire`].
    #[must_use]
    pub const fn from_wire(flags: u32) -> Option<Self> {
        match flags {
            0x0 => Some(Self::Freeze),
            0x1 => Some(Self::Unfreeze),
            _ => None,
        }
    }
}

/// What a god kick does to its target (`GodKickUser` `KickFlags`), matching
/// the reference viewer's `KICK_FLAGS_*` (`llavataractions.cpp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum GodKickAction {
    /// Log the target out (`KICK_FLAGS_DEFAULT`, `0`).
    Kick,
    /// Freeze the target where it stands (`KICK_FLAGS_FREEZE`, `1`).
    Freeze,
    /// Undo a god freeze (`KICK_FLAGS_UNFREEZE`, `2`).
    Unfreeze,
}

impl GodKickAction {
    /// The `KickFlags` wire value for this action.
    #[must_use]
    pub const fn to_wire(self) -> u32 {
        match self {
            Self::Kick => 0x0,
            Self::Freeze => 0x1,
            Self::Unfreeze => 0x2,
        }
    }

    /// The action for a `KickFlags` wire value, or `None` for a value the
    /// reference does not send. The inverse of [`GodKickAction::to_wire`].
    #[must_use]
    pub const fn from_wire(flags: u32) -> Option<Self> {
        match flags {
            0x0 => Some(Self::Kick),
            0x1 => Some(Self::Freeze),
            0x2 => Some(Self::Unfreeze),
            _ => None,
        }
    }
}

/// Whom a god kick acts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum GodKickTarget {
    /// One agent.
    Agent(AgentKey),
    /// Every agent in the region but the god (the reference's
    /// `LL_UUID_ALL_AGENTS`, [`sl_wire::ALL_AGENTS`]).
    Everyone,
}

impl GodKickTarget {
    /// The `AgentID` the message carries.
    #[must_use]
    pub const fn to_wire(self) -> Uuid {
        match self {
            Self::Agent(agent) => agent.uuid(),
            Self::Everyone => sl_wire::ALL_AGENTS,
        }
    }

    /// The target an `AgentID` names: [`GodKickTarget::Everyone`] for
    /// [`sl_wire::ALL_AGENTS`]. The inverse of [`GodKickTarget::to_wire`].
    #[must_use]
    pub fn from_wire(agent_id: Uuid) -> Self {
        if agent_id == sl_wire::ALL_AGENTS {
            Self::Everyone
        } else {
            Self::Agent(AgentKey::from(agent_id))
        }
    }
}

/// Which objects a sim-wide delete targets, applied via
/// [`Session::sim_wide_deletes`](crate::Session::sim_wide_deletes)
/// (`SimWideDeletes`; needs estate/god rights). The wire `Flags` field is the
/// `SWD_*` bitfield from the reference viewer; an all-`false` value (the
/// [`Default`]) deletes every object owned by the target across the region.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct SimWideDeleteFlags {
    /// Only delete the target's objects on land they do *not* own
    /// (`SWD_OTHERS_LAND_ONLY`).
    pub others_land_only: bool,
    /// Return the objects to their owner instead of deleting them outright
    /// (`SWD_ALWAYS_RETURN_OBJECTS`).
    pub always_return_objects: bool,
    /// Only delete scripted objects (`SWD_SCRIPTED_ONLY`).
    pub scripted_only: bool,
}

impl SimWideDeleteFlags {
    /// The `SimWideDeletes` `Flags` bitfield for this selection.
    #[must_use]
    pub const fn to_wire(self) -> u32 {
        let mut flags = 0_u32;
        if self.others_land_only {
            flags |= 0x1;
        }
        if self.always_return_objects {
            flags |= 0x2;
        }
        if self.scripted_only {
            flags |= 0x4;
        }
        flags
    }

    /// The selection for a `SimWideDeletes` `Flags` bitfield, or `None` if any
    /// bit outside the recognised `SWD_*` set (`0x1` / `0x2` / `0x4`) is set.
    /// The inverse of [`SimWideDeleteFlags::to_wire`].
    #[must_use]
    pub const fn from_wire(flags: u32) -> Option<Self> {
        if flags & !0x7 != 0 {
            return None;
        }
        Some(Self {
            others_land_only: flags & 0x1 != 0,
            always_return_objects: flags & 0x2 != 0,
            scripted_only: flags & 0x4 != 0,
        })
    }
}

/// The region parameters to push with god powers via
/// [`Session::god_update_region_info`](crate::Session::god_update_region_info)
/// (`GodUpdateRegionInfo`; needs grid-god rights). Mirrors the god-tools
/// region floater: the simulator overwrites these fields wholesale, so all of
/// them are sent on every update.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GodRegionUpdate {
    /// The region (simulator) name. The reference viewer echoes the region's
    /// current name; the simulator can rename the region from this field.
    pub sim_name: RegionName,
    /// The estate this region belongs to.
    pub estate_id: u32,
    /// The parent estate (the "mainland" estate is `1`).
    pub parent_estate_id: u32,
    /// The 64-bit `RegionFlagsExtended` bitfield. The legacy 32-bit
    /// `RegionFlags` block is sent as the low 32 bits, exactly as the
    /// reference viewer truncates it.
    pub region_flags: RegionFlags,
    /// The billing factor applied to land tier in this region.
    pub billable_factor: f32,
    /// The price per square metre of land, in L$.
    pub price_per_meter: i32,
    /// The grid x coordinate teleports into this region are redirected to,
    /// signed as on the wire: none is `0` on OpenSim and `-1` on Second Life
    /// (`god-tools`, 2026-10-18), and the reference echoes whichever the
    /// region stated.
    pub redirect_grid_x: i32,
    /// The grid y coordinate of the redirect, as [`Self::redirect_grid_x`].
    pub redirect_grid_y: i32,
}

/// A region reported by the world map (one `MapBlockReply` `Data` entry).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MapRegionInfo {
    /// The region name, or `None` when the grid sent an empty (unknown) name.
    pub name: Option<RegionName>,
    /// The region's grid coordinates (region index pair).
    pub grid_coordinates: GridCoordinates,
    /// The region handle (derived from the grid coordinates).
    pub region_handle: RegionHandle,
    /// The maturity rating, from the map's access byte.
    pub maturity: Maturity,
    /// The raw region flags bitfield.
    pub region_flags: u32,
    /// The region width in metres (256 for standard regions; larger for
    /// variable-sized OpenSim regions).
    pub size_x: u32,
    /// The region height in metres.
    pub size_y: u32,
    /// The number of agents the map reports in the region (often 0).
    pub agents: u8,
    /// The region's water height, in metres (`WaterHeight`; default 20 on most
    /// regions).
    pub water_height: u8,
    /// The region's map tile image id.
    pub map_image_id: TextureKey,
}

/// What one `MapBlockReply` `Data` entry stands for
/// ([`MapBlockRecord::kind`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum MapBlockKind {
    /// A region: the entry names it and says where it is.
    Region,
    /// A grid cell with no region in it: coordinates and no name. A grid sends
    /// one only when asked to ([`MapRequestFlags::RETURN_NULL_SIMS`]), which is
    /// how a viewer finds out that a spot clicked on the map is empty.
    EmptyCell,
    /// The entry that closes a reply and is no place at all: grid cell
    /// `(0, 0)`. OpenSim ends every name search with one, carrying the text
    /// that was searched for.
    Terminator,
}

/// One `MapBlockReply` `Data` entry exactly as the grid sent it, the entries
/// that are not regions included ([`MapBlockBatch`]).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MapBlockRecord {
    /// The grid cell the entry is about (`(0, 0)` for a terminator).
    pub grid_coordinates: GridCoordinates,
    /// The name as sent: a region's name, nothing for an empty cell, and on a
    /// terminator whatever the grid put there.
    pub name: String,
    /// The raw `Access` byte: a maturity rating for a region, and `254`
    /// (down) or `255` (non-existent) for what is not one.
    pub access: u8,
    /// The raw region flags.
    pub region_flags: u32,
    /// The water height, in whole metres.
    pub water_height: u8,
    /// The number of agents the map reports.
    pub agents: u8,
    /// The map image id, nil when the entry has none.
    pub map_image_id: Uuid,
    /// The region's size in metres from the reply's parallel `Size` block,
    /// `None` when the reply carried no such block.
    pub size: Option<(u16, u16)>,
}

impl MapBlockRecord {
    /// What the entry stands for.
    #[must_use]
    pub const fn kind(&self) -> MapBlockKind {
        if self.grid_coordinates.x() == 0 && self.grid_coordinates.y() == 0 {
            MapBlockKind::Terminator
        } else if self.name.is_empty() {
            MapBlockKind::EmptyCell
        } else {
            MapBlockKind::Region
        }
    }
}

/// One whole `MapBlockReply` datagram: the flags it echoed and every entry
/// in it, in order.
///
/// [`Event::MapBlock`](crate::Event::MapBlock) reports the regions of a reply
/// one at a time and passes over the entries that are not regions; this is
/// the reply itself, which is where a client learns that a cell is empty or
/// that a search has ended.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MapBlockBatch {
    /// The `Flags` the reply carried (the request's, as the grid echoed them).
    pub flags: MapRequestFlags,
    /// Every `Data` entry of the reply.
    pub blocks: Vec<MapBlockRecord>,
}

/// A kind of world-map overlay item requested via `MapItemRequest` (the
/// `GridItemType`). [`MapItemType::AgentLocations`] gives the avatar "green
/// dots"; the land-for-sale and event types give the corresponding map overlays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum MapItemType {
    /// The region's telehub, if any (`1`).
    Telehub,
    /// PG-rated events (`2`).
    PgEvent,
    /// Mature-rated events (`3`).
    MatureEvent,
    /// Avatar locations — the map's "green dots" (`6`).
    AgentLocations,
    /// Parcels for sale, non-adult (`7`).
    LandForSale,
    /// Classified ads (`8`).
    Classified,
    /// Adult-rated events (`9`).
    AdultEvent,
    /// Parcels for sale in adult regions (`10`).
    AdultLandForSale,
    /// Any other grid item type, preserved verbatim.
    Other(u32),
}

impl MapItemType {
    /// Classifies a `GridItemType` wire value.
    #[must_use]
    pub const fn from_u32(value: u32) -> Self {
        match value {
            1 => Self::Telehub,
            2 => Self::PgEvent,
            3 => Self::MatureEvent,
            6 => Self::AgentLocations,
            7 => Self::LandForSale,
            8 => Self::Classified,
            9 => Self::AdultEvent,
            10 => Self::AdultLandForSale,
            other => Self::Other(other),
        }
    }

    /// The wire value for this item type.
    #[must_use]
    pub const fn to_u32(self) -> u32 {
        match self {
            Self::Telehub => 1,
            Self::PgEvent => 2,
            Self::MatureEvent => 3,
            Self::AgentLocations => 6,
            Self::LandForSale => 7,
            Self::Classified => 8,
            Self::AdultEvent => 9,
            Self::AdultLandForSale => 10,
            Self::Other(value) => value,
        }
    }
}

/// A single world-map overlay item from a `MapItemReply`. Coordinates are
/// **global** metres (region origin plus the in-region offset).
///
/// The meaning of `extra`/`extra2` depends on the item's [`MapItemType`]:
/// - [`MapItemType::AgentLocations`]: `extra` is the avatar count at this spot.
/// - [`MapItemType::Telehub`]: `extra2` is `0` for a hub, `1` for an infohub.
/// - [`MapItemType::LandForSale`] / [`MapItemType::AdultLandForSale`]: `extra` is
///   the parcel area in m², `extra2` the sale price in L$.
/// - event types: `extra` is the event id, `extra2` packs the event flags.
// Not `Eq`: `position` ([`GlobalCoordinates`]) holds `f64` components.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MapItem {
    /// The item's global position in metres (the wire carries integer metres;
    /// the altitude component is unused — the map is 2-D — and is `0`).
    pub position: GlobalCoordinates,
    /// The item's identifier (a parcel/event id, or `None` for avatar dots).
    pub id: Option<Uuid>,
    /// Type-specific context (count, area, event id — see [`MapItem`]).
    pub extra: i32,
    /// Type-specific context (sale price, hub kind, flags — see [`MapItem`]).
    pub extra2: i32,
    /// The item's name (region/parcel/event name, or a hash for avatar dots).
    pub name: String,
}

impl MapItem {
    /// The handle of the region this item sits in, derived from its global
    /// position by [splitting](GlobalCoordinates::split) off the in-region
    /// offset (the typed replacement for masking the 256 m region boundary).
    /// `None` only if the global position lies outside the representable grid,
    /// which never happens for a position the grid actually sent.
    #[must_use]
    pub fn region_handle(&self) -> Option<RegionHandle> {
        Some(RegionHandle::from(self.position.split()?.0))
    }

    /// The item's position within its region (0–256 metres on each axis),
    /// derived from its global position. `None` under the same out-of-grid
    /// condition as [`region_handle`](Self::region_handle).
    #[must_use]
    pub fn region_position(&self) -> Option<RegionCoordinates> {
        Some(self.position.split()?.1)
    }
}

/// One world-map image-tile layer from a `MapLayerReply` (`LayerData` block):
/// the texture covering a rectangular run of regions on the grid. The world map
/// stitches these tiles into the zoomed-out map; `MapBlockReply` then fills in
/// the per-region names and details ([`MapRegionInfo`]).
///
/// The rectangle bounds are **inclusive grid coordinates** (region indices):
/// the tile covers the regions in [`rect`](Self::rect). Second Life's main grid
/// is a single global layer (lower-left `(0, 0)`, upper-right very large — which
/// is why [`GridRectangle`] stores `u32`); OpenSim grids report their own
/// coverage.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MapLayer {
    /// The inclusive grid-coordinate rectangle the tile covers.
    pub rect: GridRectangle,
    /// The map-tile texture id for this layer.
    pub image_id: TextureKey,
}

/// The `Flags` bitfield the viewer sends in the agent block of the world-map
/// request messages (`MapBlockRequest`, `MapNameRequest`, `MapItemRequest`,
/// `MapLayerRequest`) and which the simulator echoes back in the matching reply.
/// Mirrors the reference viewer's `LLWorldMapMessage` flag constants
/// (`indra/newview/llworldmapmessage.cpp`): a named type in place of the bare
/// `2` "map-layer" magic int. Surfaced by the server-side
/// [`ServerEvent`](crate::ServerEvent) map-request events and consumed by the
/// `SimSession::send_map_*_reply` helpers.
///
/// The bits are independent; an all-clear value (`MapRequestFlags(0)`) is what
/// `MapBlockRequest` carries when it does not select the layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MapRequestFlags(pub u32);

impl MapRequestFlags {
    /// Request the world-map image layer (the viewer's `LAYER_FLAG`). Sent on
    /// the name/item/layer requests to select the terrain map tiles.
    pub const LAYER: u32 = 2;
    /// Ask the simulator to also report non-existent ("null") regions in a
    /// `MapBlockReply` (the viewer's `MAP_SIM_RETURN_NULL_SIMS`, used when
    /// probing whether a region exists). Overwrites [`LAYER`](Self::LAYER) on a
    /// `MapBlockRequest`.
    pub const RETURN_NULL_SIMS: u32 = 0x0001_0000;

    /// Whether all of the bits in `mask` are set.
    #[must_use]
    pub const fn contains(self, mask: u32) -> bool {
        self.0 & mask == mask
    }
}

/// A neighbouring simulator announced via `EnableSimulator`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NeighborInfo {
    /// The neighbour's region handle.
    pub region_handle: RegionHandle,
    /// The neighbour's UDP address.
    pub sim: SocketAddr,
    /// The neighbour's grid coordinates (region index pair, i.e. global metres
    /// / 256), derived from [`Self::region_handle`].
    pub grid_coordinates: GridCoordinates,
}

/// Why a neighbouring region's child circuit went away
/// ([`Event::NeighborRetired`](crate::Event::NeighborRetired)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum NeighborRetirement {
    /// The simulator retired it with a `DisableSimulator`: the agent's draw
    /// distance no longer reaches the region, the agent moved away from it, or
    /// (on OpenSim) the agent logged out.
    Disabled,
    /// Nothing arrived on the circuit for the inactivity timeout.
    Silent,
    /// A teleport into the region was refused, cancelled or timed out, and the
    /// simulator drops the child agent it had made for the arrival.
    TransferAbandoned,
}

#[cfg(test)]
mod tests {
    use super::{
        MapRequestFlags, Maturity, RegionDebugUpdate, RegionInfoUpdate, RegionTerrainUpdate, Vector,
    };
    use pretty_assertions::assert_eq;
    use sl_types::map::{GridCoordinates, RegionCoordinates};
    use sl_wire::RegionHandle;
    use uuid::Uuid;

    #[test]
    fn map_request_flag_constants_match_the_viewer() {
        // The two named bits the reference viewer (`llworldmapmessage.cpp`)
        // ever sets, by their exact wire values.
        assert_eq!(MapRequestFlags::LAYER, 2);
        assert_eq!(MapRequestFlags::RETURN_NULL_SIMS, 0x0001_0000);
    }

    #[test]
    fn map_request_flags_round_trip_bit_identically() {
        // Wrapping a raw word and reading `.0` back is the identity, so the
        // codec boundary stays byte-identical to the old raw `u32`.
        for raw in [0, MapRequestFlags::LAYER, MapRequestFlags::RETURN_NULL_SIMS] {
            assert_eq!(MapRequestFlags(raw).0, raw);
        }
    }

    #[test]
    fn map_request_flags_contains_checks_the_mask() {
        let layer = MapRequestFlags(MapRequestFlags::LAYER);
        assert!(layer.contains(MapRequestFlags::LAYER));
        assert!(!layer.contains(MapRequestFlags::RETURN_NULL_SIMS));

        let both = MapRequestFlags(MapRequestFlags::LAYER | MapRequestFlags::RETURN_NULL_SIMS);
        assert!(both.contains(MapRequestFlags::LAYER));
        assert!(both.contains(MapRequestFlags::RETURN_NULL_SIMS));

        // An all-clear value (what `MapBlockRequest` carries) contains nothing.
        assert!(!MapRequestFlags(0).contains(MapRequestFlags::LAYER));
    }

    #[test]
    fn map_region_grid_coordinates_match_their_handle() {
        // The typed grid coordinates and the region handle are mutually
        // consistent: the handle is the typed inverse of the coordinates, and
        // decoding the handle's grid index reproduces the original `u16` pair.
        let grid_coordinates = GridCoordinates::new(1000, 1001);
        let region_handle = RegionHandle::from(grid_coordinates);
        assert_eq!(grid_coordinates.x(), 1000);
        assert_eq!(grid_coordinates.y(), 1001);
        assert_eq!(GridCoordinates::from(region_handle), grid_coordinates);
    }

    #[test]
    fn region_coordinates_round_trip_through_a_vector() {
        // The teleport codec boundary unwraps the typed region-local position
        // into the plain wire `Vector` and back; every component survives
        // bit-identically (the same f32 values, in the same order).
        let position = RegionCoordinates::new(128.5, 64.25, 30.0);
        let wire = Vector {
            x: position.x(),
            y: position.y(),
            z: position.z(),
        };
        assert_eq!(RegionCoordinates::from(wire), position);
    }

    /// The bug the region form was filed for: a `RegionInfo` the simulator
    /// pushes because *another* estate manager saved must reach the fields this
    /// manager has not touched, and must not touch the ones they have.
    ///
    /// Without it, Apply re-asserted all nine fields as the region stood when
    /// the floater last read it — and the push itself wiped the form, because
    /// re-seeding it was unconditional.
    #[expect(
        clippy::float_cmp,
        reason = "the merge carries a field's bits across verbatim, so the value asserted \
                  here is the literal the record was built from, exactly"
    )]
    #[test]
    fn a_region_push_reaches_the_fields_this_manager_did_not_edit() {
        let base = RegionInfoUpdate::default();
        let mut form = base.clone();
        // This manager ticked one box and typed a limit, and has not applied.
        form.block_fly = true;
        form.agent_limit = 60;

        // Another manager raised the object bonus and blocked terraforming.
        let fresh = RegionInfoUpdate {
            object_bonus: 2.0,
            block_terraform: true,
            ..base.clone()
        };
        assert!(form.merge_unedited(&base, &fresh));

        assert!(
            form.block_fly,
            "a pending tick is the manager's, not the grid's"
        );
        assert_eq!(form.agent_limit, 60);
        assert_eq!(
            form.object_bonus, 2.0,
            "an Apply now carries their change forward instead of reverting it"
        );
        assert!(form.block_terraform);
    }

    /// Merging advances nothing by itself, so the caller's base advance is what
    /// makes the form settle rather than re-applying the same record forever —
    /// including the read-back the floater asks for after its own Apply.
    #[test]
    fn a_repeated_region_record_is_one_change() {
        let base = RegionInfoUpdate::default();
        let mut form = base.clone();
        let fresh = RegionInfoUpdate {
            maturity: Maturity::Adult,
            ..base.clone()
        };
        assert!(form.merge_unedited(&base, &fresh));
        let base = fresh.clone();
        assert!(
            !form.merge_unedited(&base, &fresh),
            "the same record twice is a change once"
        );
        assert_eq!(form.maturity, Maturity::Adult);
    }

    /// The Debug tab's three toggles, merged the same way — all-bool, so this is
    /// the one of the three with no float comparison in it.
    #[test]
    fn a_region_debug_push_keeps_the_pending_toggle() {
        let base = RegionDebugUpdate::default();
        let mut form = base;
        form.disable_scripts = true;

        let fresh = RegionDebugUpdate {
            disable_physics: true,
            ..base
        };
        assert!(form.merge_unedited(&base, &fresh));
        assert!(form.disable_scripts);
        assert!(form.disable_physics);
        assert!(!form.disable_collisions);
    }

    /// The Terrain tab, whose nine fields include the three arrays — a
    /// per-corner band the manager has retyped must survive a push that moves
    /// another.
    #[expect(
        clippy::float_cmp,
        reason = "the merge carries a field's bits across verbatim, so the value asserted \
                  here is the literal the record was built from, exactly"
    )]
    #[test]
    fn a_terrain_push_merges_per_corner_bands_as_whole_arrays() {
        let base = RegionTerrainUpdate::default();
        let mut form = base.clone();
        form.start_heights = [3.0, 0.0, 0.0, 0.0];
        form.detail_textures = [Uuid::from_u128(7); 4];

        let fresh = RegionTerrainUpdate {
            water_height: 25.0,
            height_ranges: [9.0; 4],
            ..base.clone()
        };
        assert!(form.merge_unedited(&base, &fresh));

        assert_eq!(
            form.start_heights,
            [3.0, 0.0, 0.0, 0.0],
            "the array moved as a whole, so the whole array is this manager's"
        );
        assert_eq!(form.detail_textures, [Uuid::from_u128(7); 4]);
        assert_eq!(form.water_height, 25.0);
        assert_eq!(form.height_ranges, [9.0; 4]);
    }
}
