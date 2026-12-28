//! The in-world **object** context / pie menu (`viewer-object-context-menu`):
//! the entry tree offered when a world object is the pick target, and the
//! dispatch of each entry.
//!
//! This is the *entries*, not the widget — the radial widget is
//! [`crate::pie_menu`], and this module declares the [`PieMenuDef`] tree plus
//! the systems that open and act on it, exactly as [`crate::avatar_menu`] does
//! for the avatar targets. The tree reproduces the reference viewer's
//! `menu_pie_object.xml` (shared by every skin — Vintage overrides none) at the
//! reference compass positions: reference slice order maps East → NorthEast → …
//! → SouthEast, the same slot convention the avatar pies established.
//!
//! # What is wired, and what is a disabled placeholder
//!
//! Most of the reference's object actions belong to features this viewer does
//! not have yet (the script and pathfinding tools).
//! Those sit **in their reference
//! compass positions but disabled**, gated on the never-supplied
//! [`UNIMPLEMENTED`] sentinel, so the menu's shape (the muscle memory) is laid
//! down now and each slice lights up when its feature lands — one `when` edit,
//! address unchanged. Wired for real:
//!
//! - **Create** → the Build Tools floater on the Create tool
//!   ([`crate::edit_tool::open_build_tools_with`]), the reference's
//!   `Object.Build`: the next click in the world rezzes rather than
//!   manipulates.
//! - **Edit** → the same floater on the **move** manipulator, with the picked
//!   object selected (the reference's `Object.Edit`).
//! - **Touch** → [`Command::TouchObject`] on the picked prim, carrying the
//!   [`sl_client_bevy::SurfaceInfo`] of the right-click's own ray hit (what a script reads back
//!   through `llDetectedTouch*`), enabled only for an object whose linkset
//!   handles touch ([`TARGET_TOUCHABLE`], the reference's `Object.EnableTouch`
//!   without its click-action refinements).
//! - **Sit Here / Stand Up** → [`Command::Sit`] on the picked prim (offset =
//!   the reference's `calcFocusOffset` in region axes, [`crate::sit_offset`],
//!   so a no-sit-target seat lands where the reference puts it) /
//!   [`Command::Stand`]. Declared as the reference declares them: an
//!   **autohide chain** sharing one compass position
//!   ([`PieContent::Chain`]), showing whichever applies to the current seated
//!   state.
//! - **Take**, **Take Copy** (both places the reference offers it), **Delete**,
//!   **Return** → [`Command::DerezObjects`] on the linkset root with the
//!   matching [`DeRezDestination`] (Objects folder / Objects folder copy /
//!   Trash / return-to-owner). The enable gates are deliberately simpler than
//!   the reference's full predicates: you-owner for take / delete / return,
//!   the copy permission bit for take-copy (see the condition constants).
//! - **Mute** → a guarded [`crate::intents::RequestBlock`] for the object (id +
//!   name). The name is not in
//!   the object update stream, so opening the menu fires a
//!   [`Command::RequestObjectPropertiesFamily`] and the reply's name is held on
//!   the open target; a mute picked before the reply lands mutes by id with an
//!   empty name.
//! - **Derender ▸ Blacklist / Temporary** → a guarded
//!   [`crate::derender::RequestDerender`] for the picked **linkset root**:
//!   nothing goes on the wire, this viewer simply stops mirroring the object
//!   (permanently, through the per-avatar blacklist, or for the session). The
//!   object's name rides the same properties-family reply the Mute slice waits
//!   for.
//!
//! - **Wear**, **Attach ▸** and **Attach HUD ▸** → [`Command::AttachObject`]
//!   on the linkset root at its own rotation, as the reference's
//!   `LLSelectMgr::sendAttach` sends it: Wear names no point and replaces what
//!   the object's own point holds, a point picked from the sub-pies is added
//!   beside it. The sub-pies hold every attachment point at the slot the
//!   reference's `avatar_lad.xml` groups give it. All are enabled on
//!   [`TARGET_WEARABLE`], the reference's `Object.EnableWear`, and none marks a
//!   point already in use, as the reference's do not.
//! - **Buy** → [`sl_viewer_edit::buy_object::OpenBuyObject`] for the linkset
//!   root, which opens the Buy or Buy Contents floater. As in the reference
//!   it sits at two addresses: the west slot's autohide chain with the
//!   `Take >` sub-pie ([`PieContent::ChainThenSubPie`]), showing while the
//!   object is for sale, and the More pie's south-east slice. Whether it is
//!   for sale ([`TARGET_FOR_SALE`]) is only in the properties-family reply, so
//!   the west slot reads `Take >` until that reply lands and `Buy` after it,
//!   which is what the reference's pie shows too: it re-evaluates its chains
//!   every frame it draws.
//!
//! # Where we depart from the reference, on purpose
//!
//! - **Take's multi-selection slices are placeholders.** The reference take
//!   sub-pie switches its slices on single vs multi selection; there is no
//!   multi-object selection yet (`viewer-object-selection-core`), so the
//!   single-selection pair (Take Copy / Take) is wired and the multi-selection
//!   four are `UNIMPLEMENTED` placeholders at their reference positions. The
//!   reference's two separator slots stay empty.
//! - **The attach sub-pies are declared, not built.** The reference fills
//!   `Attach HUD >` and the body groups of `Attach >` when its avatar loads,
//!   from `avatar_lad.xml`; that table is fixed, so the same slices sit here
//!   in the same places, pinned by the address table like every other.
//! - **Wear does not walk to the object first.** The reference starts its
//!   autopilot towards the object and attaches when it arrives, or fails to;
//!   this viewer has no client autopilot yet
//!   ([[viewer-autopilot-click-to-walk]]), so it attaches where it stands.
//! - **Worn attachments do not open this pie.** The reference gives worn
//!   objects their own pies (`menu_pie_attachment_*`), and so do we: a pick
//!   whose [`crate::world_api::ObjectPickSummary`] says `attachment` is routed by the shared
//!   resolver to [`crate::attachment_menu`] instead.
//! - **The muted-particle-source pie is deferred.** Its one slice (mute the
//!   particle owner) needs particle picking, which this renderer does not do
//!   yet; declaring the pie now would be dead data with no open path.
//!
//! # How a pick reaches here
//!
//! [`crate::avatar_menu`]'s right-click resolver owns the gesture (click vs
//! camera free-look drag) and the occlusion order (UI, then HUD, then world).
//! The world resolution is the GPU ID-buffer pick ([`crate::gpu_pick`]):
//! its depth test arbitrates avatar vs object nearest-wins in the pick view
//! itself, so an object standing in front of an avatar gets the object pie
//! and vice versa. An object-face hit is then **surface-refined** here
//! ([`crate::objects::ObjectPicker::pick_entity`], a single-entity ray test against exactly
//! the face the ID buffer named), walked up to its [`crate::world_api::SceneObject`], and
//! resolved through [`ObjectState::pick_summary`] to the picked prim +
//! linkset root.
//!
//! Reference (Firestorm, read-only): `menu_pie_object.xml` (the compass
//! positions), `lltoolpie.cpp` (the pick), `llviewermenu.cpp` (the handlers).

use bevy::prelude::*;
use sl_client_bevy::{
    AttachmentMode, AttachmentPoint, Command, DeRezDestination, FolderType, MuteType, Rotation,
    SlAgentParcel, SlCommand, SlEvent, SlIdentity, SlSessionEvent, TransactionId, Uuid, Vector,
    pcode,
};
use sl_viewer_inventory::inventory_actions::attach_point_of;

use crate::avatar_menu::{SELF_SITTING, SELF_STANDING};
use crate::derender::RequestDerender;
use crate::edit_tool::BuildToolsSurfaces;
use crate::intents::RequestBlock;
use crate::inventory::InventoryModel;
use crate::menu::UNIMPLEMENTED;
use crate::objects::ObjectRayHit;
use crate::pie_menu::{
    Compass, OpenPieMenu, PieAction, PieConditions, PieContent, PieEntry, PieMenu, PieMenuDef,
    PiePlacement,
};
use crate::rlv_pie::PieVerdicts;
use crate::ui_element::UiAction;
use crate::world_api::DerenderKind;
use crate::world_api::EditTool;
pub use crate::world_api::FLAGS_HANDLE_TOUCH;
use crate::world_api::ObjectState;
use crate::world_api::SelfGroundSit;
use crate::world_api::rlv_gate::RlvGate;
use crate::world_api::{
    AvatarState, FLAGS_AFFECTS_NAVMESH, FLAGS_OBJECT_COPY, FLAGS_OBJECT_MOVE,
    FLAGS_OBJECT_YOU_OWNER,
};

/// The `element` the object pie attributes its [`UiAction`]s to.
pub const OBJECT_MENU_ELEMENT: &str = "object-menu";

// ---------------------------------------------------------------------------
// The condition vocabulary (see `crate::avatar_menu` for the shared names:
// `UNIMPLEMENTED`, `SELF_SITTING`, `SELF_STANDING`). Every name is a
// compile-time constant; the set that *holds* is built at open time from the
// picked object's flags and the seated state.
// ---------------------------------------------------------------------------

/// Holds when the picked object's linkset **handles touch**
/// ([`FLAGS_HANDLE_TOUCH`]) — enables Touch, the reference's
/// `Object.EnableTouch` (without its click-action refinements).
pub const TARGET_TOUCHABLE: &str = "target-touchable";

