//! The viewer's half of RLV's **forced actions**: what an object's `=force`
//! command makes the viewer do.
//!
//! `sl-rlv` reads the command ([`RlvForceAction`]) and plans an outfit change
//! against the locks in force ([`plan_outfit_action`]); this module asks the
//! world the rest — whether the agent sits, what it may sit on, which groups it
//! is in, how tall it is — and decides, per command, the reference's outcome
//! and what is to be done. Deciding happens while the line is read, command by
//! command, because the order is the reference's contract: in
//! `@remoutfit=force,remoutfit=n` the strip happens before the lock, and in
//! `@remoutfit=n,remoutfit=force` the lock spares what it locks.
//!
//! Doing happens after the line, in [`crate::intake`]'s system: an
//! [`RlvForced`] collects the line's outfit plan and its world actions.
//!
//! Reference (Firestorm, read-only): `RlvHandler::processForceCommand` and the
//! `RlvForceHandler<…>` specialisations in `rlvhandler.cpp`.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use sl_client_bevy::{
    AgentKey, AgentPreferences, Command, GroupKey, GroupRoleKey, ObjectKey, RegionCoordinates,
    SlCommand, SlEvent, SlSessionEvent, Vector,
};
use sl_rlv::{
    ISSUER_WAIT_SECONDS, RlvActionSource, RlvActions, RlvAgentFacts, RlvBehaviour, RlvCameraFocus,
    RlvCameraForce, RlvCameraModeRequest, RlvCameraView, RlvCommand, RlvCurrentCommand,
    RlvFocusTarget, RlvForceAction, RlvGroupThrottle, RlvInventorySource, RlvObject, RlvOutcome,
    RlvOutfit, RlvOutfitPlan, RlvSharedSettings, RlvState, RlvTeleport, RlvTeleportTarget,
    RlvWornInventory, pick_by_prefix, plan_outfit_action,
};
use sl_viewer_kit::avatar_assets::AvatarAssetLibrary;
use sl_viewer_kit::coords::region_handle_at;
use sl_viewer_settings::ViewerSettings;
use sl_viewer_world_api::rlv::{
    RlvCameraControls, RlvForcedFov, RlvTeleportCancelLock, SETTING_HIDE_LOCKED_ATTACHMENTS,
    SETTING_HIDE_LOCKED_LAYERS, rlv_flag, rlv_shared_settings,
};
use sl_viewer_world_api::rlv_gate::RlvWorldView;
use sl_viewer_world_api::rlv_inventory::{RlvInventoryMirror, RlvOutfitRequest, own_outfit};
use sl_viewer_world_api::{AvatarControls, AvatarState, ObjectState, SelfGroundSit};
use sl_viewer_world_api::{CameraLook, CameraLookTarget, CameraRequest, ViewerCamera};
use uuid::Uuid;

/// Something a forced command asks of the world, carried out once the line has
/// been read.
#[derive(Debug, Clone, PartialEq)]
pub enum RlvWorldAction {
    /// Stand up (`@unsit=force`).
    Stand,
    /// Sit on this object (`@sit:<uuid>=force`).
    Sit(Uuid),
    /// Sit on the ground, standing up from an object first (`@sitground=force`).
    SitGround,
    /// Start or stop flying (`@fly[:<bool>]=force`).
    Fly(bool),
    /// Teleport (`@tpto=force`).
    Teleport(RlvTeleport),
    /// Make this group active, `None` for none, and take the title of the role
    /// named, if one is (`@setgroup=force`).
    SetGroup {
        /// The group.
        group: Option<Uuid>,
        /// The role's name, matched as the reference matches it.
        role: Option<String>,
    },
    /// Set the account's hover height, metres (`@adjustheight=force`).
    HoverHeight(f32),
    /// Set the field of view, radians (`@setcam_fov=force`), with whether the
    /// field of view was clamped when the command ran.
    CameraFov {
        /// The vertical field of view.
        radians: f32,
        /// Whether `@setcam_fovmin` or `@setcam_fovmax` was held.
        clamped: bool,
    },
    /// Switch the camera mode (`@setcam_mode=force`).
    CameraMode(RlvCameraModeRequest),
    /// Point the camera at something (`@setcam_focus=force`).
    CameraFocus(RlvCameraFocus),
}

