//! The own avatar's **Take Off ▸ Detach ▸** and **Detach HUD ▸** pies: one
//! slice per attachment point, which takes off everything on it
//! ([`sl_viewer_inventory::detach_attachments`]).
//!
//! The reference builds both at login (`LLVOAvatarSelf::buildMenus`) from the
//! same attachment points, groups and slots as the object pie's Attach pies
//! ([`crate::object_menu`]), so a point is at the same place in either. Every
//! point is listed, the empty ones greyed (`Attachment.PointFilled`).

use crate::pie_menu::{Compass, PieAction, PieContent, PieEntry, PieMenuDef};

/// One attachment point's slice. Its action is also the condition that
/// something on the point can come off. The key comes first, where the
/// viewer's i18n key check reads it (`detach_point(`).
const fn detach_point(label_key: &'static str, at: Compass, action: &'static str) -> PieEntry {
    PieEntry {
        at,
        content: PieContent::Action(PieAction {
            label_key,
            action,
            when: Some(action),
        }),
    }
}

/// The "Detach HUD >" sub-pie: the eight HUD points, in id order.
pub(crate) static DETACH_HUD_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-avatar-detach-hud",
    entries: &[
        detach_point("pie-object-center-2", Compass::East, "detach-point-31"),
        detach_point(
            "pie-object-top-right",
            Compass::NorthEast,
            "detach-point-32",
        ),
        detach_point("pie-object-top", Compass::North, "detach-point-33"),
        detach_point("pie-object-top-left", Compass::NorthWest, "detach-point-34"),
        detach_point("pie-object-center", Compass::West, "detach-point-35"),
        detach_point(
            "pie-object-bottom-left",
            Compass::SouthWest,
            "detach-point-36",
        ),
        detach_point("pie-object-bottom", Compass::South, "detach-point-37"),
        detach_point(
            "pie-object-bottom-right",
            Compass::SouthEast,
            "detach-point-38",
        ),
    ],
};

/// The deeper "More >" of the Bento points.
static DETACH_SKELETON_MORE_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-more",
    entries: &[
        detach_point("pie-object-alt-r-ear", Compass::East, "detach-point-49"),
        detach_point(
            "pie-object-alt-r-eye",
            Compass::NorthEast,
            "detach-point-51",
        ),
        detach_point("pie-object-tongue", Compass::North, "detach-point-52"),
        detach_point(
            "pie-object-alt-l-eye",
            Compass::NorthWest,
            "detach-point-50",
        ),
        detach_point("pie-object-alt-l-ear", Compass::West, "detach-point-48"),
        detach_point(
            "pie-object-l-ring-finger",
            Compass::SouthWest,
            "detach-point-41",
        ),
        detach_point("pie-object-jaw", Compass::South, "detach-point-47"),
        detach_point(
            "pie-object-r-ring-finger",
            Compass::SouthEast,
            "detach-point-42",
        ),
    ],
};

/// The "Ext. Skeleton >" (Bento points) sub-pie of "Detach >".
static DETACH_SKELETON_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-ext-skeleton",
    entries: &[
        detach_point("pie-object-right-wing", Compass::East, "detach-point-46"),
        detach_point("pie-object-groin", Compass::NorthEast, "detach-point-53"),
        detach_point("pie-object-tail-base", Compass::North, "detach-point-43"),
        detach_point("pie-object-tail-tip", Compass::NorthWest, "detach-point-44"),
        detach_point("pie-object-left-wing", Compass::West, "detach-point-45"),
        detach_point(
            "pie-object-l-hind-foot",
            Compass::SouthWest,
            "detach-point-54",
        ),
        PieEntry {
            at: Compass::South,
            content: PieContent::SubPie(&DETACH_SKELETON_MORE_PIE),
        },
        detach_point(
            "pie-object-r-hind-foot",
            Compass::SouthEast,
            "detach-point-55",
        ),
    ],
};

/// The "Right Arm >" sub-pie (group 1).
static DETACH_RIGHT_ARM_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-right-arm",
    entries: &[
        detach_point("pie-object-right-shoulder", Compass::East, "detach-point-4"),
        detach_point(
            "pie-object-r-upper-arm",
            Compass::NorthEast,
            "detach-point-18",
        ),
        detach_point("pie-object-r-forearm", Compass::North, "detach-point-19"),
        detach_point(
            "pie-object-right-hand",
            Compass::NorthWest,
            "detach-point-6",
        ),
    ],
};