/// Holds when the agent **owns** the picked object (`FLAGS_OBJECT_YOU_OWNER`)
/// — enables Take, and with RLV's leave ([`TARGET_DELETABLE`]) Delete and
/// Return. Deliberately narrower than the
/// reference's predicates (which also admit gods, group roles, and
/// objects-on-your-land for return); those refinements come with the features
/// that need them.
pub const TARGET_OWNED: &str = "target-owned";

/// Holds when the agent may **copy** the picked object
/// (`FLAGS_OBJECT_COPY`) — enables Take Copy, the reference's
/// `Tools.EnableTakeCopy`.
pub const TARGET_COPYABLE: &str = "target-copyable";

/// Holds when the picked object may be **bought** — the reference's
/// `Object.EnableBuy` ([`sl_viewer_edit::buy_object::for_sale`]). Its sale is
/// only in the properties-family reply to the right-click, so it is added to
/// the open pie when that reply lands, and `Buy` takes the west slot from
/// `Take >` then, as the reference's pie re-evaluates its chain every frame.
pub const TARGET_FOR_SALE: &str = "target-for-sale";

/// Holds when the picked object may be **paid** — a script in the prim or its
/// root takes money ([`FLAGS_TAKES_MONEY`](crate::world_api::FLAGS_TAKES_MONEY))
/// and RLV's `@buy` does not forbid it: the reference's `EnablePayObject`.
pub const TARGET_TAKES_MONEY: &str = "target-takes-money";

/// Holds when the agent may **wear** the picked object — the reference's
/// `Object.EnableWear` ([`wearable`]). Enables Wear and every point of the
/// Attach and Attach HUD sub-pies.
pub const TARGET_WEARABLE: &str = "target-wearable";

/// Holds unless an RLV restriction forbids **editing** the picked object
/// (`@edit`, `@editobj`, `@editworld`, `@editattach`; the reference's
/// `enable_object_edit`) — enables Edit, which otherwise opens on anything.
pub const TARGET_EDITABLE: &str = "target-editable";

/// Holds unless an RLV restriction forbids **building** at all (`@edit` and
/// `@rez` together; `LLToolMgr::canEdit`) — enables Create.
pub const SELF_CAN_BUILD: &str = "self-can-build";

/// Holds when the agent owns the picked object ([`TARGET_OWNED`]) and no RLV
/// restriction keeps it in the world (`rlvCanDeleteOrReturn`) — enables
/// Delete and Return.
pub const TARGET_DELETABLE: &str = "target-deletable";

/// Holds when the picked object is part of an **animated object** (animesh),
/// whose control avatar is a skeleton to reset — enables Reset ▸ Skeleton,
/// the reference's `Avatar.EnableResetSkeleton` (the selection's object has
/// an avatar).
pub const TARGET_ANIMATED: &str = "target-animated";

/// What [`wearable`] decides from: the picked object's root and the avatar
/// that would wear it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WearFacts {
    /// The root's object class byte; only a prim ([`pcode::PRIMITIVE`]) is worn.
    pub pcode: u8,
    /// The root's own `PrimFlags` bits.
    pub root_flags: u32,
    /// Whether the object is worn already.
    pub attachment: bool,
    /// Whether an avatar, this agent's own or another, sits on the object.
    pub ridden: bool,
    /// How many objects the agent wears now.
    pub worn: usize,
    /// How many it may wear ([`AttachmentLimit::limit`]).
    pub limit: usize,
}

/// Whether an object described by `facts` may be worn: the reference's
/// `object_is_wearable` and the `object_selected_and_point_valid` it calls.
/// One root prim, owned by the agent and movable by it, not part of the
/// navmesh (`flagObjectPermanent`), not worn already, with no avatar sitting
/// on it, and one more attachment within the limit. Its RLVa refinements come
/// with the RLV attachment locks.
#[must_use]
pub const fn wearable(facts: WearFacts) -> bool {
    let flags = facts.root_flags;
    facts.pcode == pcode::PRIMITIVE
        && flags & FLAGS_OBJECT_YOU_OWNER != 0
        && flags & FLAGS_OBJECT_MOVE != 0
        && flags & FLAGS_AFFECTS_NAVMESH == 0
        && !facts.attachment
        && !facts.ridden
        && facts.worn < facts.limit
}

/// The reference's attachment limit where neither the login nor the region
/// says one (`MAX_AGENT_ATTACHMENTS`, `llagentbenefits.cpp`).
const DEFAULT_ATTACHMENT_LIMIT: i32 = 38;

/// How many objects the agent may wear: the account's from its login benefits
/// package (Second Life), else the agent region's `MaxAgentAttachments`
/// (OpenSim), else 38 — Firestorm's `LLAgentBenefits::getAttachmentLimit`.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AttachmentLimit {
    /// The account's `attachment_limit`, when the login sent a benefits
    /// package.
    account: Option<i32>,
    /// The agent region's `MaxAgentAttachments`, when its simulator features
    /// carry one.
    region: Option<i32>,
}

impl AttachmentLimit {
    /// The limit in force: the account's, else the region's, else 38.
    #[must_use]
    pub fn limit(&self) -> usize {
        let limit = self
            .account
            .or(self.region)
            .unwrap_or(DEFAULT_ATTACHMENT_LIMIT);
        usize::try_from(limit).unwrap_or(0)
    }
}

/// Follow the login's benefits package and the agent region's simulator
/// features into [`AttachmentLimit`].
fn ingest_attachment_limit(mut events: MessageReader<SlEvent>, mut limit: ResMut<AttachmentLimit>) {
    for event in events.read() {
        let mut next = *limit;
        match &event.0 {
            SlSessionEvent::Account(account) => {
                next.account = account
                    .benefits
                    .as_ref()
                    .map(|benefits| benefits.attachment_limit);
            }
            SlSessionEvent::SimulatorFeatures(features) => {
                next.region = features.max_agent_attachments;
            }
            _other => {}
        }
        if next != *limit {
            *limit = next;
        }
    }
}

// ---------------------------------------------------------------------------
// The take sub-pie (the reference's "Take Submenu", chained after Buy at the
// root's west slot).
// Reference slots: Copies-Separately, two separators, Take Copy, Take, then
// the three multi-selection combined/separate slices.
// ---------------------------------------------------------------------------

/// The "Take >" sub-pie (root west slot).
static TAKE_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-take",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-copies-separately",
                action: "take-copies-separately",
                when: Some(UNIMPLEMENTED),
            }),
        },
        // North-east and north are the reference's two separator slots: empty.
        PieEntry {
            at: Compass::NorthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-take-copy",
                action: "take-copy",
                when: Some(TARGET_COPYABLE),
            }),
        },
        PieEntry {
            at: Compass::West,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-take",
                action: "take",
                when: Some(TARGET_OWNED),
            }),
        },
        PieEntry {
            at: Compass::SouthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-take-combined",
                action: "take-combined",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::South,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-copy-combined",
                action: "take-copy-combined",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::SouthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-take-separately",
                action: "take-separately",
                when: Some(UNIMPLEMENTED),
            }),
        },
    ],
};

// ---------------------------------------------------------------------------
// The attach sub-pies. The reference builds them when its own avatar loads
// (`LLVOAvatarSelf::buildMenus`) from `avatar_lad.xml`'s attachment points,
// which never change: each body point's `group` names the "Attach >" slot its
// sub-pie sits at (0, the Bento "Ext. Skeleton >" tree, is declared in
// `menu_pie_object.xml` itself; 4 is a separator), and within a group the
// points are added in `pie_slice` order, so a point's `pie_slice` is its slot.
// The HUD points (group 9) are added in id order. So they are declared here,
// and each slice's action names the point's wire id (`attach-point-<id>`).
// ---------------------------------------------------------------------------

/// One attachment point's slice: attach the object there, beside whatever the
/// point holds already, enabled as the reference's `Object.EnableWear`. The key
/// comes first, where the viewer's i18n key check reads it (`attach_point(`).
const fn attach_point(label_key: &'static str, at: Compass, action: &'static str) -> PieEntry {
    PieEntry {
        at,
        content: PieContent::Action(PieAction {
            label_key,
            action,
            when: Some(TARGET_WEARABLE),
        }),
    }
}

/// The "Attach HUD >" sub-pie: the eight HUD points, in id order.
static ATTACH_HUD_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-attach-hud",
    entries: &[
        attach_point("pie-object-center-2", Compass::East, "attach-point-31"),
        attach_point(
            "pie-object-top-right",
            Compass::NorthEast,
            "attach-point-32",
        ),
        attach_point("pie-object-top", Compass::North, "attach-point-33"),
        attach_point("pie-object-top-left", Compass::NorthWest, "attach-point-34"),
        attach_point("pie-object-center", Compass::West, "attach-point-35"),
        attach_point(
            "pie-object-bottom-left",
            Compass::SouthWest,
            "attach-point-36",
        ),
        attach_point("pie-object-bottom", Compass::South, "attach-point-37"),
        attach_point(
            "pie-object-bottom-right",
            Compass::SouthEast,
            "attach-point-38",
        ),
    ],
};

/// The deeper "More >" of the Bento attach tree.
static ATTACH_SKELETON_MORE_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-more",
    entries: &[
        attach_point("pie-object-alt-r-ear", Compass::East, "attach-point-49"),
        attach_point(
            "pie-object-alt-r-eye",
            Compass::NorthEast,
            "attach-point-51",
        ),
        attach_point("pie-object-tongue", Compass::North, "attach-point-52"),
        attach_point(
            "pie-object-alt-l-eye",
            Compass::NorthWest,
            "attach-point-50",
        ),
        attach_point("pie-object-alt-l-ear", Compass::West, "attach-point-48"),
        attach_point(
            "pie-object-l-ring-finger",
            Compass::SouthWest,
            "attach-point-41",
        ),
        attach_point("pie-object-jaw", Compass::South, "attach-point-47"),
        attach_point(
            "pie-object-r-ring-finger",
            Compass::SouthEast,
            "attach-point-42",
        ),
    ],
};