/// What the `=force` commands of one line asked for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RlvForced {
    /// The outfit change, netted over the line.
    pub outfit: RlvOutfitPlan,
    /// The world actions, in order.
    pub actions: Vec<RlvWorldAction>,
    /// Commands that named an issuing object not worn yet, as `@`-lines to run
    /// again once it is (the reference's `RLV_RET_SUCCESS_DELAYED`).
    pub delayed: Vec<String>,
}

impl RlvForced {
    /// Whether the line asked for nothing to be done.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.outfit.is_empty() && self.actions.is_empty() && self.delayed.is_empty()
    }
}

/// What a forced command needs to know about the viewer's world.
pub trait RlvForceWorld {
    /// The inventory the shared folders are read from.
    type Inventory: RlvInventorySource + ?Sized;

    /// Ask the enforcement façade's world source a question on behalf of
    /// `current`, the command being carried out — whose own restrictions it
    /// skips where the reference does.
    fn ask<T>(&self, current: RlvCurrentCommand, ask: impl FnOnce(&dyn RlvActionSource) -> T) -> T;

    /// The object `id`, as the façade describes objects, or `None` when the
    /// world does not hold it.
    fn object(&self, id: Uuid) -> Option<RlvObject>;

    /// Whether the agent flies.
    fn is_flying(&self) -> bool;

    /// The groups the agent is in, id and name, in the order its group list
    /// holds them.
    fn groups(&self) -> Vec<(Uuid, String)>;

    /// The agent's pelvis-to-foot height, metres, or `None` when the body
    /// cannot be measured.
    fn pelvis_to_foot(&self) -> Option<f32>;

    /// Whether the region lets avatars set a hover height
    /// (`AvatarHoverHeightEnabled`).
    fn hover_height_enabled(&self) -> bool;

    /// The session clock, seconds.
    fn now(&self) -> f64;

    /// The once-a-minute limit on `@setgroup=force`.
    fn group_throttle(&mut self) -> &mut RlvGroupThrottle;

    /// The inventory and what is worn from it, or `None` where the viewer has
    /// neither — which leaves the inventory queries unanswered and the outfit
    /// commands failed.
    fn worn(&self) -> Option<RlvWornInventory<'_, Self::Inventory>>;

    /// The agent's own facts the queries read.
    fn agent_facts(&self) -> RlvAgentFacts;

    /// The RLV camera view the forced offsets write, or `None` where the
    /// viewer has no camera — which fails them.
    fn camera_view(&mut self) -> Option<&mut RlvCameraView> {
        None
    }
}

/// A world with nothing in it: no inventory, no objects, no groups, no body.
/// What the forced commands see where the viewer has not wired a world — the
/// gallery specimen and the tests of the line reader.
#[derive(Debug, Default)]
pub struct RlvNoWorld {
    /// The agent.
    pub agent: Uuid,
    /// The throttle `@setgroup` would count against.
    pub throttle: RlvGroupThrottle,
}

impl RlvActionSource for RlvNoWorld {
    fn agent_position(&self) -> [f64; 3] {
        [0.0; 3]
    }

    fn avatar_position(&self, _avatar: Uuid) -> Option<[f64; 3]> {
        None
    }

    fn object_root(&self, object: Uuid) -> Uuid {
        object
    }

    fn is_sitting(&self) -> bool {
        false
    }

    fn has_open_session(&self, _id: Uuid) -> bool {
        false
    }

    fn current_command(&self) -> Option<RlvCurrentCommand> {
        None
    }
}

impl RlvForceWorld for RlvNoWorld {
    type Inventory = sl_viewer_world_api::rlv_inventory::RlvInventoryMirror;

    fn ask<T>(
        &self,
        _current: RlvCurrentCommand,
        ask: impl FnOnce(&dyn RlvActionSource) -> T,
    ) -> T {
        ask(self)
    }

    fn object(&self, _id: Uuid) -> Option<RlvObject> {
        None
    }

    fn is_flying(&self) -> bool {
        false
    }

    fn groups(&self) -> Vec<(Uuid, String)> {
        Vec::new()
    }

    fn pelvis_to_foot(&self) -> Option<f32> {
        None
    }

    fn hover_height_enabled(&self) -> bool {
        false
    }

    fn now(&self) -> f64 {
        0.0
    }

    fn group_throttle(&mut self) -> &mut RlvGroupThrottle {
        &mut self.throttle
    }

    fn worn(&self) -> Option<RlvWornInventory<'_, Self::Inventory>> {
        None
    }

    fn agent_facts(&self) -> RlvAgentFacts {
        RlvAgentFacts::of(self.agent)
    }
}

