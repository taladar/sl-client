//! **Detach All** and the per-point **Detach** entries of the own avatar's pie
//! and the Avatar ▸ Take Off menu: the reference's `Self.RemoveAllAttachments`
//! and `Attachment.DetachFromPoint`.
//!
//! Both take off whatever objects are on the avatar, whoever put them there: a
//! HUD, and a **temporary** attachment, which has no inventory item, as much
//! as one worn from inventory. So they work on the objects, not on the worn
//! inventory items ([`WornRoots`]), and an RLV lock is asked per object
//! ([`RlvGate::attachments_held_on`]): what it holds stays on, the rest comes
//! off, in one `ObjectDetach`.
//!
//! An entry is enabled while something on its point — on any point, for Detach
//! All — can come off (`Attachment.PointFilled`,
//! `Self.EnableRemoveAllAttachments`). A point's entry uses one string for its
//! action and for that condition ([`DETACH_POINTS`]).
//!
//! The Current Outfit Folder's links are left to
//! [`crate::inventory_actions`], which drops one once its object is gone.

use std::collections::HashSet;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use sl_client_bevy::{Command, InventoryKey, ScopedObjectId, SlCommand, SlIdentity, Uuid};

use crate::world_api::rlv::RlvSession;
use crate::world_api::rlv_gate::RlvGate;
use crate::world_api::rlv_inventory::RlvInventoryMirror;
use crate::world_api::{AvatarState, ObjectState};

/// The Detach All entry's action, and the condition that something can come
/// off.
pub const DETACH_ALL: &str = "detach-all";

/// The action of each attachment point's Detach entry, which is also the
/// condition that something on the point can come off: the points of
/// `avatar_lad.xml`, `1` to `55`, in id order.
pub const DETACH_POINTS: [&str; 55] = [
    "detach-point-1",
    "detach-point-2",
    "detach-point-3",
    "detach-point-4",
    "detach-point-5",
    "detach-point-6",
    "detach-point-7",
    "detach-point-8",
    "detach-point-9",
    "detach-point-10",
    "detach-point-11",
    "detach-point-12",
    "detach-point-13",
    "detach-point-14",
    "detach-point-15",
    "detach-point-16",
    "detach-point-17",
    "detach-point-18",
    "detach-point-19",
    "detach-point-20",
    "detach-point-21",
    "detach-point-22",
    "detach-point-23",
    "detach-point-24",
    "detach-point-25",
    "detach-point-26",
    "detach-point-27",
    "detach-point-28",
    "detach-point-29",
    "detach-point-30",
    "detach-point-31",
    "detach-point-32",
    "detach-point-33",
    "detach-point-34",
    "detach-point-35",
    "detach-point-36",
    "detach-point-37",
    "detach-point-38",
    "detach-point-39",
    "detach-point-40",
    "detach-point-41",
    "detach-point-42",
    "detach-point-43",
    "detach-point-44",
    "detach-point-45",
    "detach-point-46",
    "detach-point-47",
    "detach-point-48",
    "detach-point-49",
    "detach-point-50",
    "detach-point-51",
    "detach-point-52",
    "detach-point-53",
    "detach-point-54",
    "detach-point-55",
];

/// Take attachments off the own avatar.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetachAttachments {
    /// Everything it wears.
    All,
    /// Everything on one attachment point, by its wire id.
    Point(u8),
}

impl DetachAttachments {
    /// The request a menu `action` stands for: [`DETACH_ALL`] or one of
    /// [`DETACH_POINTS`]. `None` for any other action.
    #[must_use]
    pub fn of_action(action: &str) -> Option<Self> {
        if action == DETACH_ALL {
            return Some(Self::All);
        }
        let point = action.strip_prefix("detach-point-")?.parse().ok()?;
        Some(Self::Point(point))
    }

    /// Whether the request covers what is on `point`.
    const fn covers(self, point: u8) -> bool {
        match self {
            Self::All => true,
            Self::Point(wanted) => wanted == point,
        }
    }
}

/// One attachment on the own avatar, by its root object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WornRoot {
    /// The root object, as the simulator is told of it.
    pub(crate) scoped: ScopedObjectId,
    /// The root object's grid-wide id, as RLV names it.
    pub(crate) root: Uuid,
    /// The avatar object it hangs off.
    pub(crate) avatar: ScopedObjectId,
    /// The attachment point it is on.
    pub(crate) point: u8,
    /// The inventory item it was worn from; `None` for a temporary attachment.
    pub(crate) item: Option<InventoryKey>,
}