/// The "Ext. Skeleton >" (Bento attach points) sub-pie of "Attach >".
static ATTACH_SKELETON_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-ext-skeleton",
    entries: &[
        attach_point("pie-object-right-wing", Compass::East, "attach-point-46"),
        attach_point("pie-object-groin", Compass::NorthEast, "attach-point-53"),
        attach_point("pie-object-tail-base", Compass::North, "attach-point-43"),
        attach_point("pie-object-tail-tip", Compass::NorthWest, "attach-point-44"),
        attach_point("pie-object-left-wing", Compass::West, "attach-point-45"),
        attach_point(
            "pie-object-l-hind-foot",
            Compass::SouthWest,
            "attach-point-54",
        ),
        PieEntry {
            at: Compass::South,
            content: PieContent::SubPie(&ATTACH_SKELETON_MORE_PIE),
        },
        attach_point(
            "pie-object-r-hind-foot",
            Compass::SouthEast,
            "attach-point-55",
        ),
    ],
};

/// The "Right Arm >" sub-pie (group 1).
static ATTACH_RIGHT_ARM_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-right-arm",
    entries: &[
        attach_point("pie-object-right-shoulder", Compass::East, "attach-point-4"),
        attach_point(
            "pie-object-r-upper-arm",
            Compass::NorthEast,
            "attach-point-18",
        ),
        attach_point("pie-object-r-forearm", Compass::North, "attach-point-19"),
        attach_point(
            "pie-object-right-hand",
            Compass::NorthWest,
            "attach-point-6",
        ),
    ],
};

/// The "Head >" sub-pie (group 2).
static ATTACH_HEAD_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-head",
    entries: &[
        attach_point("pie-object-right-ear", Compass::East, "attach-point-14"),
        attach_point(
            "pie-object-right-eyeball",
            Compass::NorthEast,
            "attach-point-16",
        ),
        attach_point("pie-object-skull", Compass::North, "attach-point-2"),
        attach_point(
            "pie-object-left-eyeball",
            Compass::NorthWest,
            "attach-point-15",
        ),
        attach_point("pie-object-left-ear", Compass::West, "attach-point-13"),
        attach_point("pie-object-nose", Compass::SouthWest, "attach-point-17"),
        attach_point("pie-object-mouth", Compass::South, "attach-point-11"),
        attach_point("pie-object-chin", Compass::SouthEast, "attach-point-12"),
    ],
};

/// The "Left Arm >" sub-pie (group 3).
static ATTACH_LEFT_ARM_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-left-arm",
    entries: &[
        attach_point("pie-object-left-shoulder", Compass::East, "attach-point-3"),
        attach_point(
            "pie-object-l-upper-arm",
            Compass::NorthEast,
            "attach-point-20",
        ),
        attach_point("pie-object-l-forearm", Compass::North, "attach-point-21"),
        attach_point("pie-object-left-hand", Compass::NorthWest, "attach-point-5"),
    ],
};

/// The "Left Leg >" sub-pie (group 5).
static ATTACH_LEFT_LEG_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-left-leg",
    entries: &[
        attach_point("pie-object-left-hip", Compass::East, "attach-point-25"),
        attach_point(
            "pie-object-l-upper-leg",
            Compass::NorthEast,
            "attach-point-26",
        ),
        attach_point("pie-object-l-lower-leg", Compass::North, "attach-point-27"),
        attach_point("pie-object-left-foot", Compass::NorthWest, "attach-point-7"),
    ],
};

/// The "Torso >" sub-pie (group 6).
static ATTACH_TORSO_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-torso",
    entries: &[
        attach_point("pie-object-avatar-center", Compass::East, "attach-point-40"),
        attach_point(
            "pie-object-right-pec",
            Compass::NorthEast,
            "attach-point-30",
        ),
        attach_point("pie-object-chest", Compass::North, "attach-point-1"),
        attach_point("pie-object-left-pec", Compass::NorthWest, "attach-point-29"),
        attach_point("pie-object-neck", Compass::West, "attach-point-39"),
        attach_point("pie-object-stomach", Compass::SouthWest, "attach-point-28"),
        attach_point("pie-object-pelvis", Compass::South, "attach-point-10"),
        attach_point("pie-object-spine", Compass::SouthEast, "attach-point-9"),
    ],
};

/// The "Right Leg >" sub-pie (group 7).
static ATTACH_RIGHT_LEG_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-right-leg",
    entries: &[
        attach_point("pie-object-right-hip", Compass::East, "attach-point-22"),
        attach_point(
            "pie-object-r-upper-leg",
            Compass::NorthEast,
            "attach-point-23",
        ),
        attach_point("pie-object-r-lower-leg", Compass::North, "attach-point-24"),
        attach_point(
            "pie-object-right-foot",
            Compass::NorthWest,
            "attach-point-8",
        ),
    ],
};

/// The "Attach >" sub-pie: the Bento tree, then one sub-pie per body group at
/// the group's slot. West, group 4, is the reference's separator: empty.
static ATTACH_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-attach",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::SubPie(&ATTACH_SKELETON_PIE),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::SubPie(&ATTACH_RIGHT_ARM_PIE),
        },
        PieEntry {
            at: Compass::North,
            content: PieContent::SubPie(&ATTACH_HEAD_PIE),
        },
        PieEntry {
            at: Compass::NorthWest,
            content: PieContent::SubPie(&ATTACH_LEFT_ARM_PIE),
        },
        PieEntry {
            at: Compass::SouthWest,
            content: PieContent::SubPie(&ATTACH_LEFT_LEG_PIE),
        },
        PieEntry {
            at: Compass::South,
            content: PieContent::SubPie(&ATTACH_TORSO_PIE),
        },
        PieEntry {
            at: Compass::SouthEast,
            content: PieContent::SubPie(&ATTACH_RIGHT_LEG_PIE),
        },
    ],
};

// ---------------------------------------------------------------------------
// The second-level "More >" (the reference's "Object Pie More 2"): the reset /
// derender / report / export / pathfinding / mute / scripts tails.
// ---------------------------------------------------------------------------

/// The "Reset >" sub-pie of the second More level.
static RESET_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-reset",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-tex-refresh",
                action: "tex-refresh",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-skeleton",
                action: "reset-skeleton",
                when: Some(TARGET_ANIMATED),
            }),
        },
    ],
};

/// The "Derender >" sub-pie of the second More level
/// (`viewer-derender-blacklist`): drop the picked linkset from *this* viewer's
/// scene, permanently (the persisted blacklist) or for the session.
static DERENDER_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-derender",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-blacklist",
                action: "derender-blacklist",
                when: None,
            }),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-temporary",
                action: "derender",
                when: None,
            }),
        },
    ],
};

/// The "Save As >" sub-pie of the second More level.
static SAVE_AS_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-save-as",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-backup",
                action: "export-backup",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-collada",
                action: "export-collada",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::North,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-dump-xml",
                action: "dump-xml",
                when: Some(UNIMPLEMENTED),
            }),
        },
    ],
};

/// The "Pathfinding >" sub-pie of the second More level.
static PATHFINDING_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-pathfinding",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-show-in-linksets",
                action: "pathfinding-linksets",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-show-in-characters",
                action: "pathfinding-characters",
                when: Some(UNIMPLEMENTED),
            }),
        },
    ],
};

/// The "Mute >" sub-pie of the second More level. Mute itself is wired; muting
/// the particle *owner* needs particle picking and stays a placeholder.
static MUTE_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-mute",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-mute",
                action: "mute",
                when: None,
            }),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-part-owner",
                action: "mute-particles",
                when: Some(UNIMPLEMENTED),
            }),
        },
    ],
};

/// The "Scripts >" sub-pie of the second More level.
static SCRIPTS_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-scripts",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-compile-mono",
                action: "scripts-compile-mono",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-compile-lsl",
                action: "scripts-compile-lsl",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::North,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-reset-scripts",
                action: "scripts-reset",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::NorthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-run-scripts",
                action: "scripts-run",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::West,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-stop-scripts",
                action: "scripts-stop",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::SouthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-remove-scripts",
                action: "scripts-remove",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::South,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-script-info",
                action: "script-info",
                when: Some(UNIMPLEMENTED),
            }),
        },
    ],
};

/// The second "More >" level (the reference's "Object Pie More 2").
static OBJECT_MORE2_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-more",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::SubPie(&RESET_PIE),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::SubPie(&DERENDER_PIE),
        },
        PieEntry {
            at: Compass::North,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-report",
                action: "report",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::NorthWest,
            content: PieContent::SubPie(&SAVE_AS_PIE),
        },
        PieEntry {
            at: Compass::West,
            content: PieContent::SubPie(&PATHFINDING_PIE),
        },
        PieEntry {
            at: Compass::SouthWest,
            content: PieContent::SubPie(&MUTE_PIE),
        },
        PieEntry {
            at: Compass::South,
            content: PieContent::SubPie(&SCRIPTS_PIE),
        },
        PieEntry {
            at: Compass::SouthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-inspect",
                action: "inspect",
                when: Some(UNIMPLEMENTED),
            }),
        },
    ],
};