/// Carry out one `=force` command from `issuer`, as far as deciding goes:
/// check it against the restrictions held now, add what it asks for to
/// `forced`, and answer the reference's outcome. `None` for a force command
/// that is not one of the forced actions (the camera, debug-setting and
/// environment families have their own handlers, and an unknown keyword is
/// the caller's to report).
pub fn decide_force<W: RlvForceWorld>(
    state: &RlvState,
    issuer: Uuid,
    command: &RlvCommand,
    world: &mut W,
    forced: &mut RlvForced,
) -> Option<RlvOutcome> {
    match RlvCameraForce::parse(command) {
        Ok(Some(camera)) => return Some(decide_camera(state, issuer, camera, world, forced)),
        Ok(None) => {}
        Err(outcome) => return Some(outcome),
    }
    let action = match RlvForceAction::parse(command) {
        Ok(Some(action)) => action,
        Ok(None) => return None,
        Err(outcome) => return Some(outcome),
    };
    let current = RlvCurrentCommand::new(issuer, command.behaviour);
    let outcome = match action {
        RlvForceAction::Unsit => {
            // `@unsit=force` stands the agent up unless *another* object holds
            // `@unsit`; not sitting is not a failure.
            if world.ask(current, |source| {
                source.is_sitting() && RlvActions::new(state, source).can_stand_except(issuer)
            }) {
                forced.actions.push(RlvWorldAction::Stand);
            }
            RlvOutcome::Success
        }
        RlvForceAction::Sit(target) => match world.object(target) {
            Some(object) if object.is_volume => {
                if world.ask(current, |source| {
                    RlvActions::new(state, source).can_sit(&object, [0.0; 3])
                }) {
                    forced.actions.push(RlvWorldAction::Sit(target));
                    RlvOutcome::Success
                } else {
                    RlvOutcome::FailedLock
                }
            }
            _not_a_seat => RlvOutcome::FailedOption,
        },
        RlvForceAction::SitGround => {
            if world.ask(current, |source| {
                RlvActions::new(state, source).can_ground_sit_except(issuer)
            }) {
                forced.actions.push(RlvWorldAction::SitGround);
                RlvOutcome::Success
            } else {
                RlvOutcome::FailedLock
            }
        }
        RlvForceAction::Fly(fly) => {
            if fly
                && !world.ask(current, |source| {
                    RlvActions::new(state, source).can_fly_except(issuer)
                })
            {
                RlvOutcome::FailedLock
            } else {
                if world.is_flying() != fly {
                    forced.actions.push(RlvWorldAction::Fly(fly));
                }
                RlvOutcome::Success
            }
        }
        RlvForceAction::Teleport(teleport) => {
            forced.actions.push(RlvWorldAction::Teleport(teleport));
            RlvOutcome::Success
        }
        RlvForceAction::SetGroup { group, role } => {
            if world.ask(current, |source| {
                RlvActions::new(state, source).can_change_active_group(Some(issuer))
            }) {
                match group.pick(&world.groups()) {
                    None => RlvOutcome::FailedOption,
                    Some(group) => {
                        let owns = state.owns_behaviour(issuer, RlvBehaviour::Setgroup);
                        let now = world.now();
                        if world.group_throttle().check(now, issuer, owns) {
                            forced
                                .actions
                                .push(RlvWorldAction::SetGroup { group, role });
                            RlvOutcome::Success
                        } else {
                            RlvOutcome::FailedThrottled
                        }
                    }
                }
            } else {
                RlvOutcome::FailedLock
            }
        }
        RlvForceAction::AdjustHeight(adjust) => {
            if !world.hover_height_enabled() {
                RlvOutcome::FailedDisabled
            } else if let Some(current) = world.pelvis_to_foot() {
                forced
                    .actions
                    .push(RlvWorldAction::HoverHeight(adjust.hover_height(current)));
                RlvOutcome::Success
            } else {
                RlvOutcome::Failed
            }
        }
        outfit => {
            let Some(worn) = world.worn() else {
                return Some(RlvOutcome::Failed);
            };
            let locks = state.locks();
            let outcome = plan_outfit_action(&outfit, issuer, &locks, &worn, &mut forced.outfit)?;
            if outcome == RlvOutcome::SuccessDelayed {
                forced
                    .delayed
                    .push(format!("@{}", crate::rlv_console::command_text(command)));
            }
            outcome
        }
    };
    Some(outcome)
}

