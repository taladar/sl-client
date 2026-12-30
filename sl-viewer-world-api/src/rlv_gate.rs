//! The viewer's **RLV gate**: the one thing a send path asks before it writes a
//! command a worn object may have forbidden, and — its receive half, in
//! `receive` — the one thing a receive path asks before it shows what the grid
//! sent.
//!
//! [`sl_rlv::RlvActions`] is the reference's `RlvActions` façade — every
//! `canX()` predicate, answered from the held restrictions. It needs an
//! [`RlvActionSource`] for the few facts about the world a pure crate cannot
//! know: where the agent is, where another avatar is, which linkset a prim
//! belongs to, whether the agent sits, whether an IM session is open, and four
//! settings. [`ViewerRlvWorld`] is that source over the viewer's world mirror,
//! and [`RlvGate`] is the system parameter that builds one where a question is
//! asked, so every send path asks the *same* façade the same way.
//!
//! # Off means off
//!
//! Turning the `RestrainedLove` master switch off releases everything the
//! engine held ([`RlvSession::release_all`]), and an engine holding nothing
//! allows everything. So the gate does not read the switch at all: a viewer
//! with RLV off, or with RLV on and nothing worn that speaks it, answers `yes`
//! to every question without building a world view. That is also the fast
//! path, which matters because the touch and hover paths ask every frame.
//!
//! # Coordinates
//!
//! The façade measures distances (`@fartouch`, `@sittp`, `@tplocal`, the IM
//! exclusion ranges) in **global** Second Life metres. The viewer draws the
//! world in a Bevy frame anchored at the current region's corner, so a position
//! here is the entity's translation turned back into Second Life axes plus the
//! current region's global corner ([`RlvGate::global_from_local`]). Both ends
//! of every distance go through the same conversion, so the region anchor
//! cancels out of every comparison but `@tplocal`'s, which names a destination
//! the caller already has in global form.
//!
//! Reference (Firestorm, read-only): `rlvactions.cpp` (the façade and its
//! callers' contract), `llviewermenu.cpp` and `lltoolpie.cpp` (the choke points
//! that consult it).

use std::collections::HashSet;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use sl_client_bevy::{
    AgentKey, ChatChannel, ChatType, Command, ObjectKey, RegionCoordinates, RegionHandle,
    ScopedObjectId, SlAgentParcel, SlIdentity, Uuid, Vector,
};
use sl_rlv::{
    RlvActionSource, RlvBehaviour, RlvCurrentCommand, RlvOutfit, RlvSharedSettings,
    RlvWearableSlot, RlvWornInventory,
};

/// The façade and the vocabulary its answers come in, re-exported so a send
/// path needs this seam and not the language crate behind it.
pub use sl_rlv::{
    RlvActions, RlvChatDecision, RlvChatVolume, RlvCheckType, RlvObject, RlvObjectKind, RlvReply,
};
use sl_viewer_kit::coords::bevy_to_sl_vec;
use sl_viewer_settings::ViewerSettings;

use crate::rlv::{
    RlvSession, SETTING_CAN_OOC, SETTING_SHOW_ELLIPSIS, SETTING_SHOW_REDIRECT_CHAT_TYPING,
    SETTING_SPLIT_REDIRECT_CHAT, rlv_flag, rlv_shared_settings, rlv_string,
};
use crate::rlv_inventory::{RlvInventoryMirror, own_outfit};
use crate::{AvatarState, ObjectState, SelfGroundSit, is_hud_point};

/// The current region's south-west corner, in its own frame.
const REGION_CORNER: Vector = Vector {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};

/// The IM sessions — one-to-one, group and conference — the viewer has open,
/// by session id (for a one-to-one session, the other avatar's id; for a group
/// session, the group's).
///
/// `@startim` refuses to *start* a conversation but lets an open one go on, so
/// the gate has to know which are open. The conversations surface owns them
/// and lives above this tier; it keeps this set in step, and the gate reads it.
#[derive(Resource, Debug, Default, Clone, PartialEq, Eq)]
pub struct OpenImSessions {
    /// The open sessions' ids.
    open: HashSet<Uuid>,
}

impl OpenImSessions {
    /// Whether a session with `id` is open.
    #[must_use]
    pub fn contains(&self, id: Uuid) -> bool {
        self.open.contains(&id)
    }

    /// Replace the whole set, reporting whether it changed (so the caller can
    /// write through `set_if_neq`-style and leave change detection quiet).
    pub fn replace(&mut self, open: HashSet<Uuid>) -> bool {
        if self.open == open {
            return false;
        }
        self.open = open;
        true
    }
}

