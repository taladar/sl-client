//! The Avatar ▸ **Take Off** submenu: HUD ▸ and Detach ▸, which take off what
//! is on one attachment point, and Detach All
//! ([`sl_viewer_inventory::detach_attachments`]).
//!
//! The reference fills "Avatar Detach HUD" and "Avatar Detach" at login
//! (`LLVOAvatarSelf::buildMenus`) with every attachment point, the empty ones
//! greyed: the body's by group and pie slice, the HUD's by id. The points never
//! change, so they are declared here in that order. Its Clothes ▸ submenu is
//! not here yet.

use sl_viewer_inventory::detach_attachments::DETACH_ALL;

use crate::menu::{MenuCommand, MenuDef, MenuItemDef};

/// One attachment point's entry. Its action is also the condition that
/// something on the point can come off. The key comes first, where the i18n key
/// check reads it (`detach_point(`).
const fn detach_point(label_key: &'static str, action: &'static str) -> MenuItemDef {
    MenuItemDef::Command(MenuCommand::new(label_key, action).enabled_when(action))
}

/// Take Off ▸ HUD: the screen's points.
static DETACH_HUD_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-detach-hud",
    items: &[
        detach_point("menu-bar-detach-center-2", "detach-point-31"),
        detach_point("menu-bar-detach-top-right", "detach-point-32"),
        detach_point("menu-bar-detach-top", "detach-point-33"),
        detach_point("menu-bar-detach-top-left", "detach-point-34"),
        detach_point("menu-bar-detach-center", "detach-point-35"),
        detach_point("menu-bar-detach-bottom-left", "detach-point-36"),
        detach_point("menu-bar-detach-bottom", "detach-point-37"),
        detach_point("menu-bar-detach-bottom-right", "detach-point-38"),
    ],
};

/// Take Off ▸ Detach ▸ Right Arm.
static DETACH_RIGHT_ARM_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-detach-right-arm",
    items: &[
        detach_point("menu-bar-detach-right-shoulder", "detach-point-4"),
        detach_point("menu-bar-detach-r-upper-arm", "detach-point-18"),
        detach_point("menu-bar-detach-r-forearm", "detach-point-19"),
        detach_point("menu-bar-detach-right-hand", "detach-point-6"),
    ],
};

/// Take Off ▸ Detach ▸ Head.
static DETACH_HEAD_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-detach-head",
    items: &[
        detach_point("menu-bar-detach-right-ear", "detach-point-14"),
        detach_point("menu-bar-detach-right-eyeball", "detach-point-16"),
        detach_point("menu-bar-detach-skull", "detach-point-2"),
        detach_point("menu-bar-detach-left-eyeball", "detach-point-15"),
        detach_point("menu-bar-detach-left-ear", "detach-point-13"),
        detach_point("menu-bar-detach-nose", "detach-point-17"),
        detach_point("menu-bar-detach-mouth", "detach-point-11"),
        detach_point("menu-bar-detach-chin", "detach-point-12"),
    ],
};

/// Take Off ▸ Detach ▸ Left Arm.
static DETACH_LEFT_ARM_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-detach-left-arm",
    items: &[
        detach_point("menu-bar-detach-left-shoulder", "detach-point-3"),
        detach_point("menu-bar-detach-l-upper-arm", "detach-point-20"),
        detach_point("menu-bar-detach-l-forearm", "detach-point-21"),
        detach_point("menu-bar-detach-left-hand", "detach-point-5"),
    ],
};

/// Take Off ▸ Detach ▸ Left Leg.
static DETACH_LEFT_LEG_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-detach-left-leg",
    items: &[
        detach_point("menu-bar-detach-left-hip", "detach-point-25"),
        detach_point("menu-bar-detach-l-upper-leg", "detach-point-26"),
        detach_point("menu-bar-detach-l-lower-leg", "detach-point-27"),
        detach_point("menu-bar-detach-left-foot", "detach-point-7"),
    ],
};

