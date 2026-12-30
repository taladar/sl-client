//! `=force` — the things a worn object makes the avatar *do*.
//!
//! A restriction says what may not happen; a `=force` command makes something
//! happen now: `@sit:<uuid>=force` sits the avatar down, `@tpto:…=force`
//! teleports it, `@attach:outfits/latex=force` dresses it. None of them change
//! [`RlvState`](crate::RlvState) — the state machine answers them with
//! [`RlvOutcome::NotAStateChange`] — so this module is what a consumer hands
//! them to instead:
//!
//! - [`RlvForceAction::parse`] reads one command into what it asks for, with
//!   the reference's option grammar and its failures (`rlvhandler.cpp:2834`);
//! - [`RlvOutfitPlanner`] is the reference's `RlvForceWear`
//!   (`rlvhelper.cpp:1252`): it turns the wear and strip commands of one chat
//!   line into a single outfit change — what to take off, what to put on and
//!   where — honouring every lock and every `nostrip`, which the consumer then
//!   sends in one go;
//! - [`RlvGroupThrottle`] is the 60-second throttle on `@setgroup=force`.
//!
//! Like the rest of the crate this decides and does not act: sitting, flying
//! and teleporting are the consumer's, as are the facts about what is worn.

use std::collections::{BTreeMap, BTreeSet};

use uuid::Uuid;

use crate::behaviour::{RlvBehaviour, RlvBehaviourFlags};
use crate::command::RlvCommand;
use crate::extension::parse_prefix;
use crate::inventory::{
    RlvInventoryItem, RlvInventorySource, RlvItemKind, RlvOutfitAction, RlvSharedInventory,
    attach_point_of_item, is_item_strippable,
};
use crate::locks::{RlvLockKind, RlvLockSource, RlvLocks, RlvWearMask, RlvWornAttachment};
use crate::query::{RlvAttachGroup, RlvAttachmentPoint, RlvPathTarget, RlvWearableSlot};
use crate::state::RlvOutcome;
use crate::worn::RlvWornInventory;

/// How long `@setgroup=force` is throttled after it changed the group
/// (`RLV_SETGROUP_THROTTLE`, `rlvdefines.h:93`).
pub const SETGROUP_THROTTLE_SECONDS: f64 = 60.0;

/// How long `@attachthis=force` from an object that is not rezzed yet waits
/// for it to turn up before giving up (`RlvCommandOptionGetPathCallback`,
/// `rlvhelper.cpp:1013`).
pub const ISSUER_WAIT_SECONDS: f64 = 30.0;

/// The lowest hover height `@adjustheight` may set, in metres
/// (`MIN_HOVER_Z`, `llvoavatar.cpp`).
pub const MIN_HOVER_Z: f32 = -3.0;

/// The highest hover height `@adjustheight` may set, in metres
/// (`MAX_HOVER_Z`, `llvoavatar.cpp`).
pub const MAX_HOVER_Z: f32 = 3.0;

// --------------------------------------------------------------- the command

/// Where `@tpto` sends the avatar.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum RlvTeleportTarget {
    /// `@tpto:<x>/<y>/<z>=force` — a point in global grid coordinates, metres.
    Global([f64; 3]),
    /// `@tpto:<region>/<x>/<y>/<z>=force` — a point in a region named by name,
    /// which the consumer has to look up on the map first. The name arrives
    /// lower-cased, as every option does; the map lookup is case-insensitive.
    Region {
        /// The region's name.
        name: String,
        /// The point within it, region metres.
        position: [f32; 3],
    },
}

/// What `@tpto` asked for: where, and which way to face on arrival.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct RlvTeleport {
    /// The destination.
    pub target: RlvTeleportTarget,
    /// The direction to look on arrival — the x axis turned by the requested
    /// angle about z — or `None` when no angle was given.
    pub look_at: Option<[f32; 3]>,
}

/// Which group `@setgroup=force` asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RlvGroupChoice {
    /// `none` — no active group.
    None,
    /// A group by id. A nil id is the same as `none`.
    Id(Uuid),
    /// A group by name: the agent's group whose name is exactly this (case
    /// ignored), else the **last** whose name starts with it
    /// ([`RlvGroupChoice::pick`]).
    Name(String),
}

impl RlvGroupChoice {
    /// Pick the group this choice names among the agent's `groups` (id and
    /// name, in the order the agent's group list holds them), as
    /// `RlvForceHandler<RLV_BHVR_SETGROUP>` does (`rlvhandler.cpp:3251`).
    ///
    /// `Some(None)` is "no group"; `None` is "no such group", which the
    /// reference answers with [`RlvOutcome::FailedOption`]. A group by id has
    /// to be one the agent is in.
    #[must_use]
    pub fn pick(&self, groups: &[(Uuid, String)]) -> Option<Option<Uuid>> {
        match self {
            Self::None => Some(None),
            Self::Id(id) if id.is_nil() => Some(None),
            Self::Id(id) => groups
                .iter()
                .any(|(group, _)| group == id)
                .then_some(Some(*id)),
            Self::Name(name) => {
                pick_by_prefix(groups.iter().map(|(id, n)| (*id, n.as_str())), name).map(Some)
            }
        }
    }
}