/// Which refusal notice a send path raises when the gate says no — the
/// reference's `RlvStringKeys::Blocked` keys a refusal *tells* the user about.
/// Most refusals are silent there too (a greyed entry says it already); these
/// are the ones a gesture with no menu entry needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RlvNotice {
    /// `blocked_teleport`: a teleport did not start.
    Teleport,
    /// `blocked_autopilot`: a double-click hop did not start.
    AutoPilot,
    /// `blocked_share`: inventory was not given to `recipient` (`@share`).
    Share {
        /// The avatar the inventory was for.
        recipient: AgentKey,
    },
    /// `blocked_startim`: no IM session was opened with `recipient`
    /// (`@startim`).
    StartIm {
        /// The avatar or group, by the name the caller knows it by.
        recipient: String,
    },
    /// `blocked_startconf`: no conference was started, because `recipient`
    /// may not be IMed (`@startim`).
    StartConference {
        /// The invitee that stopped it.
        recipient: AgentKey,
    },
    /// `blocked_permattach`: a script was refused `PERMISSION_ATTACH`, since
    /// no new attachment may be worn.
    PermissionAttach {
        /// The object whose script asked, by its name.
        object: String,
    },
    /// `blocked_permteleport`: a script was refused `PERMISSION_TELEPORT`
    /// under `@tploc`.
    PermissionTeleport {
        /// The object whose script asked, by its name.
        object: String,
    },
    /// `blocked_viewxxx`: a notecard, script or texture window did not open
    /// (`@viewnote`, `@viewscript`, `@viewtexture`).
    View {
        /// Which kind of window.
        kind: crate::rlv::RlvViewKind,
    },
}

/// Raised (with [`Commands::trigger`]) when a send path refused something RLV
/// forbids and the user should be told; the RLV interface crate answers it
/// with the matching notice. Nothing observes it in a viewer without that
/// crate, which is the right answer there: nothing is ever refused.
#[derive(Event, Debug, Clone, PartialEq, Eq)]
pub struct RlvBlocked(pub RlvNotice);

/// [`RlvGate`] with somewhere to raise its refusal notices, for a send path
/// that has no [`Commands`] of its own to lend: one parameter instead of two.
#[derive(SystemParam)]
pub struct RlvRefusals<'w, 's> {
    /// The gate.
    pub gate: RlvGate<'w, 's>,
    /// Where a refusal's notice is raised.
    pub commands: Commands<'w, 's>,
}

impl core::fmt::Debug for RlvRefusals<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("RlvRefusals")
            .field("gate", &self.gate)
            .finish_non_exhaustive()
    }
}

impl RlvRefusals<'_, '_> {
    /// [`RlvGate::check_teleport_to`].
    pub fn check_teleport_to(
        &mut self,
        region: RegionHandle,
        position: &RegionCoordinates,
    ) -> bool {
        self.gate
            .check_teleport_to(region, position, &mut self.commands)
    }

    /// [`RlvGate::check_give_to`].
    pub fn check_give_to(&mut self, recipient: AgentKey) -> bool {
        self.gate.check_give_to(recipient, &mut self.commands)
    }
}

/// Whom an outgoing IM line is for, as [`RlvGate::outgoing_im_text`] asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImRecipient {
    /// A one-to-one session with this avatar.
    Agent(Uuid),
    /// This group's session.
    Group(Uuid),
    /// An ad-hoc conference.
    Conference,
}

/// A region-local position in global metres.
fn global_target(region: RegionHandle, position: &RegionCoordinates) -> [f64; 3] {
    let (east, north) = region.global_coordinates();
    [
        f64::from(east) + f64::from(position.x()),
        f64::from(north) + f64::from(position.y()),
        f64::from(position.z()),
    ]
}

/// The settings the façade reads, captured once per question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "four independent reference settings, read as the four flags they are"
)]
struct ChatSettings {
    /// `RestrainedLoveCanOOC`.
    can_ooc: bool,
    /// `RestrainedLoveShowEllipsis`.
    show_ellipsis: bool,
    /// `RLVaSplitRedirectChat`.
    split_redirect_chat: bool,
    /// `RLVaShowRedirectChatTyping`.
    show_redirect_chat_typing: bool,
}

impl ChatSettings {
    /// Read the four from `settings`, falling back to the roster's defaults.
    fn read(settings: Option<&ViewerSettings>) -> Self {
        Self {
            can_ooc: rlv_flag(settings, SETTING_CAN_OOC),
            show_ellipsis: rlv_flag(settings, SETTING_SHOW_ELLIPSIS),
            split_redirect_chat: rlv_flag(settings, SETTING_SPLIT_REDIRECT_CHAT),
            show_redirect_chat_typing: rlv_flag(settings, SETTING_SHOW_REDIRECT_CHAT_TYPING),
        }
    }
}

