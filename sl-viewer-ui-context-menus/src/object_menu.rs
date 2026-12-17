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
//! not have yet (pay, wear / attach, the script and pathfinding tools).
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
//! - **`Attach HUD >` is an empty sub-pie.** The reference fills it (and the
//!   plain attach points of `Attach >`) at runtime from the attachment-point
//!   list; until wearing exists they stay as declared — an empty sub-pie
//!   renders as a disabled slice — while the *static* `Ext. Skeleton >` tree
//!   under `Attach >` is reproduced in full as placeholders, pinning the Bento
//!   point addresses.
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
    Command, DeRezDestination, FolderType, MuteType, SlAgentParcel, SlCommand, SlEvent,
    SlSessionEvent, TransactionId, Uuid, Vector,
};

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
use crate::ui_element::UiAction;
use crate::world_api::DerenderKind;
use crate::world_api::EditTool;
pub use crate::world_api::FLAGS_HANDLE_TOUCH;
use crate::world_api::ObjectState;
use crate::world_api::SelfGroundSit;
use crate::world_api::{FLAGS_OBJECT_COPY, FLAGS_OBJECT_YOU_OWNER};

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
/// — enables Take, Delete and Return. Deliberately narrower than the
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
// The attach sub-pies: the runtime-filled HUD / plain attach point lists stay
// as declared (empty = disabled) until wearing exists; the static Bento
// "Ext. Skeleton" tree is reproduced in full, pinning its addresses.
// ---------------------------------------------------------------------------

/// The "Attach HUD >" sub-pie — runtime-filled in the reference, so declared
/// empty (which renders disabled) until attaching exists.
static ATTACH_HUD_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-attach-hud",
    entries: &[],
};

/// The deeper "More >" of the Bento attach tree.
static ATTACH_SKELETON_MORE_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-more",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-alt-r-ear",
                action: "attach-alt-right-ear",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-alt-r-eye",
                action: "attach-alt-right-eye",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::North,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-tongue",
                action: "attach-tongue",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::NorthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-alt-l-eye",
                action: "attach-alt-left-eye",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::West,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-alt-l-ear",
                action: "attach-alt-left-ear",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::SouthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-l-ring-finger",
                action: "attach-left-ring-finger",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::South,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-jaw",
                action: "attach-jaw",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::SouthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-r-ring-finger",
                action: "attach-right-ring-finger",
                when: Some(UNIMPLEMENTED),
            }),
        },
    ],
};

/// The "Ext. Skeleton >" (Bento attach points) sub-pie of "Attach >".
static ATTACH_SKELETON_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-ext-skeleton",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-right-wing",
                action: "attach-right-wing",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-groin",
                action: "attach-groin",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::North,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-tail-base",
                action: "attach-tail-base",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::NorthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-tail-tip",
                action: "attach-tail-tip",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::West,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-left-wing",
                action: "attach-left-wing",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::SouthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-l-hind-foot",
                action: "attach-left-hind-foot",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::South,
            content: PieContent::SubPie(&ATTACH_SKELETON_MORE_PIE),
        },
        PieEntry {
            at: Compass::SouthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-r-hind-foot",
                action: "attach-right-hind-foot",
                when: Some(UNIMPLEMENTED),
            }),
        },
    ],
};