/// The reference's name match for groups and roles: an exact match
/// (case ignored) wins outright, otherwise the **last** name that starts with
/// `wanted` does.
#[must_use]
pub fn pick_by_prefix<'name>(
    candidates: impl IntoIterator<Item = (Uuid, &'name str)>,
    wanted: &str,
) -> Option<Uuid> {
    let wanted = wanted.to_lowercase();
    let mut found = None;
    for (id, name) in candidates {
        let lower = name.to_lowercase();
        if lower.starts_with(&wanted) {
            found = Some(id);
            if lower.len() == wanted.len() {
                break;
            }
        }
    }
    found
}

/// What `@adjustheight` asks for (`RlvCommandOptionAdjustHeight`,
/// `rlvhelper.cpp:1113`).
///
/// The new hover height is `(pelvis_to_foot - current) * multiplier + offset`,
/// clamped to [`MIN_HOVER_Z`]..=[`MAX_HOVER_Z`]: a script that knows the shape
/// it was built for can keep the avatar's feet where they were on any other
/// shape. The one-number form is a plain offset in **centimetres**.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct RlvHeightAdjust {
    /// The pelvis-to-foot distance the script was written for, metres.
    pub pelvis_to_foot: f32,
    /// How much of the difference to the current shape to apply.
    pub multiplier: f32,
    /// A fixed offset on top, metres.
    pub offset: f32,
}

impl RlvHeightAdjust {
    /// The hover height to set for an avatar whose pelvis-to-foot distance is
    /// `current`.
    #[must_use]
    pub fn hover_height(self, current: f32) -> f32 {
        ((self.pelvis_to_foot - current) * self.multiplier + self.offset)
            .clamp(MIN_HOVER_Z, MAX_HOVER_Z)
    }
}

/// How a force-wear command names what to wear (`FORCEWEAR_CONTEXT_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RlvWearContext {
    /// The option is a shared-folder path (`@attach:<path>=force`).
    Folder,
    /// The option names something worn — nothing for the issuing object, a
    /// slot, a point or an attachment — and the folders it was worn from are
    /// what is meant (`@attachthis[:<option>]=force`).
    Object(RlvPathTarget),
}

/// One force-wear command: `@attach…`, `@addoutfit…`, `@detachall`,
/// `@detachthis…` and their synonyms.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RlvForceWear {
    /// Wear (replacing or adding) or take off.
    pub action: RlvOutfitAction,
    /// The `all` spelling: every non-hidden folder below as well.
    pub subtree: bool,
    /// How the option names the folders.
    pub context: RlvWearContext,
    /// The option, for [`RlvWearContext::Folder`]; empty otherwise.
    pub path: String,
}

/// What one `=force` command asks for.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum RlvForceAction {
    /// `@unsit=force` — stand up, unless another object holds `@unsit`.
    Unsit,
    /// `@sit:<uuid>=force` — sit on that object.
    Sit(Uuid),
    /// `@sitground=force`, or `@sit:<nil>=force` — sit on the ground, standing
    /// up from an object first.
    SitGround,
    /// `@tpto:…=force`.
    Teleport(RlvTeleport),
    /// `@fly[:<bool>]=force` — start (default) or stop flying.
    Fly(bool),
    /// `@setgroup:<group>[;<role>]=force`.
    SetGroup {
        /// The group.
        group: RlvGroupChoice,
        /// The role to take the title of, matched by name like the group.
        role: Option<String>,
    },
    /// `@adjustheight:…=force`.
    AdjustHeight(RlvHeightAdjust),
    /// `@detachme=force` — take the issuing object off, `nostrip` or not.
    DetachMe,
    /// A force-wear command.
    Wear(RlvForceWear),
    /// `@detach[:<option>]=force` / `@remattach[:<option>]=force`: a shared
    /// folder, an attachment point, a point group, an attachment by id, or
    /// everything. Resolve the option with [`RlvGenericOption::resolve`].
    Detach(String),
    /// `@remoutfit[:<option>]=force`: a shared folder, a wearable slot, or
    /// every slot.
    RemoveOutfit(String),
}