/// The first "More >" level (the reference's "Object Pie More 1").
static OBJECT_MORE_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-more",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-delete",
                action: "delete",
                when: Some(TARGET_DELETABLE),
            }),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-wear",
                action: "wear",
                when: Some(TARGET_WEARABLE),
            }),
        },
        // The reference offers Take Copy here *and* in the Take sub-pie; both
        // addresses are kept, dispatching the same action.
        PieEntry {
            at: Compass::North,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-take-copy",
                action: "take-copy",
                when: Some(TARGET_COPYABLE),
            }),
        },
        PieEntry {
            at: Compass::NorthWest,
            content: PieContent::SubPie(&ATTACH_HUD_PIE),
        },
        PieEntry {
            at: Compass::West,
            content: PieContent::SubPie(&ATTACH_PIE),
        },
        PieEntry {
            at: Compass::SouthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-return",
                action: "return",
                when: Some(TARGET_DELETABLE),
            }),
        },
        PieEntry {
            at: Compass::South,
            content: PieContent::SubPie(&OBJECT_MORE2_PIE),
        },
        PieEntry {
            at: Compass::SouthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-buy",
                action: "buy",
                when: Some(TARGET_FOR_SALE),
            }),
        },
    ],
};

/// The object pie. See `menu_pie_object.xml`: Open, Create, Touch, Sit
/// Here/Stand Up, [Buy/]Take, Pay, More, Edit (reference slots 0..7 → compass
/// East..SouthEast).
pub static OBJECT_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-object",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-open",
                action: "open",
                // Enabled for any object — the Object Contents floater
                // (viewer-prim-inventory-editing) lists whatever the prim holds.
                when: None,
            }),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-create",
                action: "build",
                // Only RLV's `canBuild`: the reference gates this on `EnableEdit`
                // (`enable_object_edit`), which asks whether the *selection* is
                // editable — a question a slice whose whole purpose is to start
                // building with nothing selected cannot usefully answer. What
                // actually bounds a rez is the parcel's build rights, which the
                // simulator enforces on the `ObjectAdd` and which this viewer
                // does not model client-side yet.
                when: Some(SELF_CAN_BUILD),
            }),
        },
        PieEntry {
            at: Compass::North,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-touch",
                action: "touch",
                when: Some(TARGET_TOUCHABLE),
            }),
        },
        // The reference's Sit Here / Stand Up autohide chain: one position, two
        // mutually exclusive candidates, whichever applies to the seated state.
        PieEntry {
            at: Compass::NorthWest,
            content: PieContent::Chain(&[
                PieAction {
                    label_key: "pie-object-sit-here",
                    action: "sit-here",
                    when: Some(SELF_STANDING),
                },
                PieAction {
                    label_key: "pie-object-stand-up",
                    action: "stand",
                    when: Some(SELF_SITTING),
                },
            ]),
        },
        // The reference's Buy / Take autohide chain: Buy while the object is
        // for sale, the Take sub-pie otherwise. The Buy slice of the More pie
        // dispatches the same action.
        PieEntry {
            at: Compass::West,
            content: PieContent::ChainThenSubPie {
                members: &[PieAction {
                    label_key: "pie-object-buy",
                    action: "buy",
                    when: Some(TARGET_FOR_SALE),
                }],
                sub_pie: &TAKE_PIE,
            },
        },
        PieEntry {
            at: Compass::SouthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-pay",
                action: "pay",
                when: Some(TARGET_TAKES_MONEY),
            }),
        },
        PieEntry {
            at: Compass::South,
            content: PieContent::SubPie(&OBJECT_MORE_PIE),
        },
        PieEntry {
            at: Compass::SouthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-edit",
                action: "edit",
                // Editing a no-modify object still opens the tools, as in the
                // reference (the sim rejects what it must); only an RLV edit
                // restriction greys it.
                when: Some(TARGET_EDITABLE),
            }),
        },
    ],
};

// ---------------------------------------------------------------------------
// The pick: resolving a world ray to an object, the way the left-click touch
// does, packaged for the shared right-click resolver.
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// The widget-facing wiring: open request → open pie → dispatch.
// ---------------------------------------------------------------------------

/// A resolved request to open the object pie at screen point `at`.
///
/// Written by the shared right-click resolver in [`crate::avatar_menu`] once a
/// right-click has resolved to an in-world object nearer than any avatar, and
/// consumed by `open_object_menu`.
#[derive(Message, Debug, Clone)]
pub struct OpenObjectMenu {
    /// The resolved object pick.
    pub hit: ObjectRayHit,
    /// Where to centre the pie, in logical pixels.
    pub at: Vec2,
}

/// The object the currently-open object pie acts on.
///
/// The pie's action strings are `&'static` and cannot carry ids, so the target
/// is stashed here when the menu opens and read back when an action fires. Set
/// on every open; a stale value between opens is harmless because no
/// object-menu [`UiAction`] is emitted unless a pie is open.
#[derive(Resource, Debug, Default)]
pub struct ObjectMenuTarget {
    /// The picked object and its ray surface, or `None` before any open.
    pub hit: Option<ObjectRayHit>,
    /// The object's name, once the properties-family reply fired at open time
    /// has landed — what a Mute is recorded under. `None` until then (a mute
    /// picked that early goes out with an empty name).
    pub name: Option<String>,
}

/// The plugin wiring the object context menu into the viewer.
#[derive(Debug, Clone, Copy, Default)]
pub struct ObjectMenuPlugin;

impl Plugin for ObjectMenuPlugin {
    /// Register the target resource, the open request, and the systems that turn
    /// a resolved pick into an open pie and a picked slice into a command.
    fn build(&self, app: &mut App) {
        app.init_resource::<ObjectMenuTarget>()
            .init_resource::<AttachmentLimit>()
            .add_message::<OpenObjectMenu>()
            .add_systems(
                Update,
                (
                    ingest_attachment_limit,
                    open_object_menu,
                    capture_object_menu_name,
                    handle_object_menu_actions,
                )
                    .chain(),
            );
        // A left click's click action (`viewer-left-click-click-actions`):
        // the sit, open and zoom a pie slice would do, answered beside the pie.
        crate::left_click_actions::build(app);
    }
}

/// What decides whether the picked object may be worn, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): who we are, the objects and
/// avatars of the scene, and how many attachments we may wear.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct WearContext<'w> {
    /// Our own agent, whose worn objects are counted.
    identity: Res<'w, SlIdentity>,
    /// The object model the picked object and our attachments live in.
    state: Res<'w, ObjectState>,
    /// The avatars, for who wears what and who sits where.
    avatars: Res<'w, AvatarState>,
    /// The attachment limit.
    limit: Res<'w, AttachmentLimit>,
}

impl WearContext<'_> {
    /// The [`WearFacts`] of the object `summary` picked, or `None` while its
    /// root or our own agent is not known yet.
    fn facts(&self, summary: &crate::world_api::ObjectPickSummary) -> Option<WearFacts> {
        let me = self.identity.agent_id?;
        let root = self.state.edit_data(&summary.root_scoped)?;
        let ridden = self.avatars.seats().any(|seat| {
            seat == summary.root_scoped
                || self.state.linkset_root_of(&seat) == Some(summary.root_scoped)
        });
        Some(WearFacts {
            pcode: root.pcode,
            root_flags: summary.root_flags,
            attachment: summary.attachment,
            ridden,
            worn: self.state.attachment_count_of(&self.avatars, me),
            limit: self.limit.limit(),
        })
    }
}

/// Turn a resolved object pick into an open pie: snapshot the conditions from
/// the object's flags and the seated state, stash the target, and fire the
/// properties-family request whose reply names the object (for Mute).
fn open_object_menu(
    mut requests: MessageReader<OpenObjectMenu>,
    parcel: Res<SlAgentParcel>,
    ground_sit: Res<SelfGroundSit>,
    wear: WearContext,
    (rlv, objects): (RlvGate, Res<ObjectState>),
    mut target: ResMut<ObjectMenuTarget>,
    (mut pies, mut commands): (MessageWriter<OpenPieMenu>, MessageWriter<SlCommand>),
) {
    for request in requests.read() {
        target.hit = Some(request.hit.clone());
        target.name = None;
        let mut conditions = Vec::new();
        let flags = request.hit.summary.flags;
        debug!(
            picked = ?request.hit.summary.picked_scoped,
            root = ?request.hit.summary.root_scoped,
            root_full = %request.hit.summary.root_full.uuid(),
            flags = format_args!("{flags:#010x}"),
            "object pie opened"
        );
        // What a worn object's RLV restrictions leave of the pie; every
        // field is `true` with nothing held.
        let verdicts = PieVerdicts::of(&rlv, &request.hit, &objects, Some(&*parcel));
        if flags & FLAGS_HANDLE_TOUCH != 0 && verdicts.touch {
            conditions.push(TARGET_TOUCHABLE);
        }
        // The flags are the picked prim's and its root's together, as
        // `enable_pay_object` asks the prim or its parent.
        if flags & crate::world_api::FLAGS_TAKES_MONEY != 0 && verdicts.buy {
            conditions.push(TARGET_TAKES_MONEY);
        }
        if flags & FLAGS_OBJECT_YOU_OWNER != 0 {
            conditions.push(TARGET_OWNED);
            if verdicts.delete {
                conditions.push(TARGET_DELETABLE);
            }
        }
        if flags & FLAGS_OBJECT_COPY != 0 {
            conditions.push(TARGET_COPYABLE);
        }
        if verdicts.wear && wear.facts(&request.hit.summary).is_some_and(wearable) {
            conditions.push(TARGET_WEARABLE);
        }
        if verdicts.edit {
            conditions.push(TARGET_EDITABLE);
        }
        if verdicts.build {
            conditions.push(SELF_CAN_BUILD);
        }
        if sl_viewer_world_avatar::animesh::animesh_root(
            &objects,
            request.hit.summary.picked_scoped,
        )
        .is_some()
        {
            conditions.push(TARGET_ANIMATED);
        }
        // At most one of sitting / standing holds, resolving the Sit Here /
        // Stand Up chain. Sitting is an object-sit (`seated_on`) or the
        // viewer-tracked ground sit, as in `crate::avatar_menu`; RLV may
        // withhold either (`@sit`, `@sittp`, `@unsit`).
        let sitting = parcel.seated_on.is_some() || ground_sit.sitting;
        if sitting && verdicts.stand {
            conditions.push(SELF_SITTING);
        } else if !sitting && verdicts.sit {
            conditions.push(SELF_STANDING);
        }
        pies.write(OpenPieMenu {
            menu: &OBJECT_PIE,
            at: request.at,
            element: OBJECT_MENU_ELEMENT,
            conditions,
        });
        // The name for a Mute (and, later, the header/properties surfaces) is
        // not in the update stream; ask for the condensed properties now so the
        // reply usually beats the user's slice pick.
        commands.write(SlCommand(Command::RequestObjectPropertiesFamily {
            request_flags: 0,
            object_id: request.hit.summary.root_full,
        }));
    }
}