/// The "Head >" sub-pie (group 2).
static DETACH_HEAD_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-head",
    entries: &[
        detach_point("pie-object-right-ear", Compass::East, "detach-point-14"),
        detach_point(
            "pie-object-right-eyeball",
            Compass::NorthEast,
            "detach-point-16",
        ),
        detach_point("pie-object-skull", Compass::North, "detach-point-2"),
        detach_point(
            "pie-object-left-eyeball",
            Compass::NorthWest,
            "detach-point-15",
        ),
        detach_point("pie-object-left-ear", Compass::West, "detach-point-13"),
        detach_point("pie-object-nose", Compass::SouthWest, "detach-point-17"),
        detach_point("pie-object-mouth", Compass::South, "detach-point-11"),
        detach_point("pie-object-chin", Compass::SouthEast, "detach-point-12"),
    ],
};

/// The "Left Arm >" sub-pie (group 3).
static DETACH_LEFT_ARM_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-left-arm",
    entries: &[
        detach_point("pie-object-left-shoulder", Compass::East, "detach-point-3"),
        detach_point(
            "pie-object-l-upper-arm",
            Compass::NorthEast,
            "detach-point-20",
        ),
        detach_point("pie-object-l-forearm", Compass::North, "detach-point-21"),
        detach_point("pie-object-left-hand", Compass::NorthWest, "detach-point-5"),
    ],
};

/// The "Left Leg >" sub-pie (group 5).
static DETACH_LEFT_LEG_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-left-leg",
    entries: &[
        detach_point("pie-object-left-hip", Compass::East, "detach-point-25"),
        detach_point(
            "pie-object-l-upper-leg",
            Compass::NorthEast,
            "detach-point-26",
        ),
        detach_point("pie-object-l-lower-leg", Compass::North, "detach-point-27"),
        detach_point("pie-object-left-foot", Compass::NorthWest, "detach-point-7"),
    ],
};

/// The "Torso >" sub-pie (group 6).
static DETACH_TORSO_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-torso",
    entries: &[
        detach_point("pie-object-avatar-center", Compass::East, "detach-point-40"),
        detach_point(
            "pie-object-right-pec",
            Compass::NorthEast,
            "detach-point-30",
        ),
        detach_point("pie-object-chest", Compass::North, "detach-point-1"),
        detach_point("pie-object-left-pec", Compass::NorthWest, "detach-point-29"),
        detach_point("pie-object-neck", Compass::West, "detach-point-39"),
        detach_point("pie-object-stomach", Compass::SouthWest, "detach-point-28"),
        detach_point("pie-object-pelvis", Compass::South, "detach-point-10"),
        detach_point("pie-object-spine", Compass::SouthEast, "detach-point-9"),
    ],
};

/// The "Right Leg >" sub-pie (group 7).
static DETACH_RIGHT_LEG_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-object-right-leg",
    entries: &[
        detach_point("pie-object-right-hip", Compass::East, "detach-point-22"),
        detach_point(
            "pie-object-r-upper-leg",
            Compass::NorthEast,
            "detach-point-23",
        ),
        detach_point("pie-object-r-lower-leg", Compass::North, "detach-point-24"),
        detach_point(
            "pie-object-right-foot",
            Compass::NorthWest,
            "detach-point-8",
        ),
    ],
};

/// The "Detach >" sub-pie: the Bento points, then one sub-pie per body group
/// at the group's slot. West, group 4, is the reference's separator: empty.
pub(crate) static DETACH_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-avatar-detach",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::SubPie(&DETACH_SKELETON_PIE),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::SubPie(&DETACH_RIGHT_ARM_PIE),
        },
        PieEntry {
            at: Compass::North,
            content: PieContent::SubPie(&DETACH_HEAD_PIE),
        },
        PieEntry {
            at: Compass::NorthWest,
            content: PieContent::SubPie(&DETACH_LEFT_ARM_PIE),
        },
        PieEntry {
            at: Compass::SouthWest,
            content: PieContent::SubPie(&DETACH_LEFT_LEG_PIE),
        },
        PieEntry {
            at: Compass::South,
            content: PieContent::SubPie(&DETACH_TORSO_PIE),
        },
        PieEntry {
            at: Compass::SouthEast,
            content: PieContent::SubPie(&DETACH_RIGHT_LEG_PIE),
        },
    ],
};