impl RlvForceAction {
    /// Read a `=force` command.
    ///
    /// `Ok(None)` for a force command that is not this module's — the camera,
    /// overlay, debug-setting and environment families have their own
    /// handlers, and an unknown keyword is the consumer's to report.
    ///
    /// # Errors
    ///
    /// The reference's answer when the option does not parse:
    /// [`RlvOutcome::FailedOption`].
    pub fn parse(command: &RlvCommand) -> Result<Option<Self>, RlvOutcome> {
        let option = command.option.as_deref().unwrap_or_default();
        let action = match command.behaviour {
            RlvBehaviour::Unsit => {
                if !option.is_empty() {
                    return Err(RlvOutcome::FailedOption);
                }
                Self::Unsit
            }
            RlvBehaviour::Sit => {
                let target = parse_uuid(option).ok_or(RlvOutcome::FailedOption)?;
                if target.is_nil() {
                    Self::SitGround
                } else {
                    Self::Sit(target)
                }
            }
            RlvBehaviour::Sitground => Self::SitGround,
            RlvBehaviour::Tpto => Self::Teleport(parse_teleport(option)?),
            RlvBehaviour::Fly => Self::Fly(if option.is_empty() {
                true
            } else {
                parse_force_bool(option).ok_or(RlvOutcome::FailedOption)?
            }),
            RlvBehaviour::Setgroup => parse_setgroup(option)?,
            RlvBehaviour::Adjustheight => {
                Self::AdjustHeight(parse_adjust_height(option).ok_or(RlvOutcome::FailedOption)?)
            }
            RlvBehaviour::Detachme => {
                if !option.is_empty() {
                    return Err(RlvOutcome::FailedOption);
                }
                Self::DetachMe
            }
            RlvBehaviour::Detach | RlvBehaviour::Remattach => Self::Detach(option.to_owned()),
            RlvBehaviour::Remoutfit => Self::RemoveOutfit(option.to_owned()),
            RlvBehaviour::ForceWear => Self::Wear(parse_force_wear(command, option)?),
            _ => return Ok(None),
        };
        Ok(Some(action))
    }
}

/// Read the keyword of a force-wear command into its action, scope and context,
/// as the reference's dictionary rows spell them (`rlvhelper.cpp:255`).
fn parse_force_wear(command: &RlvCommand, option: &str) -> Result<RlvForceWear, RlvOutcome> {
    let keyword = command.keyword.as_str();
    let subtree = command
        .entry
        .is_some_and(|entry| entry.flags.contains(RlvBehaviourFlags::SUBTREE));
    let action = if keyword.starts_with("detach") {
        RlvOutfitAction::Remove
    } else if keyword.ends_with("over") {
        RlvOutfitAction::Add
    } else {
        // `attach…`, `addoutfit…` and the `…overorreplace` synonyms.
        RlvOutfitAction::Replace
    };
    let context = if keyword.contains("this") {
        RlvWearContext::Object(crate::query::parse_path_target(option)?)
    } else {
        RlvWearContext::Folder
    };
    Ok(RlvForceWear {
        action,
        subtree,
        context,
        path: if context == RlvWearContext::Folder {
            option.to_owned()
        } else {
            String::new()
        },
    })
}

/// A UUID the way `LLUUID::set` takes one: the 36-character hyphenated form.
pub(crate) fn parse_uuid(text: &str) -> Option<Uuid> {
    (text.len() == 36)
        .then(|| Uuid::parse_str(text).ok())
        .flatten()
}