/// Hold the open target's name once the properties-family reply lands, so a
/// Mute records the object under its real name, and light `Buy` on the open
/// pie when the reply says the object may be bought.
fn capture_object_menu_name(
    mut events: MessageReader<SlEvent>,
    mut target: ResMut<ObjectMenuTarget>,
    mut pies: Query<(&PieMenu, &mut PieConditions), With<PiePlacement>>,
    rlv: RlvGate,
) {
    for event in events.read() {
        let SlSessionEvent::ObjectPropertiesFamily { properties } = &event.0 else {
            continue;
        };
        let Some((root, picked)) = target
            .hit
            .as_ref()
            .map(|hit| (hit.summary.root_full, hit.summary.picked_full))
        else {
            continue;
        };
        if properties.object_id == root || properties.object_id == picked {
            target.name = Some(properties.name.clone());
        }
        // The sale is the root's: the reference buys the selection's root.
        // `@buy` keeps Buy greyed whatever the sale says.
        if properties.object_id != root
            || !sl_viewer_edit::buy_object::for_sale(properties)
            || !rlv.allows(|rlv| rlv.can_buy_object())
        {
            continue;
        }
        for (pie, mut conditions) in &mut pies {
            if pie.element == OBJECT_MENU_ELEMENT && !conditions.contains(TARGET_FOR_SALE) {
                conditions.0.push(TARGET_FOR_SALE);
            }
        }
    }
}

/// Open the Build Tools floater on `summary` — the body of the **Edit** slice,
/// shared by the object pie and the attachment pies.
///
/// The reference's `Object.Edit` (`handle_object_edit` in `llviewermenu.cpp`)
/// shows the `build` floater, switches to the basic toolset and picks the
/// translate manipulator (`setEditTool(LLToolCompTranslate)`), acting on
/// whatever the right-click already selected; the attachment path
/// (`handle_attachment_edit`) first deselects and selects the worn object, which
/// is what the selection rewrite below does for both callers.
///
/// Picking the manipulator here is what keeps this path off
/// [`EditTool::Create`]: a plain open of the build window with nothing selected
/// lands on Create (`mirror_floater_into_state`), and the resting tool after a
/// build session *is* Create, so an Edit that only opened the window would land
/// on the tool that rezzes rather than the one that moves.
///
/// `edit_linked` picks the reference's per-prim vs whole-linkset selection: with
/// "Edit linked parts" on, the picked prim is selected, otherwise its root.
pub fn edit_picked_object(
    summary: &crate::world_api::ObjectPickSummary,
    build_tools: &mut BuildToolsSurfaces,
    selection: &mut crate::world_api::SelectionSet,
    state: &ObjectState,
) {
    let edit_linked = build_tools.state().edit_linked;
    build_tools.open_with(EditTool::Move);
    let (scoped, full) = if edit_linked {
        (summary.picked_scoped, summary.picked_full)
    } else {
        (summary.root_scoped, summary.root_full)
    };
    if let Some(entity) = state.entity_by_scoped(&scoped) {
        selection.clear();
        selection.insert(scoped, full, entity);
    }
}

/// What an object-menu action resolves against, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the inventory folders a
/// derez needs, the object model the picked object lives in, and the build
/// selection an Edit sets.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct ObjectMenuModel<'w> {
    /// The inventory folders a derez destination is resolved in.
    inventory: Res<'w, InventoryModel>,
    /// The object model the picked object lives in.
    state: Res<'w, ObjectState>,
    /// The build selection an Edit sets.
    selection: ResMut<'w, crate::world_api::SelectionSet>,
}

/// What an object-menu action writes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the wire, the block a Mute
/// raises, the derender a Blocked slice raises, and the Contents floater an
/// Open opens.
#[derive(bevy::ecs::system::SystemParam)]
struct ObjectMenuOut<'w> {
    /// The wire.
    commands: MessageWriter<'w, SlCommand>,
    /// The block a Mute raises.
    blocks: MessageWriter<'w, RequestBlock>,
    /// The derender a Blocked slice raises.
    derenders: MessageWriter<'w, RequestDerender>,
    /// The Contents floater an Open opens.
    open_contents: MessageWriter<'w, crate::edit_contents::OpenObjectContents>,
    /// The purchase a Buy starts.
    buy: MessageWriter<'w, sl_viewer_edit::buy_object::OpenBuyObject>,
    /// The object's Pay window a Pay opens.
    pays: MessageWriter<'w, crate::intents::OpenPay>,
    /// The skeleton reset of an animated object's Reset ▸ Skeleton.
    resets: MessageWriter<'w, sl_viewer_world_avatar::skeleton_reset::ResetSkeleton>,
}

/// Where a Sit lands, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the seat's world pose and
/// reported motion, and the camera the sit offset is measured from.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct SeatPoses<'w, 's> {
    /// The seat's world pose and its reported Second Life motion.
    pub(crate) seat_poses: Query<
        'w,
        's,
        (
            &'static GlobalTransform,
            &'static crate::objects::ObjectSlMotion,
        ),
    >,
    /// The camera the sit offset is measured from.
    pub(crate) seat_cameras:
        Query<'w, 's, &'static GlobalTransform, With<crate::world_api::ViewerCamera>>,
}