/// The viewer's world as the RLV façade sees it: the [`RlvActionSource`] over
/// the object and avatar mirrors.
///
/// Built by [`RlvGate`] for one question and dropped after it — it borrows the
/// mirrors rather than copying them.
pub struct ViewerRlvWorld<'view> {
    /// Where the agent stands, in global metres.
    agent: [f64; 3],
    /// Whether the agent sits on something.
    sitting: bool,
    /// The object mirror, for linkset roots.
    objects: Option<&'view ObjectState>,
    /// Where each other avatar is, in global metres, resolved on demand.
    avatar: &'view dyn Fn(Uuid) -> Option<[f64; 3]>,
    /// The open IM sessions.
    sessions: Option<&'view OpenImSessions>,
    /// The four settings the façade reads.
    settings: ChatSettings,
    /// The object command being carried out, if the question is asked on an
    /// object's behalf.
    current: Option<RlvCurrentCommand>,
}

impl core::fmt::Debug for ViewerRlvWorld<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ViewerRlvWorld")
            .field("agent", &self.agent)
            .field("sitting", &self.sitting)
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

impl RlvActionSource for ViewerRlvWorld<'_> {
    fn agent_position(&self) -> [f64; 3] {
        self.agent
    }

    fn avatar_position(&self, avatar: Uuid) -> Option<[f64; 3]> {
        (self.avatar)(avatar)
    }

    fn object_root(&self, object: Uuid) -> Uuid {
        self.objects
            .and_then(|objects| {
                objects
                    .scoped_by_full_id(object)
                    .into_iter()
                    .find_map(|scoped| objects.pick_summary(scoped))
            })
            .map_or(object, |summary| summary.root_full.uuid())
    }

    fn is_sitting(&self) -> bool {
        self.sitting
    }

    fn has_open_session(&self, id: Uuid) -> bool {
        self.sessions.is_some_and(|sessions| sessions.contains(id))
    }

    /// The viewer's own send paths never act on an object's behalf, so this is
    /// `None` for them; a forced action carries out an object's command and
    /// names it ([`RlvWorldView::with_world`]).
    fn current_command(&self) -> Option<RlvCurrentCommand> {
        self.current
    }

    fn can_ooc(&self) -> bool {
        self.settings.can_ooc
    }

    fn show_ellipsis(&self) -> bool {
        self.settings.show_ellipsis
    }

    fn split_redirect_chat(&self) -> bool {
        self.settings.split_redirect_chat
    }

    fn show_redirect_chat_typing(&self) -> bool {
        self.settings.show_redirect_chat_typing
    }
}

/// The gate's copy of what it reads from resources its askers also write:
/// the ground sit ([`SelfGroundSit`]) and the viewer settings
/// ([`ViewerSettings`]: the chat flags and the `blocked_sendim`,
/// `blocked_recvim`, `blocked_recvim_remote` and `blocked_tplurerequest_remote`
/// strings).
/// Kept in step by [`mirror_gate_inputs`].
///
/// The sit and stand paths hold `ResMut<SelfGroundSit>`, and menu handlers
/// `ResMut<ViewerSettings>`, in the same system that asks the gate, which
/// Bevy refuses if the gate reads either itself (B0002). The copy is at most
/// a frame behind, which no answer can notice: a sit or a settings change and
/// the next action are never one frame.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct RlvViewerMirror {
    /// Whether the local avatar sat on the ground as of the last copy.
    ground_sitting: bool,
    /// The chat flags as of the last copy.
    chat: ChatSettings,
    /// The text a blocked IM carries, as of the last copy.
    blocked_sendim: String,
    /// The text a censored incoming IM is shown with, as of the last copy.
    blocked_recvim: String,
    /// What the sender of a censored IM is told, as of the last copy.
    blocked_recvim_remote: String,
    /// What the sender of a refused teleport offer or request is told, as of
    /// the last copy.
    blocked_tplurerequest_remote: String,
    /// How shared folders are read, as of the last copy — what a folder lock
    /// resolves through.
    shared: RlvSharedSettings,
}

impl RlvViewerMirror {
    /// The copy of `ground_sit` and `settings`, each read the way the gate
    /// reads them when absent.
    fn of(ground_sit: Option<&SelfGroundSit>, settings: Option<&ViewerSettings>) -> Self {
        Self {
            ground_sitting: ground_sit.is_some_and(|ground| ground.sitting),
            chat: ChatSettings::read(settings),
            blocked_sendim: rlv_string(settings, "blocked_sendim"),
            blocked_recvim: rlv_string(settings, "blocked_recvim"),
            blocked_recvim_remote: rlv_string(settings, "blocked_recvim_remote"),
            blocked_tplurerequest_remote: rlv_string(settings, "blocked_tplurerequest_remote"),
            shared: rlv_shared_settings(settings),
        }
    }
}

impl Default for RlvViewerMirror {
    fn default() -> Self {
        Self::of(None, None)
    }
}