/// The reference's `parseOption<bool>` (`rlvhelper.cpp:830`): an integer that
/// is `0` or `1`, or the words `true` / `false`.
fn parse_force_bool(text: &str) -> Option<bool> {
    if let Some(number) = parse_prefix::<i64>(text) {
        return match number {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        };
    }
    match text.trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// `sscanf("%lf/%lf/%lf")`: three numbers separated by `/`, the last of which
/// may be followed by anything.
pub(crate) fn parse_vector<T: core::str::FromStr + Copy + Default>(text: &str) -> Option<[T; 3]> {
    let mut parts = text.splitn(3, '/');
    let x = parts.next()?.trim_start().parse::<T>().ok()?;
    let y = parts.next()?.trim_start().parse::<T>().ok()?;
    let z = parse_prefix::<T>(parts.next()?)?;
    Some([x, y, z])
}

/// `@tpto:<x>/<y>/<z>[;<angle>]` or `@tpto:<region>/<x>/<y>/<z>[;<angle>]`
/// (`rlvhandler.cpp:3376`).
fn parse_teleport(option: &str) -> Result<RlvTeleport, RlvOutcome> {
    if option.is_empty() {
        return Err(RlvOutcome::FailedOption);
    }
    let mut fields = option.split(';');
    let destination = fields.next().unwrap_or_default();
    let look_at = match fields.next() {
        Some(angle) => {
            let angle = parse_prefix::<f32>(angle).ok_or(RlvOutcome::FailedOption)?;
            Some([angle.cos(), angle.sin(), 0.0])
        }
        None => None,
    };
    let target = if let Some(global) = parse_vector::<f64>(destination) {
        RlvTeleportTarget::Global(global)
    } else {
        let parts: Vec<&str> = destination.split('/').collect();
        let [name, ..] = parts.as_slice() else {
            return Err(RlvOutcome::FailedOption);
        };
        let rest = destination
            .get(name.len().saturating_add(1)..)
            .unwrap_or_default();
        let position = (parts.len() == 4)
            .then(|| parse_vector::<f32>(rest))
            .flatten()
            .ok_or(RlvOutcome::FailedOption)?;
        RlvTeleportTarget::Region {
            name: (*name).to_owned(),
            position,
        }
    };
    Ok(RlvTeleport { target, look_at })
}

/// `@setgroup:<none|uuid|name>[;<role>]` (`rlvhandler.cpp:3251`).
fn parse_setgroup(option: &str) -> Result<RlvForceAction, RlvOutcome> {
    if option.is_empty() {
        return Err(RlvOutcome::FailedOption);
    }
    let fields: Vec<&str> = option.split(';').collect();
    let (group, role) = match fields.as_slice() {
        [group] => (*group, None),
        [group, role] => (*group, Some((*role).to_owned())),
        _ => return Err(RlvOutcome::FailedOption),
    };
    let group = if group == "none" {
        RlvGroupChoice::None
    } else if let Some(id) = parse_uuid(group) {
        RlvGroupChoice::Id(id)
    } else {
        RlvGroupChoice::Name(group.to_owned())
    };
    Ok(RlvForceAction::SetGroup { group, role })
}

/// `@adjustheight:<offset cm>` or
/// `@adjustheight:<pelvis to foot>;<multiplier>[;<offset>]`.
fn parse_adjust_height(option: &str) -> Option<RlvHeightAdjust> {
    let number = |text: &str| text.trim().parse::<f32>().ok();
    let fields: Vec<&str> = option.split(';').collect();
    match fields.as_slice() {
        [offset] => Some(RlvHeightAdjust {
            pelvis_to_foot: 0.0,
            multiplier: 0.0,
            offset: number(offset)? / 100.0,
        }),
        [pelvis, multiplier] => Some(RlvHeightAdjust {
            pelvis_to_foot: number(pelvis)?,
            multiplier: number(multiplier)?,
            offset: 0.0,
        }),
        [pelvis, multiplier, offset] => Some(RlvHeightAdjust {
            pelvis_to_foot: number(pelvis)?,
            multiplier: number(multiplier)?,
            offset: number(offset)?,
        }),
        _ => None,
    }
}

/// A command option read the reference's generic way
/// (`parseOption<RlvCommandOptionGeneric>`, `rlvhelper.cpp:943`): the first
/// reading that fits, in a fixed order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RlvGenericOption {
    /// No option.
    Empty,
    /// A wearable slot name.
    Slot(RlvWearableSlot),
    /// An attachment point name.
    Point(RlvAttachmentPoint),
    /// An id.
    Id(Uuid),
    /// A shared folder, by path, partial names allowed.
    Folder(Uuid),
    /// An attachment point group.
    Group(RlvAttachGroup),
    /// Something else — a vector, a number or plain text, none of which a
    /// force command here takes.
    Other,
}

impl RlvGenericOption {
    /// Read `option`, resolving a path against `shared`.
    #[must_use]
    pub fn resolve<S: RlvInventorySource + ?Sized>(
        option: &str,
        shared: &RlvSharedInventory<'_, S>,
    ) -> Self {
        if option.is_empty() {
            return Self::Empty;
        }
        if let Some(slot) = RlvWearableSlot::from_name(option) {
            return Self::Slot(slot);
        }
        if let Some(point) = RlvAttachmentPoint::from_name(option) {
            return Self::Point(point);
        }
        if let Some(id) = parse_uuid(option) {
            return Self::Id(id);
        }
        if let Some(folder) = shared.folder_at(option, true) {
            return Self::Folder(folder);
        }
        if let Some(group) = RlvAttachGroup::from_name(option) {
            return Self::Group(group);
        }
        Self::Other
    }
}

// ------------------------------------------------------------- the throttle

/// The throttle on `@setgroup=force` (`RlvHandler::checkActiveGroupThrottle`,
/// `rlvhandler.cpp:737`).
///
/// One change a minute — except that the object holding `@setgroup` itself
/// may change it once more inside the minute, so a script can set the group
/// and then its title.
#[derive(Debug, Clone, Default)]
pub struct RlvGroupThrottle {
    /// When the current minute ends, in the consumer's seconds.
    expires_at: Option<f64>,
    /// The lock owner that used its extra change this minute.
    extra_used_by: Option<Uuid>,
}

impl RlvGroupThrottle {
    /// Whether `object` may change the group at `now`, counting the change if
    /// so. `owns_setgroup` is whether `object` is the one object holding
    /// `@setgroup` ([`RlvState::owns_behaviour`](crate::RlvState::owns_behaviour)).
    pub fn check(&mut self, now: f64, object: Uuid, owns_setgroup: bool) -> bool {
        if self.expires_at.is_none_or(|expires| now >= expires) {
            self.expires_at = Some(now + SETGROUP_THROTTLE_SECONDS);
            self.extra_used_by = None;
            return true;
        }
        if self.extra_used_by.is_none() && owns_setgroup {
            self.extra_used_by = Some(object);
            self.expires_at = Some(now + SETGROUP_THROTTLE_SECONDS);
            return true;
        }
        false
    }
}

// --------------------------------------------------------------- the planner