/// Take Off ▸ Detach ▸ Torso.
static DETACH_TORSO_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-detach-torso",
    items: &[
        detach_point("menu-bar-detach-avatar-center", "detach-point-40"),
        detach_point("menu-bar-detach-right-pec", "detach-point-30"),
        detach_point("menu-bar-detach-chest", "detach-point-1"),
        detach_point("menu-bar-detach-left-pec", "detach-point-29"),
        detach_point("menu-bar-detach-neck", "detach-point-39"),
        detach_point("menu-bar-detach-stomach", "detach-point-28"),
        detach_point("menu-bar-detach-pelvis", "detach-point-10"),
        detach_point("menu-bar-detach-spine", "detach-point-9"),
    ],
};

/// Take Off ▸ Detach ▸ Right Leg.
static DETACH_RIGHT_LEG_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-detach-right-leg",
    items: &[
        detach_point("menu-bar-detach-right-hip", "detach-point-22"),
        detach_point("menu-bar-detach-r-upper-leg", "detach-point-23"),
        detach_point("menu-bar-detach-r-lower-leg", "detach-point-24"),
        detach_point("menu-bar-detach-right-foot", "detach-point-8"),
    ],
};

/// Take Off ▸ Detach ▸ Enhanced Skeleton: the Bento points.
static DETACH_SKELETON_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-detach-enhanced-skeleton",
    items: &[
        detach_point("menu-bar-detach-left-ring-finger", "detach-point-41"),
        detach_point("menu-bar-detach-right-ring-finger", "detach-point-42"),
        detach_point("menu-bar-detach-tail-base", "detach-point-43"),
        detach_point("menu-bar-detach-tail-tip", "detach-point-44"),
        detach_point("menu-bar-detach-left-wing", "detach-point-45"),
        detach_point("menu-bar-detach-right-wing", "detach-point-46"),
        detach_point("menu-bar-detach-jaw", "detach-point-47"),
        detach_point("menu-bar-detach-alt-left-ear", "detach-point-48"),
        detach_point("menu-bar-detach-alt-right-ear", "detach-point-49"),
        detach_point("menu-bar-detach-alt-left-eye", "detach-point-50"),
        detach_point("menu-bar-detach-alt-right-eye", "detach-point-51"),
        detach_point("menu-bar-detach-tongue", "detach-point-52"),
        detach_point("menu-bar-detach-groin", "detach-point-53"),
        detach_point("menu-bar-detach-left-hind-foot", "detach-point-54"),
        detach_point("menu-bar-detach-right-hind-foot", "detach-point-55"),
    ],
};

/// Take Off ▸ Detach: the body's points by group.
static DETACH_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-detach",
    items: &[
        MenuItemDef::Submenu(&DETACH_RIGHT_ARM_MENU),
        MenuItemDef::Submenu(&DETACH_HEAD_MENU),
        MenuItemDef::Submenu(&DETACH_LEFT_ARM_MENU),
        MenuItemDef::Submenu(&DETACH_LEFT_LEG_MENU),
        MenuItemDef::Submenu(&DETACH_TORSO_MENU),
        MenuItemDef::Submenu(&DETACH_RIGHT_LEG_MENU),
        MenuItemDef::Submenu(&DETACH_SKELETON_MENU),
    ],
};

/// Avatar ▸ Take Off.
pub(crate) static TAKE_OFF_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-take-off",
    items: &[
        MenuItemDef::Submenu(&DETACH_HUD_MENU),
        MenuItemDef::Submenu(&DETACH_MENU),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-detach-all", DETACH_ALL).enabled_when(DETACH_ALL),
        ),
    ],
};

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use pretty_assertions::assert_eq;
    use sl_viewer_inventory::detach_attachments::{DETACH_ALL, DETACH_POINTS};

    use super::TAKE_OFF_MENU;

    /// Every attachment point is in the menu, once, beside Detach All.
    #[test]
    fn the_menu_has_every_point_once() {
        let actions: Vec<&str> = crate::menu::action_paths(&TAKE_OFF_MENU)
            .into_iter()
            .map(|(_path, action)| action)
            .collect();
        let expected: BTreeSet<&str> = DETACH_POINTS.into_iter().chain([DETACH_ALL]).collect();
        assert_eq!(actions.len(), expected.len());
        assert_eq!(actions.into_iter().collect::<BTreeSet<_>>(), expected);
    }
}