/// Every attachment on the own avatar as the scene shows it, and which of them
/// an RLV lock holds on. Rebuilt from the scene each frame by
/// `track_worn_roots`, and written only when it changed.
#[derive(Resource, Debug, Default)]
pub struct WornRoots {
    /// The attachments, by local id.
    roots: Vec<WornRoot>,
    /// The root objects that may not come off.
    held: HashSet<Uuid>,
}

impl WornRoots {
    /// The attachments worn.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &WornRoot> {
        self.roots.iter()
    }

    /// The menu conditions that hold: [`DETACH_ALL`] while anything can come
    /// off, and the entry of [`DETACH_POINTS`] of each point where something
    /// can.
    #[must_use]
    pub fn conditions(&self) -> Vec<&'static str> {
        let free: HashSet<u8> = self
            .roots
            .iter()
            .filter(|worn| !self.held.contains(&worn.root))
            .map(|worn| worn.point)
            .collect();
        if free.is_empty() {
            return Vec::new();
        }
        let points = (1_u8..)
            .zip(DETACH_POINTS)
            .filter(|(point, _action)| free.contains(point))
            .map(|(_point, action)| action);
        core::iter::once(DETACH_ALL).chain(points).collect()
    }

    /// The objects `request` takes off, those in `held` left on.
    fn to_detach(&self, request: DetachAttachments, held: &HashSet<Uuid>) -> Vec<ScopedObjectId> {
        self.roots
            .iter()
            .filter(|worn| request.covers(worn.point) && !held.contains(&worn.root))
            .map(|worn| worn.scoped)
            .collect()
    }
}

/// What says which attachments are the own avatar's, bundled as one system
/// parameter.
#[derive(SystemParam)]
pub(crate) struct WornRootSources<'w> {
    /// The scene's objects.
    objects: Res<'w, ObjectState>,
    /// The avatars, which say whose avatar an attachment hangs off.
    avatars: Res<'w, AvatarState>,
    /// Our own agent.
    identity: Res<'w, SlIdentity>,
    /// The RLV session, whose change may move a lock.
    session: Option<Res<'w, RlvSession>>,
    /// The inventory RLV reads, whose change may move a folder's lock.
    inventory: Option<Res<'w, RlvInventoryMirror>>,
}

impl WornRootSources<'_> {
    /// The attachments on the own avatar, by local id.
    fn roots(&self) -> Vec<WornRoot> {
        let Some(agent) = self.identity.agent_id else {
            return Vec::new();
        };
        let mut roots: Vec<WornRoot> = self
            .objects
            .attachments_worn_by(&self.avatars, agent)
            .filter_map(|(scoped, tracked)| {
                let root = tracked.full_key.uuid();
                Some(WornRoot {
                    scoped,
                    root,
                    avatar: tracked.parent,
                    point: tracked.attachment_point?,
                    item: tracked
                        .attachment_item
                        .filter(|&item| item != root)
                        .map(InventoryKey::from),
                })
            })
            .collect();
        roots.sort_unstable_by_key(|worn| (worn.scoped.id().0, worn.root));
        roots
    }

    /// Whether anything a lock is read from changed.
    fn locks_changed(&self) -> bool {
        self.session.as_ref().is_some_and(DetectChanges::is_changed)
            || self
                .inventory
                .as_ref()
                .is_some_and(DetectChanges::is_changed)
    }
}

/// Rebuild [`WornRoots`] from the scene. The locks are read again only when
/// the attachments, the RLV session or its inventory changed.
pub(crate) fn track_worn_roots(
    sources: WornRootSources,
    rlv: RlvGate,
    mut worn: ResMut<WornRoots>,
) {
    let roots = sources.roots();
    let moved = worn.roots != roots;
    if moved {
        worn.roots = roots;
    }
    if moved || sources.locks_changed() {
        let held = rlv.attachments_held_on();
        if worn.held != held {
            worn.held = held;
        }
    }
}