/// The `ATTACHMENT_ADD` bit a point index carries when an attachment is added
/// rather than replacing (`llviewerjointattachment.h`).
const ATTACHMENT_ADD: u8 = 0x80;

/// One attachment to put on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct RlvAttachRequest {
    /// The inventory item to wear (never a link).
    pub item: Uuid,
    /// Where: `None` lets the item go where it was last worn.
    pub point: Option<RlvAttachmentPoint>,
    /// Whether to add it beside what is on the point rather than replace.
    pub add: bool,
}

impl RlvAttachRequest {
    /// Wear `item` on `point` (where it was last worn for `None`), beside what
    /// is there when `add`, else in its place.
    #[must_use]
    pub const fn new(item: Uuid, point: Option<RlvAttachmentPoint>, add: bool) -> Self {
        Self { item, point, add }
    }
}

/// What one line of force commands does to the outfit, ready to send
/// (`RlvForceWear::done`, `rlvhelper.cpp:1731`).
///
/// Removals go first, then the wearables and gestures, then the attachments —
/// the reference attaches only once the outfit update has gone through.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RlvOutfitChange {
    /// Worn wearables (body parts never) to take off, by item.
    pub take_off: Vec<Uuid>,
    /// Attachments to detach.
    pub detach: Vec<RlvWornAttachment>,
    /// Gestures to deactivate, by item.
    pub deactivate_gestures: Vec<Uuid>,
    /// Wearables to put on, by item. A body part replaces its slot's; clothing
    /// is added, what it replaces having been listed in
    /// [`take_off`](Self::take_off).
    pub wear: Vec<Uuid>,
    /// Gestures to activate, by item.
    pub activate_gestures: Vec<Uuid>,
    /// Attachments to put on, in item-id order, as the reference's pending
    /// map sends them.
    pub attach: Vec<RlvAttachRequest>,
}

impl RlvOutfitChange {
    /// Whether there is nothing to do.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.take_off.is_empty()
            && self.detach.is_empty()
            && self.deactivate_gestures.is_empty()
            && self.wear.is_empty()
            && self.activate_gestures.is_empty()
            && self.attach.is_empty()
    }
}

/// What the wear and strip commands of one line have asked for so far
/// (the lists `RlvForceWear` keeps between `forceFolder` and `done`).
///
/// Later commands of the line see what earlier ones asked for: a
/// `@remattach=force,attach:outfit=force` line takes everything off and puts
/// the outfit's attachments back on, and the plan nets the two out rather
/// than detaching and re-attaching the same thing. Each command is planned
/// through an [`RlvOutfitPlanner`] built against the locks in force *at that
/// command*, because a line may change them half-way; [`finish`](Self::finish)
/// turns the whole into one [`RlvOutfitChange`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RlvOutfitPlan {
    /// Wearables to take off, by item.
    remove_wearables: Vec<Uuid>,
    /// Attachments to detach.
    remove_attachments: Vec<RlvWornAttachment>,
    /// Gestures to deactivate.
    remove_gestures: Vec<Uuid>,
    /// Wearables to put on, by slot code.
    add_wearables: BTreeMap<u8, Vec<Uuid>>,
    /// Attachments to put on, by point index (`| ATTACHMENT_ADD` to add).
    add_attachments: BTreeMap<u8, Vec<Uuid>>,
    /// Gestures to activate.
    add_gestures: Vec<Uuid>,
}

impl RlvOutfitPlan {
    /// Whether nothing has been asked for.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.remove_wearables.is_empty()
            && self.remove_attachments.is_empty()
            && self.remove_gestures.is_empty()
            && self.add_wearables.is_empty()
            && self.add_attachments.is_empty()
            && self.add_gestures.is_empty()
    }

    /// Detach `attachment` whatever its locks and `nostrip` say — what
    /// `@detachme=force` does (`rlvhandler.cpp:2913`): the object is taking
    /// itself off.
    pub fn detach_unchecked(&mut self, attachment: RlvWornAttachment) {
        if let Some(item) = attachment.item {
            for list in self.add_attachments.values_mut() {
                list.retain(|&planned| planned != item);
            }
            self.add_attachments.retain(|_, list| !list.is_empty());
        }
        if !self
            .remove_attachments
            .iter()
            .any(|planned| planned.root == attachment.root)
        {
            self.remove_attachments.push(attachment);
        }
    }

    /// The change all the commands so far add up to.
    #[must_use]
    pub fn finish(self) -> RlvOutfitChange {
        let mut pending: BTreeMap<Uuid, u8> = BTreeMap::new();
        for (&key, items) in &self.add_attachments {
            for &item in items {
                pending.insert(item, key);
            }
        }
        RlvOutfitChange {
            take_off: self.remove_wearables,
            detach: self.remove_attachments,
            deactivate_gestures: self.remove_gestures,
            wear: self.add_wearables.into_values().flatten().collect(),
            activate_gestures: self.add_gestures,
            attach: pending
                .into_iter()
                .map(|(item, key)| RlvAttachRequest {
                    item,
                    point: RlvAttachmentPoint::from_index(key & !ATTACHMENT_ADD),
                    add: key & ATTACHMENT_ADD != 0,
                })
                .collect(),
        }
    }
}