/// Decide one camera `=force` command from `issuer`, as the reference's
/// camera force handlers do (`rlvhandler.cpp`): `@setcam_fov` is refused while
/// another object holds `@setcam`, the offsets while the camera preset is
/// locked against `issuer` ([`RlvCameraView::force_offset`]), and
/// `@setcam_focus` when its object is not in view. `@setcam_mode` always
/// succeeds; a mouselook the camera may not enter is refused there, quietly,
/// as `changeCameraToMouselook` refuses it.
fn decide_camera<W: RlvForceWorld>(
    state: &RlvState,
    issuer: Uuid,
    camera: RlvCameraForce,
    world: &mut W,
    forced: &mut RlvForced,
) -> RlvOutcome {
    match camera {
        RlvCameraForce::Fov(radians) => {
            let rules = state.camera();
            if !rules.can_change_fov(issuer) {
                return RlvOutcome::FailedLock;
            }
            forced.actions.push(RlvWorldAction::CameraFov {
                radians,
                clamped: rules.is_fov_clamped(),
            });
            RlvOutcome::Success
        }
        RlvCameraForce::Mode(mode) => {
            forced.actions.push(RlvWorldAction::CameraMode(mode));
            RlvOutcome::Success
        }
        RlvCameraForce::Focus(focus) => {
            if let RlvFocusTarget::Object(id) = focus.target {
                let current = RlvCurrentCommand::new(issuer, RlvBehaviour::SetcamFocus);
                let known = world.object(id).is_some()
                    || world.ask(current, |source| source.avatar_position(id).is_some());
                if !known {
                    return RlvOutcome::FailedOption;
                }
            }
            forced.actions.push(RlvWorldAction::CameraFocus(focus));
            RlvOutcome::Success
        }
        RlvCameraForce::Offset(offset) => world.camera_view().map_or(RlvOutcome::Failed, |view| {
            view.force_offset(state, issuer, offset)
        }),
    }
}

// --- The viewer's world ---------------------------------------------------

/// A region the map is being asked about, for an `@tpto` that named it.
#[derive(Debug, Clone, PartialEq)]
struct PendingTeleport {
    /// The region's name, lower-cased.
    name: String,
    /// Where in it, region metres.
    position: [f32; 3],
    /// The direction to face on arrival.
    look_at: Option<[f32; 3]>,
}

/// An `@`-line that waits for its issuer to be worn.
#[derive(Debug, Clone, PartialEq)]
struct DelayedLine {
    /// The object that said it.
    issuer: Uuid,
    /// The line, one command.
    line: String,
    /// When to give up, on the session clock.
    deadline: f64,
}

/// What the forced actions keep between frames: the facts the grid pushes that
/// they read, and the actions waiting for an answer from it.
#[derive(Resource, Debug, Default)]
pub struct RlvForceState {
    /// The once-a-minute limit on `@setgroup=force`.
    throttle: RlvGroupThrottle,
    /// The agent's groups, id and name, as the grid last listed them.
    groups: Vec<(Uuid, String)>,
    /// The active group's name, if one is active.
    active_group: Option<String>,
    /// Whether the region lets avatars set a hover height.
    hover_enabled: bool,
    /// `@tpto`s to a region by name, waiting for the map to place it.
    teleports: Vec<PendingTeleport>,
    /// `@setgroup` roles, waiting for the group's role list.
    roles: Vec<(GroupKey, String)>,
    /// Lines waiting for their issuer to be worn.
    delayed: Vec<DelayedLine>,
}

impl RlvForceState {
    /// Queue `line` from `issuer` to run again once the issuer is worn, until
    /// [`ISSUER_WAIT_SECONDS`] from `now`.
    pub fn delay(&mut self, issuer: Uuid, line: String, now: f64) {
        self.delayed.push(DelayedLine {
            issuer,
            line,
            deadline: now + ISSUER_WAIT_SECONDS,
        });
    }

    /// Take the delayed lines whose issuer `is_worn` says is worn now, and
    /// drop, with a word in the log, those that waited too long.
    pub fn take_ready(&mut self, now: f64, is_worn: impl Fn(Uuid) -> bool) -> Vec<(Uuid, String)> {
        let mut ready = Vec::new();
        self.delayed.retain(|delayed| {
            if is_worn(delayed.issuer) {
                ready.push((delayed.issuer, delayed.line.clone()));
                false
            } else if now > delayed.deadline {
                info!(
                    "rlv: {} gave up waiting for {} to be worn",
                    delayed.line, delayed.issuer
                );
                false
            } else {
                true
            }
        });
        ready
    }
}