/// Dispatch a picked object-menu slice to the command behind it.
///
/// Only the wired actions are matched; every other slice is a disabled
/// placeholder that never emits, so the fall-through is the whole of the
/// not-yet-implemented set and is intentionally silent.
fn handle_object_menu_actions(
    mut actions: MessageReader<UiAction>,
    target: Res<ObjectMenuTarget>,
    mut ground_sit: ResMut<SelfGroundSit>,
    mut build_tools: BuildToolsSurfaces,
    (model, seats): (ObjectMenuModel, SeatPoses),
    out: ObjectMenuOut,
    (rlv, parcel): (RlvGate, Option<Res<SlAgentParcel>>),
) {
    let ObjectMenuModel {
        inventory,
        state,
        mut selection,
    } = model;
    let SeatPoses {
        seat_poses,
        seat_cameras,
    } = seats;
    let ObjectMenuOut {
        mut commands,
        mut blocks,
        mut derenders,
        mut open_contents,
        mut buy,
        mut pays,
        mut resets,
    } = out;
    for action in actions.read() {
        if action.element != OBJECT_MENU_ELEMENT {
            continue;
        }
        let Some(hit) = &target.hit else {
            continue;
        };
        // A restriction that arrived while the pie was open refuses what its
        // slice was lit for.
        let attach_point = attach_point_of(action.action).is_some();
        if !PieVerdicts::of(&rlv, hit, &state, parcel.as_deref())
            .allows(action.action, attach_point)
        {
            info!("object menu: RLV forbids {:?}", action.action);
            continue;
        }
        // Open (the reference's pie Open → LLFloaterOpenObject): show the picked
        // object's contents in the standalone Object Contents floater. Always the
        // whole object (its root), matching the reference's root-object selection.
        if action.action == "open" {
            open_contents.write(crate::edit_contents::OpenObjectContents {
                scoped: hit.summary.root_scoped,
                full: hit.summary.root_full,
            });
            continue;
        }
        // Buy (the reference's `handle_buy`): buy the object's root, as the
        // reference's selection of it does; the buy flow asks its sale afresh.
        if action.action == "buy" {
            buy.write(sl_viewer_edit::buy_object::OpenBuyObject {
                scoped: hit.summary.root_scoped,
                full: hit.summary.root_full,
            });
            continue;
        }
        // Reset ▸ Skeleton (`Avatar.ResetSkeleton` on an animated object): its
        // control avatar's skeleton, without the animations, as the reference
        // resets the selection's avatar.
        if action.action == "reset-skeleton" {
            if let Some((root, _entity)) =
                sl_viewer_world_avatar::animesh::animesh_root(&state, hit.summary.picked_scoped)
            {
                resets.write(sl_viewer_world_avatar::skeleton_reset::ResetSkeleton {
                    of: sl_viewer_world_avatar::skeleton_reset::SkeletonOf::Animesh(root),
                    animations: false,
                });
            }
            continue;
        }
        // Pay (the reference's `handle_give_money_dialog`, `payViaObject`):
        // the picked prim is paid, the window names its root.
        if action.action == "pay" {
            pays.write(crate::intents::OpenPay {
                target: crate::intents::PayTarget::Object {
                    full: hit.summary.picked_full,
                    root: hit.summary.root_full,
                },
            });
            continue;
        }
        // Edit (the reference's pie Edit): open the Build Tools floater —
        // which *is* edit mode — on the move manipulator, and make the picked
        // object the selection.
        if action.action == "edit" {
            edit_picked_object(&hit.summary, &mut build_tools, &mut selection, &state);
            continue;
        }
        // Create (the reference's pie Create → `LLObjectBuild`): open the Build
        // Tools floater on the Create tool, so the next click in the world rezzes
        // rather than manipulates. The reference leaves the selection alone here
        // and so does this: the window opens on Create whatever is selected,
        // because the slice *says* create.
        if action.action == "build" {
            build_tools.open_with(EditTool::Create);
            continue;
        }
        // Wear and the Attach / Attach HUD points (the reference's
        // `LLObjectAttachToAvatar` and `LLSelectMgr::sendAttach`): an
        // `ObjectAttach` of the linkset root at its own rotation. Wear names no
        // point and replaces; a named point is added beside what it holds.
        // Outside build mode the reference then drops the selection, as the
        // simulator stops sending the worn object's properties.
        let attach = if action.action == "wear" {
            Some((AttachmentPoint::Default, AttachmentMode::Replace))
        } else {
            attach_point_of(action.action).map(|point| (point, AttachmentMode::Add))
        };
        if let Some((attachment_point, mode)) = attach {
            let rotation = state
                .entity_by_scoped(&hit.summary.root_scoped)
                .and_then(|root| seat_poses.get(root).ok())
                .map_or(
                    Rotation {
                        x: 0.0,
                        y: 0.0,
                        z: 0.0,
                        s: 1.0,
                    },
                    |(_pose, motion)| motion.rotation.clone(),
                );
            commands.write(SlCommand(Command::AttachObject {
                local_id: hit.summary.root_scoped,
                attachment_point,
                mode,
                rotation,
            }));
            if !build_tools.state().active {
                selection.clear();
            }
            continue;
        }
        // The derez destinations that need a folder: take (and take-copy) land
        // in the system Objects folder, delete in the Trash — the reference's
        // choices. A missing folder (inventory skeleton not fetched yet) skips
        // the action rather than derezzing into nowhere.
        let derez = |destination: Option<DeRezDestination>| {
            destination.map(|destination| Command::DerezObjects {
                local_ids: vec![hit.summary.root_scoped],
                destination,
                transaction_id: TransactionId::from(Uuid::new_v4()),
                group_id: None,
            })
        };
        let folder = |folder_type: FolderType| {
            let folder = inventory.folder_by_type(folder_type);
            if folder.is_none() {
                warn!("object menu: no {folder_type:?} folder known yet; ignoring {action:?}");
            }
            folder
        };
        let command = match action.action {
            "touch" => Some(Command::TouchObject {
                local_id: hit.summary.picked_scoped,
                surface: Some(hit.surface.clone()),
            }),
            "sit-here" => Some(Command::Sit {
                target: hit.summary.picked_full,
                offset: sit_here_offset(hit, &state, &seat_poses, &seat_cameras),
            }),
            "stand" => {
                ground_sit.sitting = false;
                Some(Command::Stand)
            }
            "take" => {
                derez(folder(FolderType::Object).map(DeRezDestination::TakeIntoAgentInventory))
            }
            "take-copy" => {
                derez(folder(FolderType::Object).map(DeRezDestination::AcquireToAgentInventory))
            }
            "delete" => derez(folder(FolderType::Trash).map(DeRezDestination::Trash)),
            "return" => derez(Some(DeRezDestination::ReturnToOwner)),
            "mute" => {
                // Blocks go through the guarded request channel, never straight
                // onto the wire (see `sl-viewer-people`'s `mutes`).
                blocks.write(RequestBlock::new(
                    hit.summary.root_full.uuid(),
                    target.name.clone().unwrap_or_default(),
                    MuteType::Object,
                ));
                None
            }
            // Derender the whole picked linkset (its root, which takes the
            // child prims with it), permanently or for the session. Nothing
            // goes on the wire — the simulator keeps streaming it, this viewer
            // just stops mirroring it (see `crate::derender`).
            action @ ("derender" | "derender-blacklist") => {
                derenders.write(RequestDerender::new(
                    hit.summary.root_full.uuid(),
                    target.name.clone().unwrap_or_default(),
                    DerenderKind::Object,
                    action == "derender-blacklist",
                ));
                None
            }
            // Every other slice is a disabled placeholder: no behaviour yet.
            _other => None,
        };
        if let Some(command) = command {
            commands.write(SlCommand(command));
        }
    }
}

/// The `AgentRequestSit` offset for a "Sit Here" on `hit`: the reference's
/// `calcFocusOffset` ([`crate::sit_offset`]) in Second Life region axes, computed
/// from the seat prim's world pose + scale and the camera.
///
/// Falls back to the raw object-local surface point (the old behaviour) when the
/// seat prim's entity / pose or the camera is not available — the sit still goes
/// out, just without the faithful offset. When a prim has a real sit target the
/// simulator ignores this offset entirely, so the fallback is harmless there.
pub(crate) fn sit_here_offset(
    hit: &ObjectRayHit,
    state: &ObjectState,
    seat_poses: &Query<(&GlobalTransform, &crate::objects::ObjectSlMotion)>,
    seat_cameras: &Query<&GlobalTransform, With<crate::world_api::ViewerCamera>>,
) -> Vector {
    let fallback = || hit.surface.position.clone();
    let Some(entity) = state.entity_by_scoped(&hit.summary.picked_scoped) else {
        return fallback();
    };
    let (Ok((object_global, sl_motion)), Ok(camera_global)) =
        (seat_poses.get(entity), seat_cameras.single())
    else {
        return fallback();
    };

    let obj_pos = object_global.translation();
    let cam_pos = camera_global.translation();
    // The world surface-hit point, recovered from the object-local surface point.
    let hit_world = object_global.transform_point(Vec3::new(
        hit.surface.position.x,
        hit.surface.position.y,
        hit.surface.position.z,
    ));

    // The prim's Second Life world rotation, recovered from its Bevy world
    // rotation (`R_bevy = basis · q_sl`), so it rotates the Second Life-packed
    // vectors below. Works for a linkset-child seat too (the global transform
    // already composes the parent).
    let obj_rotation = crate::coords::sl_to_bevy_rotation()
        .inverse()
        .mul_quat(object_global.rotation());
    let extents = Vec3::new(sl_motion.scale.x, sl_motion.scale.y, sl_motion.scale.z);

    crate::sit_offset::sit_focus_offset(
        obj_rotation,
        extents,
        bevy_delta_to_sl(crate::sit_offset::vsub(cam_pos, obj_pos)),
        bevy_delta_to_sl(crate::sit_offset::vsub(hit_world, cam_pos)).normalize_or_zero(),
        bevy_delta_to_sl(crate::sit_offset::vsub(hit_world, obj_pos)),
        bevy_delta_to_sl(camera_global.forward().as_vec3()),
    )
}

/// A Bevy-space delta [`Vec3`] as a Second Life-packed [`Vec3`] (Second Life
/// components in `x`/`y`/`z`) — the vector form of
/// [`bevy_to_sl_vec`](crate::coords::bevy_to_sl_vec), for a direction / offset
/// (no region origin). Inverting `(x, y, z) -> (x, z, -y)` gives
/// `(bx, by, bz) -> (bx, -bz, by)`.
const fn bevy_delta_to_sl(v: Vec3) -> Vec3 {
    Vec3::new(v.x, -v.z, v.y)
}

#[cfg(test)]
mod tests {
    use super::{
        AttachmentLimit, FLAGS_AFFECTS_NAVMESH, FLAGS_OBJECT_MOVE, FLAGS_OBJECT_YOU_OWNER,
        OBJECT_PIE, SELF_CAN_BUILD, TAKE_PIE, TARGET_COPYABLE, TARGET_EDITABLE, TARGET_FOR_SALE,
        TARGET_OWNED, TARGET_TAKES_MONEY, TARGET_TOUCHABLE, TARGET_WEARABLE, WearFacts,
        attach_point_of, pcode, wearable,
    };
    use crate::avatar_menu::{SELF_SITTING, SELF_STANDING};
    use crate::pie_menu::{
        Compass, PieAddress, PieConditions, PieContent, PieMenuDef, ResolvedSlot, SlotOutcome,
        addresses, resolve_slots,
    };
    use pretty_assertions::assert_eq;

    /// A boxed error so tests can use `?` instead of the disallowed
    /// `unwrap` / `expect`.
    type TestError = Box<dyn core::error::Error>;

    /// The resolved slot at `point`, or a test error naming what was missing.
    fn slot_at(
        slots: &[Option<ResolvedSlot>; crate::pie_menu::PIE_SLICES],
        point: Compass,
    ) -> Result<ResolvedSlot, TestError> {
        slots
            .get(point.slot())
            .copied()
            .flatten()
            .ok_or_else(|| format!("no slot at {}", point.name()).into())
    }

    /// The addresses of the walk, as `(action, path)` pairs, for comparison.
    fn address_pairs(menu: &'static PieMenuDef) -> Vec<(&'static str, Vec<Compass>)> {
        addresses(menu)
            .into_iter()
            .map(|(action, PieAddress(path))| (action, path))
            .collect()
    }