/// Plans one force-wear command into an [`RlvOutfitPlan`] (`RlvForceWear`,
/// `rlvhelper.cpp:1252`).
#[derive(Debug)]
pub struct RlvOutfitPlanner<'plan, L, S: ?Sized> {
    /// The locks in force.
    locks: &'plan RlvLocks,
    /// What is worn, and the inventory the locks read.
    worn: &'plan L,
    /// The shared folders.
    shared: RlvSharedInventory<'plan, S>,
    /// The line's plan so far.
    plan: &'plan mut RlvOutfitPlan,
}

impl<'plan, L: RlvLockSource, S: RlvInventorySource + ?Sized> RlvOutfitPlanner<'plan, L, S> {
    /// A planner adding to `plan`.
    #[must_use]
    pub const fn new(
        locks: &'plan RlvLocks,
        worn: &'plan L,
        shared: RlvSharedInventory<'plan, S>,
        plan: &'plan mut RlvOutfitPlan,
    ) -> Self {
        Self {
            locks,
            worn,
            shared,
            plan,
        }
    }

    /// Wear or strip a shared folder (`RlvForceWear::forceFolder`,
    /// `rlvhelper.cpp:1275`).
    pub fn force_folder(&mut self, folder: Uuid, action: RlvOutfitAction, subtree: bool) {
        let source = self.shared.source();
        let collected = self.shared.collect(folder, action, subtree);
        let mut seen_slots: BTreeSet<u8> = BTreeSet::new();
        for listed in &collected.items {
            let Some(item) = (match listed.link {
                Some(target) => source.item(target),
                None => Some(listed.clone()),
            }) else {
                continue;
            };
            let mut current = if action.is_wear() {
                collected.action_for(listed.parent, source)
            } else {
                action
            };
            match item.kind {
                RlvItemKind::BodyPart | RlvItemKind::Clothing => {
                    let Some(slot) = item.slot else { continue };
                    if action.is_wear() {
                        // The first of a slot uses the folder's action; any
                        // more of the same slot are added beside it.
                        if seen_slots.contains(&slot.code()) {
                            current = RlvOutfitAction::Add;
                        }
                        if allows(self.can_wear_item(listed, slot), current) {
                            if !self.is_add_wearable(item.id) {
                                self.add_wearable(item.id, slot, current);
                            }
                            seen_slots.insert(slot.code());
                        }
                    } else if self.worn.wearables_on(slot).contains(&item.id)
                        && self.is_force_removable(slot, item.id, None)
                    {
                        self.remove_wearable(item.id);
                    }
                }
                RlvItemKind::Object => {
                    if action.is_wear() {
                        let mask = self.can_attach_item(listed);
                        if allows(mask, current) && !self.is_add_attachment(item.id) {
                            self.add_attachment(listed, item.id, current);
                        }
                    } else if let Some(attachment) = self.worn_attachment(item.id)
                        && self
                            .locks
                            .can_detach_attachment(&attachment, None, self.worn)
                    {
                        self.remove_attachment(attachment);
                    }
                }
                RlvItemKind::Gesture => {
                    let list = if action.is_wear() {
                        &mut self.plan.add_gestures
                    } else {
                        &mut self.plan.remove_gestures
                    };
                    if !list.contains(&item.id) {
                        list.push(item.id);
                    }
                }
                RlvItemKind::FolderLink | RlvItemKind::Other => {}
            }
        }
    }

    /// Detach one attachment, if nothing forbids it
    /// (`RlvForceWear::forceDetach`, `rlvhelper.cpp:1443`).
    pub fn force_detach(&mut self, attachment: RlvWornAttachment) {
        if self
            .plan
            .remove_attachments
            .iter()
            .any(|planned| planned.root == attachment.root)
        {
            return;
        }
        if self
            .locks
            .can_detach_attachment(&attachment, None, self.worn)
        {
            self.remove_attachment(attachment);
        }
    }

    /// Detach everything on `point` that may come off.
    pub fn force_detach_point(&mut self, point: RlvAttachmentPoint) {
        for attachment in self.worn.attachments_at(point) {
            self.force_detach(attachment);
        }
    }

    /// Take off everything on `slot` that may come off
    /// (`RlvForceWear::forceRemove`, `rlvhelper.cpp:1539`).
    pub fn force_remove_slot(&mut self, slot: RlvWearableSlot) {
        for item in self.worn.wearables_on(slot) {
            if !self.plan.remove_wearables.contains(&item)
                && self.is_force_removable(slot, item, None)
            {
                self.remove_wearable(item);
            }
        }
    }

    // ------------------------------------------------------------ helpers