/// Copy the ground sit and the settings into [`RlvViewerMirror`] — registered
/// by the RLV plugin in `Last`, so every write of a frame is copied.
pub fn mirror_gate_inputs(
    ground_sit: Option<Res<SelfGroundSit>>,
    settings: Option<Res<ViewerSettings>>,
    mut mirror: ResMut<RlvViewerMirror>,
) {
    let unchanged = !mirror.is_added()
        && ground_sit
            .as_ref()
            .is_none_or(|ground| !ground.is_changed())
        && settings
            .as_ref()
            .is_none_or(|settings| !settings.is_changed());
    if unchanged {
        return;
    }
    mirror.set_if_neq(RlvViewerMirror::of(
        ground_sit.as_deref(),
        settings.as_deref(),
    ));
}

/// The send-side gate: the system parameter every send path asks before it
/// writes a command an RLV restriction may forbid.
///
/// Ask with [`allows`](Self::allows), handing it the one façade predicate the
/// path is about; describe the object a world-interaction question is about
/// with [`object`](Self::object). A path asks once and both refuses the command
/// and greys its menu entry from that one answer, so the entry and the action
/// cannot disagree.
#[derive(Debug, SystemParam)]
pub struct RlvGate<'w, 's> {
    /// The RLV engine; absent in a viewer that never registered it.
    session: Option<Res<'w, RlvSession>>,
    /// The world the façade asks about.
    view: RlvWorldView<'w, 's>,
}

/// The viewer's world as [`RlvGate`] reads it, without the RLV engine — for a
/// system that holds [`RlvSession`] mutably (the command intake, which carries
/// out forced actions) and so cannot take the gate.
#[derive(Debug, SystemParam)]
pub struct RlvWorldView<'w, 's> {
    /// The ground sit and the settings the façade reads, as copied — see
    /// [`RlvViewerMirror`] for why not the resources themselves.
    mirror: Option<Res<'w, RlvViewerMirror>>,
    /// Who the agent is and which region it is in.
    identity: Option<Res<'w, SlIdentity>>,
    /// The agent's seat.
    parcel: Option<Res<'w, SlAgentParcel>>,
    /// The object mirror.
    objects: Option<Res<'w, ObjectState>>,
    /// The avatar mirror.
    avatars: Option<Res<'w, AvatarState>>,
    /// The open IM sessions.
    sessions: Option<Res<'w, OpenImSessions>>,
    /// The inventory as the RLV rules read it, for the locks on what is worn.
    inventory: Option<Res<'w, RlvInventoryMirror>>,
    /// Where everything is drawn.
    transforms: Query<'w, 's, &'static GlobalTransform>,
}