    /// **The object pie's address table, pinned.**
    ///
    /// Moving any object action to a different compass path re-teaches every
    /// user who learned this menu with their hand; this table makes that a loud
    /// diff. If a move is intended, change the table in the same reviewed
    /// commit.
    #[test]
    fn object_pie_keeps_every_address() {
        use Compass::{East, North, NorthEast, NorthWest, South, SouthEast, SouthWest, West};
        let expected: Vec<(&str, Vec<Compass>)> = vec![
            ("open", vec![East]),
            ("build", vec![NorthEast]),
            ("touch", vec![North]),
            // The Sit Here / Stand Up autohide chain: one address, two actions.
            ("sit-here", vec![NorthWest]),
            ("stand", vec![NorthWest]),
            // The Buy / Take autohide chain: Buy at west itself, the Take
            // sub-pie's actions one step along it.
            ("buy", vec![West]),
            ("take-copies-separately", vec![West, East]),
            ("take-copy", vec![West, NorthWest]),
            ("take", vec![West, West]),
            ("take-combined", vec![West, SouthWest]),
            ("take-copy-combined", vec![West, South]),
            ("take-separately", vec![West, SouthEast]),
            ("pay", vec![SouthWest]),
            ("delete", vec![South, East]),
            ("wear", vec![South, NorthEast]),
            ("take-copy", vec![South, North]),
            // Attach HUD >: the HUD points in id order.
            ("attach-point-31", vec![South, NorthWest, East]),
            ("attach-point-32", vec![South, NorthWest, NorthEast]),
            ("attach-point-33", vec![South, NorthWest, North]),
            ("attach-point-34", vec![South, NorthWest, NorthWest]),
            ("attach-point-35", vec![South, NorthWest, West]),
            ("attach-point-36", vec![South, NorthWest, SouthWest]),
            ("attach-point-37", vec![South, NorthWest, South]),
            ("attach-point-38", vec![South, NorthWest, SouthEast]),
            // Attach > Ext. Skeleton >, and its More >.
            ("attach-point-46", vec![South, West, East, East]),
            ("attach-point-53", vec![South, West, East, NorthEast]),
            ("attach-point-43", vec![South, West, East, North]),
            ("attach-point-44", vec![South, West, East, NorthWest]),
            ("attach-point-45", vec![South, West, East, West]),
            ("attach-point-54", vec![South, West, East, SouthWest]),
            ("attach-point-49", vec![South, West, East, South, East]),
            ("attach-point-51", vec![South, West, East, South, NorthEast]),
            ("attach-point-52", vec![South, West, East, South, North]),
            ("attach-point-50", vec![South, West, East, South, NorthWest]),
            ("attach-point-48", vec![South, West, East, South, West]),
            ("attach-point-41", vec![South, West, East, South, SouthWest]),
            ("attach-point-47", vec![South, West, East, South, South]),
            ("attach-point-42", vec![South, West, East, South, SouthEast]),
            ("attach-point-55", vec![South, West, East, SouthEast]),
            // Attach > Right Arm >.
            ("attach-point-4", vec![South, West, NorthEast, East]),
            ("attach-point-18", vec![South, West, NorthEast, NorthEast]),
            ("attach-point-19", vec![South, West, NorthEast, North]),
            ("attach-point-6", vec![South, West, NorthEast, NorthWest]),
            // Attach > Head >.
            ("attach-point-14", vec![South, West, North, East]),
            ("attach-point-16", vec![South, West, North, NorthEast]),
            ("attach-point-2", vec![South, West, North, North]),
            ("attach-point-15", vec![South, West, North, NorthWest]),
            ("attach-point-13", vec![South, West, North, West]),
            ("attach-point-17", vec![South, West, North, SouthWest]),
            ("attach-point-11", vec![South, West, North, South]),
            ("attach-point-12", vec![South, West, North, SouthEast]),
            // Attach > Left Arm >.
            ("attach-point-3", vec![South, West, NorthWest, East]),
            ("attach-point-20", vec![South, West, NorthWest, NorthEast]),
            ("attach-point-21", vec![South, West, NorthWest, North]),
            ("attach-point-5", vec![South, West, NorthWest, NorthWest]),
            // Attach > Left Leg >.
            ("attach-point-25", vec![South, West, SouthWest, East]),
            ("attach-point-26", vec![South, West, SouthWest, NorthEast]),
            ("attach-point-27", vec![South, West, SouthWest, North]),
            ("attach-point-7", vec![South, West, SouthWest, NorthWest]),
            // Attach > Torso >.
            ("attach-point-40", vec![South, West, South, East]),
            ("attach-point-30", vec![South, West, South, NorthEast]),
            ("attach-point-1", vec![South, West, South, North]),
            ("attach-point-29", vec![South, West, South, NorthWest]),
            ("attach-point-39", vec![South, West, South, West]),
            ("attach-point-28", vec![South, West, South, SouthWest]),
            ("attach-point-10", vec![South, West, South, South]),
            ("attach-point-9", vec![South, West, South, SouthEast]),
            // Attach > Right Leg >.
            ("attach-point-22", vec![South, West, SouthEast, East]),
            ("attach-point-23", vec![South, West, SouthEast, NorthEast]),
            ("attach-point-24", vec![South, West, SouthEast, North]),
            ("attach-point-8", vec![South, West, SouthEast, NorthWest]),
            ("return", vec![South, SouthWest]),
            ("tex-refresh", vec![South, South, East, East]),
            ("reset-skeleton", vec![South, South, East, NorthEast]),
            ("derender-blacklist", vec![South, South, NorthEast, East]),
            ("derender", vec![South, South, NorthEast, NorthEast]),
            ("report", vec![South, South, North]),
            ("export-backup", vec![South, South, NorthWest, East]),
            ("export-collada", vec![South, South, NorthWest, NorthEast]),
            ("dump-xml", vec![South, South, NorthWest, North]),
            ("pathfinding-linksets", vec![South, South, West, East]),
            (
                "pathfinding-characters",
                vec![South, South, West, NorthEast],
            ),
            ("mute", vec![South, South, SouthWest, East]),
            ("mute-particles", vec![South, South, SouthWest, NorthEast]),
            ("scripts-compile-mono", vec![South, South, South, East]),
            ("scripts-compile-lsl", vec![South, South, South, NorthEast]),
            ("scripts-reset", vec![South, South, South, North]),
            ("scripts-run", vec![South, South, South, NorthWest]),
            ("scripts-stop", vec![South, South, South, West]),
            ("scripts-remove", vec![South, South, South, SouthWest]),
            ("script-info", vec![South, South, South, South]),
            ("inspect", vec![South, South, SouthEast]),
            ("buy", vec![South, SouthEast]),
            ("edit", vec![SouthEast]),
        ];
        assert_eq!(
            address_pairs(&OBJECT_PIE),
            expected,
            "an object pie action moved — if intended, bless it by editing this table"
        );
    }