/// Take off what each request names, but for what RLV holds on.
fn detach_attachments(
    mut requests: MessageReader<DetachAttachments>,
    worn: Res<WornRoots>,
    rlv: RlvGate,
    mut commands: MessageWriter<SlCommand>,
) {
    for &request in requests.read() {
        let local_ids = worn.to_detach(request, &rlv.attachments_held_on());
        if local_ids.is_empty() {
            continue;
        }
        info!("detaching {} attachment(s): {request:?}", local_ids.len());
        commands.write(SlCommand(Command::DetachObjects { local_ids }));
    }
}

/// The plugin for Detach All and the per-point Detach entries.
#[derive(Debug, Default, Clone, Copy)]
pub struct DetachAttachmentsPlugin;

impl Plugin for DetachAttachmentsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WornRoots>()
            .add_message::<DetachAttachments>()
            .add_message::<SlCommand>()
            .add_systems(Update, (track_worn_roots, detach_attachments).chain());
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{DETACH_ALL, DETACH_POINTS, DetachAttachments, WornRoot, WornRoots};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{CircuitId, InventoryKey, RegionLocalObjectId, ScopedObjectId, Uuid};

    /// The object with local id `local`.
    const fn scoped(local: u32) -> ScopedObjectId {
        ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId(local))
    }

    /// The attachment `local` on `point`, from inventory unless `temporary`.
    fn worn(local: u32, point: u8, temporary: bool) -> WornRoot {
        WornRoot {
            scoped: scoped(local),
            root: Uuid::from_u128(u128::from(local)),
            avatar: scoped(1),
            point,
            item: (!temporary).then(|| InventoryKey::from(Uuid::from_u128(0x17E))),
        }
    }

    /// Two attachments on the skull, one of them temporary, and a HUD.
    fn dressed(held: &[u32]) -> WornRoots {
        WornRoots {
            roots: vec![worn(10, 2, false), worn(11, 2, true), worn(12, 31, false)],
            held: held
                .iter()
                .map(|&local| Uuid::from_u128(u128::from(local)))
                .collect(),
        }
    }

    /// Every action is read back as the point it is listed at.
    #[test]
    fn the_actions_name_their_points() {
        for (point, action) in (1_u8..).zip(DETACH_POINTS) {
            assert_eq!(
                DetachAttachments::of_action(action),
                Some(DetachAttachments::Point(point))
            );
        }
        assert_eq!(
            DetachAttachments::of_action(DETACH_ALL),
            Some(DetachAttachments::All)
        );
        assert_eq!(DetachAttachments::of_action("detach"), None);
        assert_eq!(DetachAttachments::of_action("attach-point-2"), None);
    }

    /// An entry is enabled only while something on its point can come off.
    #[test]
    fn the_conditions_are_the_points_something_can_come_off() {
        assert_eq!(WornRoots::default().conditions(), Vec::<&str>::new());
        assert_eq!(
            dressed(&[]).conditions(),
            vec![DETACH_ALL, "detach-point-2", "detach-point-31"]
        );
        // One of the skull's two is held: the other still comes off.
        assert_eq!(
            dressed(&[10]).conditions(),
            vec![DETACH_ALL, "detach-point-2", "detach-point-31"]
        );
        assert_eq!(
            dressed(&[10, 11]).conditions(),
            vec![DETACH_ALL, "detach-point-31"]
        );
        assert_eq!(dressed(&[10, 11, 12]).conditions(), Vec::<&str>::new());
    }

    /// Detach All takes everything, temporary attachments and HUDs too, a
    /// point everything on it, and both leave what is held.
    #[test]
    fn a_request_takes_what_it_covers_and_is_not_held() {
        let all = DetachAttachments::All;
        let skull = DetachAttachments::Point(2);
        let free = HashSet::new();
        let worn = dressed(&[]);
        assert_eq!(
            worn.to_detach(all, &free),
            vec![scoped(10), scoped(11), scoped(12)]
        );
        assert_eq!(worn.to_detach(skull, &free), vec![scoped(10), scoped(11)]);
        let held = HashSet::from([Uuid::from_u128(11)]);
        assert_eq!(worn.to_detach(all, &held), vec![scoped(10), scoped(12)]);
        assert_eq!(worn.to_detach(skull, &held), vec![scoped(10)]);
        assert_eq!(
            worn.to_detach(DetachAttachments::Point(3), &free),
            Vec::new()
        );
    }
}