impl RlvWorldView<'_, '_> {
    /// Build the façade's world source — with `current` the object command
    /// being carried out, if one is — and hand it to `ask`.
    pub fn with_world<T>(
        &self,
        current: Option<RlvCurrentCommand>,
        ask: impl FnOnce(&ViewerRlvWorld<'_>) -> T,
    ) -> T {
        let avatar = |id: Uuid| self.avatar_global(AgentKey::from(id));
        let world = ViewerRlvWorld {
            agent: self.agent_global(),
            sitting: self.is_sitting(),
            objects: self.objects.as_deref(),
            avatar: &avatar,
            sessions: self.sessions.as_deref(),
            settings: self
                .mirror
                .as_ref()
                .map_or_else(|| ChatSettings::read(None), |mirror| mirror.chat),
            current,
        };
        ask(&world)
    }

    /// What the agent wears now — the inventory's wearables and gestures and
    /// the attachments the world shows on it — or `None` before the agent and
    /// the mirrors are known.
    #[must_use]
    pub fn own_outfit(&self) -> Option<RlvOutfit> {
        let agent = self.identity.as_ref()?.agent_id?;
        Some(own_outfit(
            self.inventory.as_deref()?,
            self.objects.as_deref()?,
            self.avatars.as_deref()?,
            agent,
        ))
    }

    /// The object the agent sits on, if it sits on one.
    #[must_use]
    pub fn seat(&self) -> Option<ObjectKey> {
        self.parcel.as_ref().and_then(|parcel| parcel.seated_on)
    }

    /// [`object`](Self::object) by grid-wide key, for a path that holds the
    /// key rather than the scoped id (an inventory item's worn object, a
    /// purchase dialog, an object's command naming a seat).
    #[must_use]
    pub fn object_by_key(&self, key: ObjectKey) -> Option<RlvObject> {
        let objects = self.objects.as_ref()?;
        objects
            .scoped_by_full_id(key.uuid())
            .into_iter()
            .find_map(|scoped| self.object(scoped))
    }

    /// Whether the agent sits — on an object, or on the ground, as the
    /// reference's `isSitting` counts both.
    #[must_use]
    pub fn is_sitting(&self) -> bool {
        self.parcel
            .as_ref()
            .is_some_and(|parcel| parcel.seated_on.is_some())
            || self
                .mirror
                .as_ref()
                .is_some_and(|mirror| mirror.ground_sitting)
    }

    /// The current region, whose corner the Bevy frame is anchored at.
    fn region(&self) -> Option<RegionHandle> {
        self.identity
            .as_ref()
            .and_then(|identity| identity.region_handle)
    }

    /// A position in the current region's frame (Second Life axes, metres from
    /// its south-west corner) in global metres.
    #[must_use]
    pub fn global_from_local(&self, local: Vector) -> [f64; 3] {
        let (east, north) = self
            .region()
            .map_or((0, 0), RegionHandle::global_coordinates);
        [
            f64::from(east) + f64::from(local.x),
            f64::from(north) + f64::from(local.y),
            f64::from(local.z),
        ]
    }

    /// Where `entity` is drawn, in global metres.
    fn entity_global(&self, entity: Entity) -> Option<[f64; 3]> {
        let transform = self.transforms.get(entity).ok()?;
        Some(self.global_from_local(bevy_to_sl_vec(transform.translation())))
    }

    /// Where `avatar` is, in global metres, or `None` when it is not drawn.
    fn avatar_global(&self, avatar: AgentKey) -> Option<[f64; 3]> {
        let anchor = self.avatars.as_ref()?.body_root_of(avatar)?;
        self.entity_global(anchor)
    }

    /// Where the agent is, in global metres. An agent not drawn yet is put at
    /// the current region's corner, which is as good as anywhere: nothing it
    /// could measure against is drawn either.
    fn agent_global(&self) -> [f64; 3] {
        self.identity
            .as_ref()
            .and_then(|identity| identity.agent_id)
            .and_then(|agent| self.avatar_global(agent))
            .unwrap_or_else(|| self.global_from_local(REGION_CORNER))
    }

    /// Describe the object a world-interaction question is about: its linkset
    /// root, whether it is worn and by whom, where it is, and whether the
    /// agent owns it. `None` for an object the mirror does not hold.
    #[must_use]
    pub fn object(&self, scoped: ScopedObjectId) -> Option<RlvObject> {
        let objects = self.objects.as_ref()?;
        let summary = objects.pick_summary(scoped)?;
        let own = self
            .identity
            .as_ref()
            .and_then(|identity| identity.agent_id);
        let kind = match summary.wearer {
            None => RlvObjectKind::World,
            Some(wearer) => {
                let hud = objects
                    .attachment_point_of(summary.root_scoped)
                    .is_some_and(is_hud_point);
                let wearer = self
                    .avatars
                    .as_ref()
                    .and_then(|avatars| avatars.by_scoped.get(&wearer).copied());
                match wearer {
                    _wearer if hud => RlvObjectKind::Hud,
                    Some(wearer) if Some(wearer) != own => RlvObjectKind::AttachmentOther {
                        wearer: wearer.uuid(),
                    },
                    _own_or_unknown => RlvObjectKind::AttachmentSelf,
                }
            }
        };
        let position = objects
            .entity_by_scoped(&scoped)
            .and_then(|entity| self.entity_global(entity))
            .unwrap_or_else(|| self.agent_global());
        let object = RlvObject::world(summary.picked_full.uuid(), position)
            .rooted_at(summary.root_full.uuid())
            .of_kind(kind);
        Some(if objects.agent_owns(&summary.root_scoped) {
            object.owned_by_agent()
        } else {
            object
        })
    }

    /// Where `point` — a picked point in the Bevy world frame — lies from the
    /// centre of the prim `scoped`, in Second Life axes: the pick offset the
    /// `@fartouch` and `@sittp` radii are measured with
    /// (`LLPickInfo::mObjectOffset`). Zero when the prim is not drawn.
    #[must_use]
    pub fn pick_offset(&self, scoped: ScopedObjectId, point: Vec3) -> [f32; 3] {
        let centre = self
            .objects
            .as_ref()
            .and_then(|objects| objects.entity_by_scoped(&scoped))
            .and_then(|entity| self.transforms.get(entity).ok())
            .map(GlobalTransform::translation);
        centre.map_or([0.0; 3], |centre| {
            let offset = bevy_to_sl_vec(Vec3::new(
                point.x - centre.x,
                point.y - centre.y,
                point.z - centre.z,
            ));
            [offset.x, offset.y, offset.z]
        })
    }

    /// [`pick_offset`](Self::pick_offset) of a point stated in the prim's own
    /// frame — what a pie pick carries (`SurfaceFrame::Object`) — turned back
    /// into the world first.
    #[must_use]
    pub fn pick_offset_in_object(&self, scoped: ScopedObjectId, local: &Vector) -> [f32; 3] {
        let object = self
            .objects
            .as_ref()
            .and_then(|objects| objects.entity_by_scoped(&scoped))
            .and_then(|entity| self.transforms.get(entity).ok());
        object.map_or([0.0; 3], |object| {
            let point = object.transform_point(Vec3::new(local.x, local.y, local.z));
            self.pick_offset(scoped, point)
        })
    }
}

impl RlvGate<'_, '_> {
    /// [`RlvWorldView::is_sitting`].
    #[must_use]
    pub fn is_sitting(&self) -> bool {
        self.view.is_sitting()
    }