/// Read the facts the forced actions need from the grid's pushes, and finish
/// the actions that were waiting for one: a named region's place on the map,
/// a group's roles.
pub(crate) fn track_rlv_force_facts(
    mut events: MessageReader<SlEvent>,
    mut state: ResMut<RlvForceState>,
    mut commands: MessageWriter<SlCommand>,
    mut teleport_lock: ResMut<RlvTeleportCancelLock>,
) {
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::GroupMemberships(memberships) => {
                state.groups = memberships
                    .iter()
                    .map(|membership| (membership.group_id.uuid(), membership.group_name.clone()))
                    .collect();
            }
            SlSessionEvent::ActiveGroupChanged(active) => {
                state.active_group = active
                    .active_group_id
                    .map(|_group| active.group_name.clone());
            }
            SlSessionEvent::SimulatorFeatures(features) => {
                state.hover_enabled = features.avatar_hover_height_enabled.unwrap_or(false);
            }
            SlSessionEvent::MapBlock(info) => {
                let Some(name) = info.name.as_ref().map(ToString::to_string) else {
                    continue;
                };
                let name = name.to_lowercase();
                let handle = info.region_handle;
                state.teleports.retain(|pending| {
                    if pending.name != name {
                        return true;
                    }
                    let [x, y, z] = pending.position;
                    teleport_lock.lock();
                    commands.write(SlCommand(Command::Teleport {
                        region_handle: handle,
                        position: RegionCoordinates::new(x, y, z),
                        look_at: look_vector(pending.look_at),
                    }));
                    false
                });
            }
            SlSessionEvent::GroupRoleData {
                group_id, roles, ..
            } => {
                let group_id = *group_id;
                state.roles.retain(|(group, wanted)| {
                    if *group != group_id {
                        return true;
                    }
                    let candidates = roles
                        .iter()
                        .filter_map(|role| Some((role.role_id?.uuid(), role.name.as_str())));
                    match pick_by_prefix(candidates, wanted) {
                        Some(role) => {
                            commands.write(SlCommand(Command::UpdateGroupTitle {
                                group_id,
                                title_role_id: GroupRoleKey::from(role),
                            }));
                        }
                        None => info!("rlv: @setgroup found no role {wanted:?} in {group_id:?}"),
                    }
                    false
                });
            }
            _ => {}
        }
    }
}

/// The arrival look-at of a teleport: the direction asked for, else east, which
/// is what a look-at of nothing turns into on the wire.
fn look_vector(look_at: Option<[f32; 3]>) -> Vector {
    let [x, y, z] = look_at.unwrap_or([1.0, 0.0, 0.0]);
    Vector { x, y, z }
}

/// The settings a forced command and an inventory query read, captured once a
/// frame before the settings are lent to the debug-setting handler.
#[derive(Debug, Clone)]
pub(crate) struct RlvForcePrefs {
    /// How shared folders are read.
    shared: RlvSharedSettings,
    /// `RLVaHideLockedAttachments`.
    hide_locked_attachments: bool,
    /// `RLVaHideLockedLayers`.
    hide_locked_layers: bool,
}

impl RlvForcePrefs {
    /// Read them from `settings`.
    pub(crate) fn read(settings: Option<&ViewerSettings>) -> Self {
        Self {
            shared: rlv_shared_settings(settings),
            hide_locked_attachments: rlv_flag(settings, SETTING_HIDE_LOCKED_ATTACHMENTS),
            hide_locked_layers: rlv_flag(settings, SETTING_HIDE_LOCKED_LAYERS),
        }
    }
}

/// What the intake reads to decide and carry out forced actions, bundled as one
/// system parameter.
#[derive(SystemParam)]
pub(crate) struct RlvForceParams<'w, 's> {
    /// The world the façade asks about.
    view: RlvWorldView<'w, 's>,
    /// The inventory, as the RLV mirror holds it.
    inventory: Option<Res<'w, RlvInventoryMirror>>,
    /// The object mirror, for what is worn.
    objects: Option<Res<'w, ObjectState>>,
    /// The avatar mirror, for what is worn and how tall the agent is.
    avatars: Option<Res<'w, AvatarState>>,
    /// The avatar skeleton, to measure the agent with.
    library: Option<Res<'w, AvatarAssetLibrary>>,
    /// What the forced actions keep between frames.
    state: ResMut<'w, RlvForceState>,
    /// The session clock.
    time: Res<'w, Time>,
    /// The ground sit, which `@sitground` starts and `@unsit` ends.
    ground_sit: Option<ResMut<'w, SelfGroundSit>>,
    /// Where the commands go.
    commands: MessageWriter<'w, SlCommand>,
    /// Where an outfit change goes.
    outfit: MessageWriter<'w, RlvOutfitRequest>,
    /// Holds a forced teleport to the end: it offers no Cancel.
    teleport_lock: ResMut<'w, RlvTeleportCancelLock>,
    /// The camera's side of RLV: the view the forced offsets write, the
    /// forced field of view, and where mode and focus requests go.
    camera: RlvForceCamera<'w, 's>,
}