    /// No pie in the object tree declares two entries at one compass position —
    /// a silent overwrite whose winner would depend on declaration order.
    #[test]
    fn no_pie_declares_two_entries_at_one_position() {
        fn check(menu: &'static PieMenuDef, failures: &mut Vec<String>) {
            for point in Compass::ALL {
                let count = menu
                    .entries
                    .iter()
                    .filter(|entry| entry.at == point)
                    .count();
                if count > 1 {
                    failures.push(format!(
                        "`{}` declares {count} entries at {}",
                        menu.label_key,
                        point.name()
                    ));
                }
            }
            for entry in menu.entries {
                if let PieContent::SubPie(sub) | PieContent::ChainThenSubPie { sub_pie: sub, .. } =
                    entry.content
                {
                    check(sub, failures);
                }
            }
        }
        let mut failures = Vec::new();
        check(&OBJECT_PIE, &mut failures);
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// The west slot is `Buy` while the object is for sale and the `Take >`
    /// sub-pie otherwise; the More pie's Buy follows the same condition.
    #[test]
    fn buy_and_take_share_the_west_slot() -> Result<(), TestError> {
        let for_sale = resolve_slots(&OBJECT_PIE, &PieConditions::new([TARGET_FOR_SALE]));
        let buy = slot_at(&for_sale, Compass::West)?;
        assert_eq!(buy.outcome, SlotOutcome::Action("buy"));
        assert!(buy.enabled, "Buy must be live on an object for sale");

        let plain = resolve_slots(&OBJECT_PIE, &PieConditions::default());
        let take = slot_at(&plain, Compass::West)?;
        assert_eq!(take.outcome, SlotOutcome::SubPie(&TAKE_PIE));
        assert!(take.enabled, "Take > must be live when nothing is for sale");

        let more_for_sale = resolve_slots(
            &super::OBJECT_MORE_PIE,
            &PieConditions::new([TARGET_FOR_SALE]),
        );
        assert!(slot_at(&more_for_sale, Compass::SouthEast)?.enabled);
        let more_plain = resolve_slots(&super::OBJECT_MORE_PIE, &PieConditions::default());
        assert!(
            !slot_at(&more_plain, Compass::SouthEast)?.enabled,
            "the More pie's Buy reads disabled on an object not for sale"
        );
        Ok(())
    }

    /// The Sit Here / Stand Up chain resolves to exactly the member matching the
    /// seated state, at the same north-west position either way.
    #[test]
    fn sit_and_stand_share_the_north_west_slot() -> Result<(), TestError> {
        let standing = resolve_slots(&OBJECT_PIE, &PieConditions::new([SELF_STANDING]));
        let sit = slot_at(&standing, Compass::NorthWest)?;
        assert_eq!(sit.outcome, SlotOutcome::Action("sit-here"));
        assert!(sit.enabled, "Sit Here must be live while standing");

        let sitting = resolve_slots(&OBJECT_PIE, &PieConditions::new([SELF_SITTING]));
        let stand = slot_at(&sitting, Compass::NorthWest)?;
        assert_eq!(stand.outcome, SlotOutcome::Action("stand"));
        assert!(stand.enabled, "Stand Up must be live while sitting");
        Ok(())
    }

    /// Touch is enabled exactly when the picked linkset handles touch, and keeps
    /// its north slot (disabled) when it does not.
    #[test]
    fn touch_tracks_the_touch_handler_flag() -> Result<(), TestError> {
        let touchable = resolve_slots(&OBJECT_PIE, &PieConditions::new([TARGET_TOUCHABLE]));
        let touch = slot_at(&touchable, Compass::North)?;
        assert_eq!(touch.outcome, SlotOutcome::Action("touch"));
        assert!(
            touch.enabled,
            "Touch must be live on a touch-scripted object"
        );

        let plain = resolve_slots(&OBJECT_PIE, &PieConditions::default());
        assert!(
            !slot_at(&plain, Compass::North)?.enabled,
            "Touch must be disabled on an object with no touch handler"
        );
        Ok(())
    }

    /// The wired take / take-copy pair track ownership and copyability, each in
    /// its declared slot of the take sub-pie.
    #[test]
    fn take_and_take_copy_track_the_permission_flags() -> Result<(), TestError> {
        let owned = resolve_slots(
            &TAKE_PIE,
            &PieConditions::new([TARGET_OWNED, TARGET_COPYABLE]),
        );
        let take = slot_at(&owned, Compass::West)?;
        assert_eq!(take.outcome, SlotOutcome::Action("take"));
        assert!(take.enabled, "Take must be live on an owned object");
        assert!(
            slot_at(&owned, Compass::NorthWest)?.enabled,
            "Take Copy must be live on a copyable object"
        );

        let unowned = resolve_slots(&TAKE_PIE, &PieConditions::default());
        assert!(
            !slot_at(&unowned, Compass::West)?.enabled,
            "Take must be disabled on an unowned object"
        );
        assert!(
            !slot_at(&unowned, Compass::NorthWest)?.enabled,
            "Take Copy must be disabled on an uncopyable object"
        );
        Ok(())
    }

    /// In the live viewer's actual state (the sentinel [`UNIMPLEMENTED`] is
    /// never supplied), every placeholder keeps its slot but reads disabled —
    /// so the reference menu shape is present before the features are — and the
    /// runtime-filled Attach HUD sub-pie reads disabled while empty.
    #[test]
    fn unimplemented_entries_are_disabled_but_present() -> Result<(), TestError> {
        let plain = resolve_slots(&OBJECT_PIE, &PieConditions::default());
        // Pay is wired (viewer-money-economy-ui) and asks for a money script
        // RLV lets the agent pay (`EnablePayObject`).
        assert!(
            !slot_at(&plain, Compass::SouthWest)?.enabled,
            "Pay must grey on an object no script of which takes money"
        );
        let takes_money = resolve_slots(&OBJECT_PIE, &PieConditions::new([TARGET_TAKES_MONEY]));
        assert!(
            slot_at(&takes_money, Compass::SouthWest)?.enabled,
            "Pay must be live on an object that takes money"
        );
        // Create is wired (viewer-build-tools-default-to-create) and asks only
        // RLV (`canBuild`, which the opener states as SELF_CAN_BUILD): the
        // reference gates it on whether the *selection* is editable, which
        // says nothing about a slice whose purpose is to build with nothing
        // selected. Edit (viewer-object-edit-floater-shell) likewise asks only
        // RLV's `canEdit` (TARGET_EDITABLE). Without the key, both grey.
        let rlv_allowed = resolve_slots(
            &OBJECT_PIE,
            &PieConditions::new([SELF_CAN_BUILD, TARGET_EDITABLE]),
        );
        assert!(
            slot_at(&rlv_allowed, Compass::NorthEast)?.enabled,
            "Create is wired and must read enabled when RLV allows building"
        );
        assert!(
            !slot_at(&plain, Compass::NorthEast)?.enabled,
            "Create must grey when RLV forbids building"
        );
        assert!(
            slot_at(&rlv_allowed, Compass::SouthEast)?.enabled,
            "Edit is wired and must read enabled when RLV allows editing"
        );
        assert!(
            !slot_at(&plain, Compass::SouthEast)?.enabled,
            "Edit must grey when RLV forbids editing the object"
        );
        // Open is wired (viewer-prim-inventory-editing) and unconditional, like
        // the reference: it opens the Object Contents floater on any object.
        assert!(
            slot_at(&plain, Compass::East)?.enabled,
            "Open is wired and must read enabled with no conditions held"
        );
        Ok(())
    }

    /// The facts of an object the agent may wear: a prim it owns and may
    /// move, standing free, with room for one more attachment.
    const WEARABLE: WearFacts = WearFacts {
        pcode: pcode::PRIMITIVE,
        root_flags: FLAGS_OBJECT_YOU_OWNER | FLAGS_OBJECT_MOVE,
        attachment: false,
        ridden: false,
        worn: 37,
        limit: 38,
    };

    /// The reference's `Object.EnableWear`: each of its refusals refuses on
    /// its own, and the 38th attachment is still allowed where the 39th is
    /// not.
    #[test]
    fn wear_follows_the_references_gate() {
        assert!(wearable(WEARABLE), "an owned, movable prim may be worn");
        let refused = [
            (
                "a tree",
                WearFacts {
                    pcode: pcode::TREE,
                    ..WEARABLE
                },
            ),
            (
                "someone else's",
                WearFacts {
                    root_flags: FLAGS_OBJECT_MOVE,
                    ..WEARABLE
                },
            ),
            (
                "unmovable",
                WearFacts {
                    root_flags: FLAGS_OBJECT_YOU_OWNER,
                    ..WEARABLE
                },
            ),
            (
                "permanent",
                WearFacts {
                    root_flags: FLAGS_OBJECT_YOU_OWNER | FLAGS_OBJECT_MOVE | FLAGS_AFFECTS_NAVMESH,
                    ..WEARABLE
                },
            ),
            (
                "worn already",
                WearFacts {
                    attachment: true,
                    ..WEARABLE
                },
            ),
            (
                "sat on",
                WearFacts {
                    ridden: true,
                    ..WEARABLE
                },
            ),
            (
                "one past the limit",
                WearFacts {
                    worn: 38,
                    ..WEARABLE
                },
            ),
        ];
        for (what, facts) in refused {
            assert!(!wearable(facts), "{what} must not be wearable");
        }
    }

    /// The limit is the account's where the login gave one, else the
    /// region's, else the reference's 38.
    #[test]
    fn the_attachment_limit_prefers_the_account() {
        assert_eq!(AttachmentLimit::default().limit(), 38);
        let region = AttachmentLimit {
            account: None,
            region: Some(20),
        };
        assert_eq!(region.limit(), 20);
        let account = AttachmentLimit {
            account: Some(80),
            region: Some(20),
        };
        assert_eq!(account.limit(), 80);
    }

    /// Wear and every attach point are dark until the object may be worn,
    /// and lit once it may; the Attach sub-pies open either way, as their
    /// points decide.
    #[test]
    fn wear_and_the_attach_points_track_the_wear_gate() -> Result<(), TestError> {
        let more_plain = resolve_slots(&super::OBJECT_MORE_PIE, &PieConditions::default());
        assert!(!slot_at(&more_plain, Compass::NorthEast)?.enabled);
        assert!(slot_at(&more_plain, Compass::NorthWest)?.enabled);
        assert!(slot_at(&more_plain, Compass::West)?.enabled);
        let more_wearable = resolve_slots(
            &super::OBJECT_MORE_PIE,
            &PieConditions::new([TARGET_WEARABLE]),
        );
        let wear = slot_at(&more_wearable, Compass::NorthEast)?;
        assert_eq!(wear.outcome, SlotOutcome::Action("wear"));
        assert!(wear.enabled);

        let every_point: Vec<&str> = addresses(&OBJECT_PIE)
            .into_iter()
            .map(|(action, _address)| action)
            .filter(|action| action.starts_with("attach-point-"))
            .collect();
        assert_eq!(every_point.len(), 55, "the 55 points of avatar_lad.xml");
        for action in every_point {
            assert!(
                attach_point_of(action).is_some(),
                "{action} names no attachment point"
            );
        }
        let head = resolve_slots(
            &super::ATTACH_HEAD_PIE,
            &PieConditions::new([TARGET_WEARABLE]),
        );
        let skull = slot_at(&head, Compass::North)?;
        assert_eq!(skull.outcome, SlotOutcome::Action("attach-point-2"));
        assert!(skull.enabled);
        let dark = resolve_slots(&super::ATTACH_HEAD_PIE, &PieConditions::default());
        assert!(!slot_at(&dark, Compass::North)?.enabled);
        Ok(())
    }

    /// Every attachment point the reference's table defines is offered, and
    /// none twice.
    #[test]
    fn each_point_is_offered_once() {
        use std::collections::BTreeSet;
        let mut seen = BTreeSet::new();
        for (action, _address) in addresses(&OBJECT_PIE) {
            if let Some(point) = attach_point_of(action) {
                assert!(seen.insert(point.to_code()), "{action} is offered twice");
            }
        }
        let expected: BTreeSet<u8> = (1..=55).collect();
        assert_eq!(seen, expected);
    }
}