    /// Whether the user may take the worn item `item` off — no lock holds the
    /// attachment it is, or the layer it is worn on, or a folder it is in
    /// (`isLockedAttachment` / `isLockedWearable`, which grey the inventory's
    /// Detach and Take Off). `nostrip` does not count: it stops only forced
    /// removals. An item that is not worn, or not known, may.
    #[must_use]
    pub fn allows_take_off(&self, item: Uuid) -> bool {
        if self.is_unrestricted() {
            return true;
        }
        let (Some(session), Some(outfit), Some(inventory)) = (
            self.session.as_ref(),
            self.view.own_outfit(),
            self.view.inventory.as_deref(),
        ) else {
            return true;
        };
        let shared = self
            .view
            .mirror
            .as_ref()
            .map_or_else(|| rlv_shared_settings(None), |mirror| mirror.shared.clone());
        let worn = RlvWornInventory::new(inventory, &outfit, &shared);
        let locks = session.state().locks();
        if let Some(attachment) = outfit.attachment_of_item(item) {
            return !locks.is_attachment_locked(attachment, None, &worn);
        }
        RlvWearableSlot::all()
            .find(|&slot| outfit.wearables_on(slot).contains(&item))
            .is_none_or(|slot| !locks.is_wearable_locked(slot, item, None, &worn))
    }

    /// The attachments of the agent's a lock holds on, by their root object
    /// (`isLockedAttachment` of each worn one): what a detach of several has
    /// to leave on. Empty with nothing restricted.
    #[must_use]
    pub fn attachments_held_on(&self) -> HashSet<Uuid> {
        if self.is_unrestricted() {
            return HashSet::new();
        }
        let (Some(session), Some(outfit), Some(inventory)) = (
            self.session.as_ref(),
            self.view.own_outfit(),
            self.view.inventory.as_deref(),
        ) else {
            return HashSet::new();
        };
        let shared = self
            .view
            .mirror
            .as_ref()
            .map_or_else(|| rlv_shared_settings(None), |mirror| mirror.shared.clone());
        let worn = RlvWornInventory::new(inventory, &outfit, &shared);
        let locks = session.state().locks();
        outfit
            .attachments()
            .filter(|attachment| locks.is_attachment_locked(attachment, None, &worn))
            .map(|attachment| attachment.root)
            .collect()
    }

    /// [`RlvWorldView::global_from_local`].
    #[must_use]
    pub fn global_from_local(&self, local: Vector) -> [f64; 3] {
        self.view.global_from_local(local)
    }

    /// [`RlvWorldView::object`].
    #[must_use]
    pub fn object(&self, scoped: ScopedObjectId) -> Option<RlvObject> {
        self.view.object(scoped)
    }

    /// [`RlvWorldView::object_by_key`].
    #[must_use]
    pub fn object_by_key(&self, key: ObjectKey) -> Option<RlvObject> {
        self.view.object_by_key(key)
    }

    /// [`RlvWorldView::pick_offset`].
    #[must_use]
    pub fn pick_offset(&self, scoped: ScopedObjectId, point: Vec3) -> [f32; 3] {
        self.view.pick_offset(scoped, point)
    }

    /// [`RlvWorldView::pick_offset_in_object`].
    #[must_use]
    pub fn pick_offset_in_object(&self, scoped: ScopedObjectId, local: &Vector) -> [f32; 3] {
        self.view.pick_offset_in_object(scoped, local)
    }

    /// Whether a whole outfit may be put on in place of the worn one: no
    /// attachment point and no wearable layer is locked either way
    /// ([`RlvLocks::has_any_outfit_lock`](sl_rlv::RlvLocks::has_any_outfit_lock)),
    /// the check of the Character Tests' Test Male / Test Female.
    #[must_use]
    pub fn allows_outfit_replace(&self) -> bool {
        self.is_unrestricted()
            || self
                .session
                .as_ref()
                .is_none_or(|session| !session.state().locks().has_any_outfit_lock())
    }

    /// Whether nothing is held, so every question is `yes` — RLV off, or on
    /// with nothing restricting.
    #[must_use]
    pub fn is_unrestricted(&self) -> bool {
        self.session
            .as_ref()
            .is_none_or(|session| session.state().restricting_objects().next().is_none())
    }