    /// What an item may do (`RlvAttachmentLocks::canAttach(item)`,
    /// `rlvlocks.h:426`): nothing if nothing may be attached anywhere or its
    /// folder is add-locked, else whatever its point allows — anything, for an
    /// item that names no point.
    fn can_attach_item(&self, listed: &RlvInventoryItem) -> RlvWearMask {
        if !self.locks.can_attach_anywhere()
            || self
                .locks
                .is_folder_locked(listed.parent, RlvLockKind::Add, self.worn)
        {
            return RlvWearMask::LOCKED;
        }
        let legacy = self.shared.settings().legacy_naming;
        attach_point_of_item(listed, self.shared.source(), legacy)
            .map_or(RlvWearMask::REPLACE, |point| {
                self.locks.can_attach(point, self.worn)
            })
    }

    /// What a wearable may do (`RlvWearableLocks::canWear(item)`,
    /// `rlvlocks.h:514`).
    fn can_wear_item(&self, listed: &RlvInventoryItem, slot: RlvWearableSlot) -> RlvWearMask {
        if self
            .locks
            .is_folder_locked(listed.parent, RlvLockKind::Add, self.worn)
        {
            return RlvWearMask::LOCKED;
        }
        self.locks.can_wear(slot, self.worn)
    }

    /// Whether one worn wearable may be taken off by a command
    /// (`RlvForceWear::isForceRemovable`, `rlvhelper.cpp:1479`): clothing only,
    /// not locked, not `nostrip`.
    fn is_force_removable(&self, slot: RlvWearableSlot, item: Uuid, except: Option<Uuid>) -> bool {
        !slot.is_body_part()
            && !self.locks.is_wearable_locked(slot, item, except, self.worn)
            && self.shared.source().item(item).is_none_or(|record| {
                is_item_strippable(
                    &record,
                    self.shared.source(),
                    self.shared.settings().legacy_naming,
                )
            })
    }

    /// Where `item` is worn, if it is.
    fn worn_attachment(&self, item: Uuid) -> Option<RlvWornAttachment> {
        RlvAttachmentPoint::all()
            .flat_map(|point| self.worn.attachments_at(point))
            .find(|attachment| attachment.item == Some(item))
    }

    /// Whether `item` is already planned to be worn.
    fn is_add_wearable(&self, item: Uuid) -> bool {
        self.plan
            .add_wearables
            .values()
            .flatten()
            .any(|&planned| planned == item)
    }

    /// Whether `item` is already planned to be attached.
    fn is_add_attachment(&self, item: Uuid) -> bool {
        self.plan
            .add_attachments
            .values()
            .flatten()
            .any(|&planned| planned == item)
    }

    /// Plan to attach `item` (`RlvForceWear::addAttachment`,
    /// `rlvhelper.cpp:1581`).
    fn add_attachment(&mut self, listed: &RlvInventoryItem, item: Uuid, action: RlvOutfitAction) {
        if let Some(worn) = self.worn_attachment(item) {
            self.plan
                .remove_attachments
                .retain(|planned| planned.root != worn.root);
        }
        let legacy = self.shared.settings().legacy_naming;
        let index = attach_point_of_item(listed, self.shared.source(), legacy)
            .map_or(0, RlvAttachmentPoint::index);
        match action {
            RlvOutfitAction::Add => {
                let list = self
                    .plan
                    .add_attachments
                    .entry(index | ATTACHMENT_ADD)
                    .or_default();
                if !list.contains(&item) {
                    list.push(item);
                }
            }
            RlvOutfitAction::Replace => {
                // A replace on a named point drops whatever else was going
                // there; on the default point they all go.
                if index != 0
                    && let Some(added) =
                        self.plan.add_attachments.get_mut(&(index | ATTACHMENT_ADD))
                {
                    added.clear();
                }
                let list = self.plan.add_attachments.entry(index).or_default();
                if index != 0 {
                    list.clear();
                }
                list.push(item);
            }
            RlvOutfitAction::Remove => {}
        }
    }

    /// Plan to detach `attachment` (`RlvForceWear::remAttachment`,
    /// `rlvhelper.cpp:1625`).
    fn remove_attachment(&mut self, attachment: RlvWornAttachment) {
        if let Some(item) = attachment.item {
            for list in self.plan.add_attachments.values_mut() {
                list.retain(|&planned| planned != item);
            }
            self.plan.add_attachments.retain(|_, list| !list.is_empty());
        }
        if !self
            .plan
            .remove_attachments
            .iter()
            .any(|planned| planned.root == attachment.root)
        {
            self.plan.remove_attachments.push(attachment);
        }
    }

    /// Plan to wear `item` on `slot` (`RlvForceWear::addWearable`,
    /// `rlvhelper.cpp:1653`).
    fn add_wearable(&mut self, item: Uuid, slot: RlvWearableSlot, action: RlvOutfitAction) {
        let worn = self.worn.wearables_on(slot).contains(&item);
        if action == RlvOutfitAction::Replace && !worn {
            self.force_remove_slot(slot);
        }
        if worn {
            self.plan
                .remove_wearables
                .retain(|&planned| planned != item);
        }
        let list = self.plan.add_wearables.entry(slot.code()).or_default();
        match action {
            RlvOutfitAction::Add => {
                if !list.contains(&item) {
                    list.push(item);
                }
            }
            RlvOutfitAction::Replace => {
                list.clear();
                list.push(item);
            }
            RlvOutfitAction::Remove => {}
        }
    }