/// The "Attach >" sub-pie: the reference fills the plain attach points at
/// runtime (deferred with wearing); its static Bento tree is declared.
static ATTACH_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-attach",
    entries: &[PieEntry {
        at: Compass::East,
        content: PieContent::SubPie(&ATTACH_SKELETON_PIE),
    }],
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
                when: Some(UNIMPLEMENTED),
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
                when: Some(TARGET_OWNED),
            }),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-object-wear",
                action: "wear",
                when: Some(UNIMPLEMENTED),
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
                when: Some(TARGET_OWNED),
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
                // Unconditional: the reference gates this on `EnableEdit`
                // (`enable_object_edit`), which asks whether the *selection* is
                // editable — a question a slice whose whole purpose is to start
                // building with nothing selected cannot usefully answer. What
                // actually bounds a rez is the parcel's build rights, which the
                // simulator enforces on the `ObjectAdd` and which this viewer
                // does not model client-side yet.
                when: None,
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
                when: Some(UNIMPLEMENTED),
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
                // Unconditional, like the reference: editing a no-modify
                // object still opens the tools (the sim rejects what it must).
                when: None,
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
            .add_message::<OpenObjectMenu>()
            .add_systems(
                Update,
                (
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

/// Turn a resolved object pick into an open pie: snapshot the conditions from
/// the object's flags and the seated state, stash the target, and fire the
/// properties-family request whose reply names the object (for Mute).
fn open_object_menu(
    mut requests: MessageReader<OpenObjectMenu>,
    parcel: Res<SlAgentParcel>,
    ground_sit: Res<SelfGroundSit>,
    mut target: ResMut<ObjectMenuTarget>,
    mut pies: MessageWriter<OpenPieMenu>,
    mut commands: MessageWriter<SlCommand>,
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
        if flags & FLAGS_HANDLE_TOUCH != 0 {
            conditions.push(TARGET_TOUCHABLE);
        }
        if flags & FLAGS_OBJECT_YOU_OWNER != 0 {
            conditions.push(TARGET_OWNED);
        }
        if flags & FLAGS_OBJECT_COPY != 0 {
            conditions.push(TARGET_COPYABLE);
        }
        // Exactly one of sitting / standing holds, resolving the Sit Here /
        // Stand Up chain. Sitting is an object-sit (`seated_on`) or the
        // viewer-tracked ground sit, as in `crate::avatar_menu`.
        let sitting = parcel.seated_on.is_some() || ground_sit.sitting;
        conditions.push(if sitting { SELF_SITTING } else { SELF_STANDING });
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
        if properties.object_id != root || !sl_viewer_edit::buy_object::for_sale(properties) {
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
    model: ObjectMenuModel,
    seats: SeatPoses,
    out: ObjectMenuOut,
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
    } = out;
    for action in actions.read() {
        if action.element != OBJECT_MENU_ELEMENT {
            continue;
        }
        let Some(hit) = &target.hit else {
            continue;
        };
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
        OBJECT_PIE, TAKE_PIE, TARGET_COPYABLE, TARGET_FOR_SALE, TARGET_OWNED, TARGET_TOUCHABLE,
    };
    use crate::avatar_menu::{SELF_SITTING, SELF_STANDING};
    use crate::menu::UNIMPLEMENTED;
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
            ("attach-right-wing", vec![South, West, East, East]),
            ("attach-groin", vec![South, West, East, NorthEast]),
            ("attach-tail-base", vec![South, West, East, North]),
            ("attach-tail-tip", vec![South, West, East, NorthWest]),
            ("attach-left-wing", vec![South, West, East, West]),
            ("attach-left-hind-foot", vec![South, West, East, SouthWest]),
            ("attach-alt-right-ear", vec![South, West, East, South, East]),
            (
                "attach-alt-right-eye",
                vec![South, West, East, South, NorthEast],
            ),
            ("attach-tongue", vec![South, West, East, South, North]),
            (
                "attach-alt-left-eye",
                vec![South, West, East, South, NorthWest],
            ),
            ("attach-alt-left-ear", vec![South, West, East, South, West]),
            (
                "attach-left-ring-finger",
                vec![South, West, East, South, SouthWest],
            ),
            ("attach-jaw", vec![South, West, East, South, South]),
            (
                "attach-right-ring-finger",
                vec![South, West, East, South, SouthEast],
            ),
            ("attach-right-hind-foot", vec![South, West, East, SouthEast]),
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
        assert!(
            !slot_at(&plain, Compass::SouthWest)?.enabled,
            "Pay is a placeholder and must read disabled until it is wired"
        );
        // Create is wired (viewer-build-tools-default-to-create) and
        // unconditional: the reference gates it on whether the *selection* is
        // editable, which says nothing about a slice whose purpose is to build
        // with nothing selected.
        assert!(
            slot_at(&plain, Compass::NorthEast)?.enabled,
            "Create is wired and must read enabled with no conditions held"
        );
        // Edit is wired (viewer-object-edit-floater-shell) and unconditional,
        // like the reference: it opens the build tools on any object.
        assert!(
            slot_at(&plain, Compass::SouthEast)?.enabled,
            "Edit is wired and must read enabled with no conditions held"
        );
        // Open is wired (viewer-prim-inventory-editing) and unconditional, like
        // the reference: it opens the Object Contents floater on any object.
        assert!(
            slot_at(&plain, Compass::East)?.enabled,
            "Open is wired and must read enabled with no conditions held"
        );
        // The proof that the sentinel is what disables the remaining placeholders:
        // hold it, and they light up. The live viewer never does this.
        let held = resolve_slots(&OBJECT_PIE, &PieConditions::new([UNIMPLEMENTED]));
        assert!(
            slot_at(&held, Compass::SouthWest)?.enabled,
            "holding the sentinel proves it is the only thing gating the placeholder"
        );
        // The empty (runtime-filled) Attach HUD sub-pie renders disabled.
        let more = resolve_slots(&super::OBJECT_MORE_PIE, &PieConditions::default());
        let attach_hud = slot_at(&more, Compass::NorthWest)?;
        assert!(
            !attach_hud.enabled,
            "an empty runtime-filled sub-pie must read disabled"
        );
        Ok(())
    }
}