    /// Ask the façade one question. `yes` without asking when nothing is held.
    #[must_use]
    pub fn allows(&self, ask: impl FnOnce(&RlvActions<'_, ViewerRlvWorld<'_>>) -> bool) -> bool {
        self.ask(ask).unwrap_or(true)
    }

    /// Ask the façade a question that is not a yes/no — the chat decision, an
    /// edit check type — or `None` when nothing is held and the caller should
    /// go ahead unchanged.
    pub fn ask<T>(&self, ask: impl FnOnce(&RlvActions<'_, ViewerRlvWorld<'_>>) -> T) -> Option<T> {
        let session = self.session.as_ref()?;
        if self.is_unrestricted() {
            return None;
        }
        Some(
            self.view
                .with_world(None, |world| ask(&RlvActions::new(session.state(), world))),
        )
    }

    /// Whether a location teleport to `position` in `region` may start — the
    /// one teleport gate every location surface asks (map, minimap, search,
    /// profile, radar, SLURL, Retry), as the reference's
    /// `LLAgent::teleportViaLocation` asks once for all of them: a local hop
    /// answers to `@tplocal` / `@sittp`, a longer one to `@tploc`.
    #[must_use]
    pub fn allows_teleport_to(&self, region: RegionHandle, position: &RegionCoordinates) -> bool {
        let target = global_target(region, position);
        self.allows(|rlv| {
            if rlv.is_local_teleport(target) {
                rlv.can_teleport_to_local(target)
            } else {
                rlv.can_teleport_to_location()
            }
        })
    }

    /// [`allows_teleport_to`](Self::allows_teleport_to), telling the user
    /// when it says no, as the reference's `teleportViaLocation` does — what a
    /// teleport surface calls right before it writes the command.
    pub fn check_teleport_to(
        &self,
        region: RegionHandle,
        position: &RegionCoordinates,
        commands: &mut Commands,
    ) -> bool {
        let allowed = self.allows_teleport_to(region, position);
        if !allowed {
            info!("teleport: RLV forbids teleporting to {region:?} {position:?}");
            commands.trigger(RlvBlocked(RlvNotice::Teleport));
        }
        allowed
    }

    /// [`allows_landmark_teleport`](Self::allows_landmark_teleport), telling
    /// the user when it says no (`teleportViaLandmark`).
    pub fn check_landmark_teleport(&self, commands: &mut Commands) -> bool {
        let allowed = self.allows_landmark_teleport();
        if !allowed {
            info!("teleport: RLV forbids landmark teleports");
            commands.trigger(RlvBlocked(RlvNotice::Teleport));
        }
        allowed
    }

    /// What a typed chat line turns into once RLV has had its say — the chat
    /// bar's choke point (`LLFloaterIMNearbyChat::sendChatFromViewer`), shared
    /// by every local-chat input: the line as asked, the line at a clamped
    /// volume or with a filtered text (`@chatshout`, `@sendchat`, `@emote`),
    /// one shouted line per `@redirchat` channel, or nothing at all.
    ///
    /// Only the three volumes a person can chat at are asked about; any other
    /// chat type (none of the viewer's inputs sends one) goes out unchanged.
    #[must_use]
    pub fn chat_commands(
        &self,
        channel: ChatChannel,
        chat_type: ChatType,
        message: &str,
    ) -> Vec<Command> {
        let as_asked = || Command::Chat {
            message: message.to_owned(),
            chat_type,
            channel,
        };
        let volume = match chat_type {
            ChatType::Whisper => RlvChatVolume::Whisper,
            ChatType::Normal => RlvChatVolume::Normal,
            ChatType::Shout => RlvChatVolume::Shout,
            _other => return vec![as_asked()],
        };
        let Some(decision) = self.ask(|rlv| rlv.outgoing_chat(channel.0, volume, message)) else {
            return vec![as_asked()];
        };
        match decision {
            RlvChatDecision::Send {
                channel,
                volume,
                text,
            } => vec![Command::Chat {
                message: text,
                chat_type: match volume {
                    RlvChatVolume::Whisper => ChatType::Whisper,
                    RlvChatVolume::Shout => ChatType::Shout,
                    // A volume the façade gains later is chat all the same.
                    _normal => ChatType::Normal,
                },
                channel: ChatChannel(channel),
            }],
            RlvChatDecision::Blocked => {
                info!("chat: RLV forbids the line on channel {}", channel.0);
                Vec::new()
            }
            // `RlvUtil::sendChatReply`: a redirected line is shouted on its
            // channel, as every reply is.
            RlvChatDecision::Redirected(lines) => lines
                .into_iter()
                .map(|line| Command::Chat {
                    message: line.message,
                    chat_type: ChatType::Shout,
                    channel: ChatChannel(line.channel),
                })
                .collect(),
            // A decision this gate does not know how to carry out is not one
            // to guess at with someone's restraints on.
            unknown => {
                warn!("chat: RLV decided {unknown:?}, which this viewer cannot carry out");
                Vec::new()
            }
        }
    }