    /// Plan to take off `item` (`RlvForceWear::remWearable`,
    /// `rlvhelper.cpp:1683`).
    fn remove_wearable(&mut self, item: Uuid) {
        for list in self.plan.add_wearables.values_mut() {
            list.retain(|&planned| planned != item);
        }
        self.plan.add_wearables.retain(|_, list| !list.is_empty());
        if !self.plan.remove_wearables.contains(&item) {
            self.plan.remove_wearables.push(item);
        }
    }
}

/// Plan one of the outfit commands — a force-wear, `@detach` / `@remattach`,
/// `@remoutfit` or `@detachme` — from `issuer` into `plan`, against the locks
/// in force now; `None` for any other action, which is not the outfit's.
///
/// [`RlvOutcome::SuccessDelayed`] means an `@attachthis`-style command named
/// the issuing object, which is not on the avatar yet: the reference waits up
/// to [`ISSUER_WAIT_SECONDS`] for it to attach and runs the command then
/// (`RlvCommandOptionGetPathCallback`), and so should the consumer — run it
/// again once the object is worn.
pub fn plan_outfit_action<S: RlvInventorySource + ?Sized>(
    action: &RlvForceAction,
    issuer: Uuid,
    locks: &RlvLocks,
    worn: &RlvWornInventory<'_, S>,
    plan: &mut RlvOutfitPlan,
) -> Option<RlvOutcome> {
    let shared = worn.shared();
    let mut planner = RlvOutfitPlanner::new(locks, worn, shared, plan);
    let outcome = match action {
        RlvForceAction::Wear(wear) => match wear.context {
            RlvWearContext::Folder => match RlvGenericOption::resolve(&wear.path, &shared) {
                RlvGenericOption::Folder(folder) => {
                    planner.force_folder(folder, wear.action, wear.subtree);
                    RlvOutcome::Success
                }
                _ => RlvOutcome::FailedOption,
            },
            RlvWearContext::Object(target) => {
                if target == RlvPathTarget::Issuer && worn.outfit().attachment(issuer).is_none() {
                    return Some(RlvOutcome::SuccessDelayed);
                }
                for folder in shared.folders_of_items(&worn.items_of(target, issuer)) {
                    planner.force_folder(folder, wear.action, wear.subtree);
                }
                RlvOutcome::Success
            }
        },
        RlvForceAction::Detach(option) => match RlvGenericOption::resolve(option, &shared) {
            RlvGenericOption::Folder(folder) => {
                planner.force_folder(folder, RlvOutfitAction::Remove, false);
                RlvOutcome::Success
            }
            RlvGenericOption::Point(point) => {
                planner.force_detach_point(point);
                RlvOutcome::Success
            }
            RlvGenericOption::Empty => {
                for point in RlvAttachmentPoint::all() {
                    planner.force_detach_point(point);
                }
                RlvOutcome::Success
            }
            RlvGenericOption::Group(group) => {
                for point in RlvAttachmentPoint::all().filter(|point| point.group() == group) {
                    planner.force_detach_point(point);
                }
                RlvOutcome::Success
            }
            RlvGenericOption::Id(id) => {
                if let Some(attachment) = worn.outfit().attachment(id) {
                    planner.force_detach(attachment.clone());
                }
                RlvOutcome::Success
            }
            RlvGenericOption::Slot(_) | RlvGenericOption::Other => RlvOutcome::FailedOption,
        },
        RlvForceAction::RemoveOutfit(option) => match RlvGenericOption::resolve(option, &shared) {
            RlvGenericOption::Folder(folder) => {
                planner.force_folder(folder, RlvOutfitAction::Remove, false);
                RlvOutcome::Success
            }
            RlvGenericOption::Slot(slot) => {
                planner.force_remove_slot(slot);
                RlvOutcome::Success
            }
            RlvGenericOption::Empty => {
                for slot in RlvWearableSlot::all() {
                    planner.force_remove_slot(slot);
                }
                RlvOutcome::Success
            }
            _ => RlvOutcome::FailedOption,
        },
        RlvForceAction::DetachMe => {
            if let Some(attachment) = worn.outfit().attachment(issuer) {
                plan.detach_unchecked(attachment.clone());
            }
            RlvOutcome::Success
        }
        _ => return None,
    };
    Some(outcome)
}

/// Whether `mask` lets `action` happen.
const fn allows(mask: RlvWearMask, action: RlvOutfitAction) -> bool {
    match action {
        RlvOutfitAction::Replace => mask.replace,
        RlvOutfitAction::Add => mask.add,
        RlvOutfitAction::Remove => false,
    }
}

#[cfg(test)]
mod tests;