/// The camera seams the forced commands reach, and what the `@getcam_*`
/// queries read, bundled as one system parameter.
#[derive(SystemParam)]
pub(crate) struct RlvForceCamera<'w, 's> {
    /// The RLV camera view.
    controls: ResMut<'w, RlvCameraControls>,
    /// The field of view `@setcam_fov=force` set.
    fov: ResMut<'w, RlvForcedFov>,
    /// Where mode switches and focus requests go.
    requests: MessageWriter<'w, CameraRequest>,
    /// The camera, for its distance from the avatar and its field of view.
    cameras: Query<'w, 's, (&'static GlobalTransform, &'static Projection), With<ViewerCamera>>,
    /// World poses, for the avatar's.
    globals: Query<'w, 's, &'static GlobalTransform, Without<ViewerCamera>>,
}

impl RlvForceCamera<'_, '_> {
    /// How far the camera is from `anchor` (the agent's body root), metres,
    /// and the field of view, radians — the `@getcam_avdist` and `@getcam_fov`
    /// answers (`getCameraPositionGlobal() - getPositionGlobal()`,
    /// `getDefaultFOV()`).
    fn facts(&self, anchor: Option<Entity>) -> (Option<f32>, Option<f32>) {
        let Ok((camera, projection)) = self.cameras.single() else {
            return (None, None);
        };
        let distance = anchor
            .and_then(|anchor| self.globals.get(anchor).ok())
            .map(|avatar| camera.translation().distance(avatar.translation()));
        let fov = match projection {
            Projection::Perspective(perspective) => Some(perspective.fov),
            _ => None,
        };
        (distance, fov)
    }
}

/// One line's view of the viewer's world for [`decide_force`].
struct ViewerForceWorld<'a, 'w, 's> {
    /// The world the façade asks about.
    view: &'a RlvWorldView<'w, 's>,
    /// The inventory and what is worn from it.
    inventory: &'a RlvInventoryMirror,
    /// What is worn.
    outfit: &'a RlvOutfit,
    /// How shared folders are read.
    shared: &'a RlvSharedSettings,
    /// Whether the agent flies.
    flying: bool,
    /// The agent's groups.
    groups: &'a [(Uuid, String)],
    /// Whether the region allows a hover height.
    hover_enabled: bool,
    /// The agent's pelvis-to-foot height.
    pelvis_to_foot: Option<f32>,
    /// The session clock.
    now: f64,
    /// The `@setgroup` throttle.
    throttle: &'a mut RlvGroupThrottle,
    /// The agent's facts.
    facts: &'a RlvAgentFacts,
    /// The RLV camera view.
    camera: &'a mut RlvCameraView,
}

impl RlvForceWorld for ViewerForceWorld<'_, '_, '_> {
    type Inventory = RlvInventoryMirror;

    fn ask<T>(&self, current: RlvCurrentCommand, ask: impl FnOnce(&dyn RlvActionSource) -> T) -> T {
        self.view.with_world(Some(current), |world| ask(world))
    }

    fn object(&self, id: Uuid) -> Option<RlvObject> {
        self.view.object_by_key(ObjectKey::from(id))
    }

    fn is_flying(&self) -> bool {
        self.flying
    }

    fn groups(&self) -> Vec<(Uuid, String)> {
        self.groups.to_vec()
    }

    fn pelvis_to_foot(&self) -> Option<f32> {
        self.pelvis_to_foot
    }

    fn hover_height_enabled(&self) -> bool {
        self.hover_enabled
    }

    fn now(&self) -> f64 {
        self.now
    }

    fn group_throttle(&mut self) -> &mut RlvGroupThrottle {
        self.throttle
    }

    fn worn(&self) -> Option<RlvWornInventory<'_, Self::Inventory>> {
        Some(RlvWornInventory::new(
            self.inventory,
            self.outfit,
            self.shared,
        ))
    }

    fn agent_facts(&self) -> RlvAgentFacts {
        self.facts.clone()
    }

    fn camera_view(&mut self) -> Option<&mut RlvCameraView> {
        Some(self.camera)
    }
}