    /// The text an IM actually carries once RLV has had its say — the
    /// conversation send's choke point (`LLFloaterIMSession::sendMsg`). Under
    /// `@sendim` / `@sendimto` a line the agent may not send is not dropped but
    /// replaced with the `blocked_sendim` string, so the other side learns the
    /// viewer stopped it.
    ///
    /// A conference counts as blocked whenever either restriction is held: the
    /// reference lets it through only when it may IM every participant, and
    /// with no participant list to read it filters, as the reference does for
    /// a session with no speakers.
    #[must_use]
    pub fn outgoing_im_text(&self, to: ImRecipient, message: &str) -> String {
        let held = self.session.as_ref().is_some_and(|session| {
            let state = session.state();
            state.has_behaviour(RlvBehaviour::Sendim) || state.has_behaviour(RlvBehaviour::Sendimto)
        });
        if !held {
            return message.to_owned();
        }
        let filtered = match to {
            ImRecipient::Agent(id) | ImRecipient::Group(id) => {
                !self.allows(|rlv| rlv.can_send_im(id))
            }
            ImRecipient::Conference => true,
        };
        if filtered {
            info!("im: RLV replaces the line with the blocked notice");
            self.view.mirror.as_ref().map_or_else(
                || rlv_string(None, "blocked_sendim"),
                |mirror| mirror.blocked_sendim.clone(),
            )
        } else {
            message.to_owned()
        }
    }

    /// Whether an IM session with `recipient` may be started (`@startim`,
    /// `@startimto`), an already open one always going on — the gate in front
    /// of opening a conversation (`LLAvatarActions::startIM`).
    #[must_use]
    pub fn allows_start_im(&self, recipient: Uuid) -> bool {
        self.allows(|rlv| rlv.can_start_im(recipient, false))
    }

    /// Whether inventory may be given to `recipient` (`@share`, `@share:<id>`),
    /// telling the user when it may not — `LLGiveInventory`'s gate, which every
    /// give path (a drop on an avatar, Share, a profile drop) goes through.
    pub fn check_give_to(&self, recipient: AgentKey, commands: &mut Commands) -> bool {
        let allowed = self.allows(|rlv| rlv.can_give_inventory_to(recipient.uuid()));
        if !allowed {
            info!("give inventory: RLV forbids giving to {recipient:?}");
            commands.trigger(RlvBlocked(RlvNotice::Share { recipient }));
        }
        allowed
    }

    /// Whether a landmark teleport may start (`@tplm`, `@unsit` while seated)
    /// — `LLAgent::teleportViaLandmark`'s gate.
    #[must_use]
    pub fn allows_landmark_teleport(&self) -> bool {
        self.allows(|rlv| rlv.can_teleport_via_landmark(false))
    }

    /// Whether a double-click may hop the agent to `position` in `region` —
    /// `lltoolpie`'s gate, which asks only the short-range restrictions
    /// (`@tplocal`, `@sittp`), however far the hop is.
    #[must_use]
    pub fn allows_local_hop_to(&self, region: RegionHandle, position: &RegionCoordinates) -> bool {
        let target = global_target(region, position);
        self.allows(|rlv| rlv.can_teleport_to_local(target))
    }

    /// Whether the linkset `root` may be deleted, returned or duplicated
    /// (`rlvCanDeleteOrReturn`): what the object pie's Delete and Return,
    /// the Delete key and a Shift-drag copy all ask.
    ///
    /// An object the mirror does not know is refused while anything is held,
    /// as the pie greys an entry it cannot ask about.
    #[must_use]
    pub fn allows_delete_or_return(&self, root: ScopedObjectId) -> bool {
        if self.is_unrestricted() {
            return true;
        }
        let Some(object) = self.object(root) else {
            return false;
        };
        let editable =
            self.view.objects.as_ref().is_some_and(|objects| {
                objects.agent_owns(&root) || objects.agent_can_modify(&root)
            });
        // Whether the agent sits on this linkset, which `@unsit` keeps in the
        // world.
        let seated_on_it = self
            .view
            .seat()
            .and_then(|seat| self.object_by_key(seat))
            .is_some_and(|seat| seat.root == object.root);
        self.allows(|rlv| rlv.can_delete_or_return(&object, editable, seated_on_it))
    }
}

mod receive;

pub use receive::{
    ALLOWIDLE_AWAY_TIMEOUT_SECONDS, RlvImDecision, RlvIncomingChat, RlvPermissionAsk,
    RlvPermissionPlan, RlvPermissionVerdict, RlvSessionKind, is_linden_name,
};

#[cfg(test)]
mod tests;