impl RlvForceParams<'_, '_> {
    /// What the agent is wearing now, as the mirrors say.
    fn outfit(&self, agent: AgentKey) -> RlvOutfit {
        match (
            self.inventory.as_deref(),
            self.objects.as_deref(),
            self.avatars.as_deref(),
        ) {
            (Some(inventory), Some(objects), Some(avatars)) => {
                own_outfit(inventory, objects, avatars, agent)
            }
            (Some(inventory), _, _) => inventory.outfit().clone(),
            _ => RlvOutfit::new(),
        }
    }

    /// Take the delayed lines whose issuer is worn now.
    pub(crate) fn take_ready(&mut self, agent: AgentKey) -> Vec<(Uuid, String)> {
        if self.state.delayed.is_empty() {
            return Vec::new();
        }
        let outfit = self.outfit(agent);
        let now = self.time.elapsed_secs_f64();
        self.state
            .take_ready(now, |issuer| outfit.attachment(issuer).is_some())
    }

    /// Run one line through [`apply_owner_say`](crate::intake::apply_owner_say)
    /// with the viewer's world, and carry out what it forced.
    #[expect(
        clippy::too_many_arguments,
        reason = "the line and the three seams the intake already holds"
    )]
    pub(crate) fn run_line(
        &mut self,
        state: &mut RlvState,
        issuer: Uuid,
        agent: AgentKey,
        line: &str,
        hide: bool,
        ext: &mut impl sl_rlv::RlvExtSource,
        env: &mut impl sl_rlv::RlvEnvSource,
        prefs: &RlvForcePrefs,
        controls: Option<&mut AvatarControls>,
    ) -> crate::intake::OwnerSayRun {
        let outfit = self.outfit(agent);
        let empty = RlvInventoryMirror::default();
        let pelvis_to_foot = self
            .library
            .as_deref()
            .zip(self.avatars.as_deref())
            .and_then(|(library, avatars)| avatars.pelvis_to_foot(library, agent));
        let mut facts = RlvAgentFacts::of(agent.uuid());
        facts.hide_locked_attachments = prefs.hide_locked_attachments;
        facts.hide_locked_layers = prefs.hide_locked_layers;
        facts.sit_target = self.view.seat().map(|seat| {
            self.view
                .object_by_key(seat)
                .map_or_else(|| seat.uuid(), |object| object.root)
        });
        facts.active_group.clone_from(&self.state.active_group);
        facts.hover_height = self
            .avatars
            .as_deref()
            .map(|avatars| avatars.hover_offset(agent));
        let anchor = self
            .avatars
            .as_deref()
            .and_then(|avatars| avatars.body_root_of(agent));
        (facts.camera_avatar_distance, facts.camera_field_of_view) = self.camera.facts(anchor);
        let now = self.time.elapsed_secs_f64();
        let flying = controls.as_deref().is_some_and(|controls| controls.flying);
        let force_state = &mut *self.state;
        let mut world = ViewerForceWorld {
            view: &self.view,
            inventory: self.inventory.as_deref().unwrap_or(&empty),
            outfit: &outfit,
            shared: &prefs.shared,
            flying,
            groups: &force_state.groups,
            hover_enabled: force_state.hover_enabled,
            pelvis_to_foot,
            now,
            throttle: &mut force_state.throttle,
            facts: &facts,
            camera: &mut self.camera.controls.view,
        };
        let mut run = crate::intake::apply_owner_say(
            state,
            issuer,
            agent.uuid(),
            line,
            hide,
            ext,
            env,
            &mut world,
        );
        let forced = core::mem::take(&mut run.forced);
        for line in forced.delayed {
            self.state.delay(issuer, line, now);
        }
        let change = forced.outfit.finish();
        if !change.is_empty() {
            info!("rlv: {issuer} forces an outfit change: {change:?}");
            self.outfit.write(RlvOutfitRequest(change));
        }
        let mut controls = controls;
        for action in forced.actions {
            info!("rlv: {issuer} forces {action:?}");
            self.carry_out(action, controls.as_deref_mut());
        }
        run
    }

    /// Carry out one world action.
    fn carry_out(&mut self, action: RlvWorldAction, controls: Option<&mut AvatarControls>) {
        match action {
            RlvWorldAction::Stand => {
                if let Some(ground) = self.ground_sit.as_deref_mut() {
                    ground.sitting = false;
                }
                self.commands.write(SlCommand(Command::Stand));
            }
            RlvWorldAction::Sit(target) => {
                self.commands.write(SlCommand(Command::Sit {
                    target: ObjectKey::from(target),
                    offset: Vector {
                        x: 0.0,
                        y: 0.0,
                        z: 0.0,
                    },
                }));
            }
            RlvWorldAction::SitGround => {
                // As the land pie's Sit Here does: an object-seated avatar
                // ignores the ground-sit control, so it stands first.
                if self.view.seat().is_some() {
                    self.commands.write(SlCommand(Command::Stand));
                }
                if let Some(ground) = self.ground_sit.as_deref_mut() {
                    ground.sitting = true;
                }
                self.commands.write(SlCommand(Command::SitOnGround));
            }
            RlvWorldAction::Fly(fly) => {
                if let Some(controls) = controls {
                    controls.flying = fly;
                }
            }
            RlvWorldAction::Teleport(teleport) => self.teleport(teleport),
            RlvWorldAction::SetGroup { group, role } => {
                let group = group.map(GroupKey::from);
                self.commands
                    .write(SlCommand(Command::ActivateGroup(group)));
                if let (Some(group), Some(role)) = (group, role) {
                    self.state
                        .roles
                        .retain(|(pending, _role)| *pending != group);
                    self.state.roles.push((group, role));
                    self.commands
                        .write(SlCommand(Command::RequestGroupRoles(group)));
                }
            }
            RlvWorldAction::HoverHeight(height) => {
                let preferences = AgentPreferences {
                    hover_height: Some(f64::from(height)),
                    ..AgentPreferences::default()
                };
                self.commands
                    .write(SlCommand(Command::SetAgentPreferences(Box::new(
                        preferences,
                    ))));
            }
            RlvWorldAction::CameraFov { radians, clamped } => {
                self.camera.fov.force(radians, clamped);
            }
            RlvWorldAction::CameraMode(mode) => {
                self.camera.requests.write(match mode {
                    RlvCameraModeRequest::Mouselook => CameraRequest::Mouselook,
                    RlvCameraModeRequest::ThirdPerson => CameraRequest::ThirdPerson,
                    RlvCameraModeRequest::Reset => CameraRequest::Reset,
                });
            }
            RlvWorldAction::CameraFocus(focus) => {
                let target = match focus.target {
                    RlvFocusTarget::Region(point) => CameraLookTarget::RegionPoint(point),
                    RlvFocusTarget::Object(id) => CameraLookTarget::Object(id),
                };
                self.camera.requests.write(CameraRequest::Look(CameraLook {
                    target,
                    distance: focus.distance,
                    direction: focus.direction,
                }));
            }
        }
    }

    /// Teleport as `@tpto` asked: straight to a global point, or once the map
    /// has said where a named region is.
    fn teleport(&mut self, teleport: RlvTeleport) {
        match teleport.target {
            RlvTeleportTarget::Global([east, north, up]) => {
                let Some(handle) = region_handle_at(east, north) else {
                    warn!("rlv: @tpto names no region at {east}, {north}");
                    return;
                };
                let (corner_east, corner_north) = handle.global_coordinates();
                let position = RegionCoordinates::new(
                    narrow(east - f64::from(corner_east)),
                    narrow(north - f64::from(corner_north)),
                    narrow(up),
                );
                // `@tpto` may not be cancelled (`teleportViaLocation`'s
                // `setCanCancelTp(false)`).
                self.teleport_lock.lock();
                self.commands.write(SlCommand(Command::Teleport {
                    region_handle: handle,
                    position,
                    look_at: look_vector(teleport.look_at),
                }));
            }
            RlvTeleportTarget::Region { name, position } => {
                self.commands
                    .write(SlCommand(Command::RequestMapByName { name: name.clone() }));
                self.state.teleports.push(PendingTeleport {
                    name: name.to_lowercase(),
                    position,
                    look_at: teleport.look_at,
                });
            }
            other => warn!("rlv: a teleport target this viewer does not know: {other:?}"),
        }
    }
}

/// A region-local metre count as an `f32`: within a region's 256 m, or a few
/// km of height, far inside `f32`'s range.
const fn narrow(metres: f64) -> f32 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "region-local metres are far inside f32 range"
    )]
    let out = metres as f32;
    out
}

#[cfg(test)]
mod tests;
