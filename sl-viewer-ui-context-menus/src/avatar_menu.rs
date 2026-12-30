//! The **avatar** context / pie menu (`viewer-avatar-context-menu`): the entry
//! trees offered when an avatar is the pick target, and the dispatch of each.
//!
//! This is the *entries*, not the widget — the radial widget itself is
//! [`crate::pie_menu`], and this module only declares two [`PieMenuDef`]s and the
//! systems that open and act on them. The reference viewer has a **distinct pie
//! per pick target** (`menu_pie_avatar_self.xml` vs `menu_pie_avatar_other.xml`),
//! and so do we: [`AVATAR_SELF_PIE`] for your own avatar, [`AVATAR_OTHER_PIE`] for
//! anyone else. Which one opens is chosen at pick time by comparing the picked
//! agent to [`SlIdentity::agent_id`](sl_client_bevy::SlIdentity).
//!
//! # What is wired, and what is a disabled placeholder
//!
//! The reference offers many avatar actions; most of them are features this
//! viewer does not have yet (an abuse report, outfit editing). Those are
//! declared **in their reference compass positions but disabled** — a slice you can see and aim at but
//! not pick, so the menu's shape (the muscle memory) is laid down now and the
//! slices light up as the features land. A disabled slice is one whose `when`
//! names [`UNIMPLEMENTED`], a condition that is never supplied, so it always reads
//! faded. When the feature behind it exists, its `when` changes to a real
//! condition (or `None`) in one deliberate edit — the address never moves.
//!
//! The handful that already have a home in this viewer are wired for real:
//!
//! - **IM** (other) → opens a one-to-one conversation tab
//!   ([`crate::intents::OpenConversation`]), exactly as the People list's IM
//!   action does.
//! - **Stand Up / Sit Down** (self) → [`Command::Stand`] / [`Command::SitOnGround`],
//!   each enabled only in the state where it makes sense (you cannot stand up
//!   unless you are sitting), gated on [`SELF_SITTING`] / [`SELF_STANDING`].
//! - **Mute** (other) → a guarded [`crate::intents::RequestBlock`] for the picked
//!   agent.
//! - **Add as Friend** (other) → a prompted
//!   [`crate::intents::RequestFriendship`] for the picked agent (the dialog
//!   that asks for the offer's message, `sl_viewer_people::add_friend`),
//!   disabled via [`TARGET_NOT_FRIEND`] when the agent already is a friend,
//!   matching the reference's `on_enable`.
//! - **Freeze / Eject** (other) → a prompted
//!   [`crate::intents::RequestModeration`] for the picked agent, live while
//!   the agent has the right over the land they stand on
//!   ([`sl_viewer_map::moderation`]).
//! - **Profile** (self and other) → opens the avatar profile floater
//!   ([`crate::intents::OpenAvatarProfile`]).
//! - **More ▸ Derender ▸ Blacklist / Temporary** (other) → a guarded
//!   [`crate::derender::RequestDerender`] for the picked agent: this viewer
//!   stops drawing them (and, through the scene mirror's suppression index,
//!   their attachments), permanently or for the session.
//!
//! # Where we depart from the reference, on purpose
//!
//! The reference pies do not fit our widget one-to-one, and two departures are
//! worth stating because they are deliberate, not oversights:
//!
//! - **Eight slots, not nine.** The reference self pie has *nine* top-level
//!   slices (it lets the ring overflow); ours is a hard eight ([`crate::pie_menu::PIE_SLICES`]).
//!   The ninth reference slice is `Textures` (a debug texture dump), which we fold
//!   into the `Appearance >` sub-pie next to the other debug entries, so all eight
//!   compass positions still match the reference exactly.
//! - **No `More >`.** The reference leans on nameless `More >` overflow pies
//!   several levels deep; [`crate::pie_menu`] rules those out by construction (a
//!   sub-pie's label is not optional). Where the reference's first level is itself
//!   named `More >` (the "other" avatar pie's south slice), we keep the slice in
//!   its reference position but populate it from the reference's *own* first level
//!   of that overflow, and stop there — the deep debug tails (impostor
//!   display modes, the nested clothing overflow) are left for later rather than reproduced as dozens of dead slices.
//!
//! # How a pick reaches here
//!
//! Picking is deliberately reusable: every pickable piece of an avatar — the
//! placeholder sphere, each rigged body part, each worn rigged submesh, and the
//! floating name tag — carries [`crate::world_api::AvatarPickTarget`] with the
//! avatar's agent id. `request_avatar_menu_on_right_click` resolves a
//! right-click through the **GPU ID-buffer pick** ([`crate::gpu_pick`])
//! against exactly what is drawn — the avatar's GPU-posed pixels, an object
//! face, or bare terrain — resolved a frame later by
//! [`resolve_right_click_pick`]. The name tag answers through the same pick,
//! mirroring the reference's "name tag or the avatar itself": the pick weighs
//! the tag's rect test
//! ([`sl_viewer_world_objects::name_tag_billboard::NameTagHitTest`] — tags
//! are world-space billboard meshes the ID target does not draw) against the
//! drawn hit, so a tag resolves to its avatar for every world pick, not only
//! this menu's.
//!
//! Reference (Firestorm, read-only): `menu_pie_avatar_self.xml`,
//! `menu_pie_avatar_other.xml` (the compass positions), and
//! `newview/llviewermenu.cpp` (the action handlers).

use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::picking::hover::HoverMap;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use sl_client_bevy::{AgentKey, Command, MuteType, SlAgentParcel, SlCommand};

use crate::attachment_menu::{ATTACHMENT_MENU_ELEMENT, OpenAttachmentMenu};
use crate::avatars::RefetchAvatarTextures;
use crate::derender::RequestDerender;
use crate::gpu_pick::{GpuPickResolved, GpuPicker, PickPurpose, PickResolution};
use crate::hud_pick::HudRayCast;
use crate::input_action::Action;
use crate::intents::OpenAvatarProfile;
use crate::intents::RequestBlock;
use crate::intents::RequestFriendship;
use crate::intents::{ConversationKey, OpenConversation};
use crate::land_menu::OpenLandMenu;
use crate::menu::UNIMPLEMENTED;
use crate::menu_params::MenuConditionFacts;
use crate::object_menu::OpenObjectMenu;
use crate::objects::ObjectPicker;
use crate::pie_menu::{Compass, OpenPieMenu, PieAction, PieContent, PieEntry, PieMenuDef};
use crate::ui_element::UiAction;
use crate::ui_font::UiFont;
use crate::world_api::AvatarState;
use crate::world_api::DerenderKind;
use crate::world_api::SelfGroundSit;
use crate::world_api::pointer_over_blocking_ui;
use crate::world_api::rlv_gate::RlvGate;
use crate::world_api::targeted_ray_cast::TargetedRayCast;
use sl_viewer_inventory::detach_attachments::{DETACH_ALL, DetachAttachments};
use sl_viewer_map::moderation::{COND_MODERATE_LAND, action_named};

/// The `element` both avatar pies attribute their [`UiAction`]s to.
///
/// One tag for self *and* other: the two pies never overlap in the actions they
/// declare (self has Stand / Sit, other has IM / Mute), and the picked agent —
/// the only thing a handler needs beyond the action name — is carried out of band
/// in [`AvatarMenuTarget`], not baked into the tag.
pub const AVATAR_MENU_ELEMENT: &str = "avatar-menu";

// ---------------------------------------------------------------------------
// The condition vocabulary. Every name here is a compile-time constant; the set
// that *holds* is built at open time from world / session state.
// ---------------------------------------------------------------------------

/// Holds when the local avatar is **sitting** — enables self "Stand Up".
pub const SELF_SITTING: &str = "self-sitting";

/// Holds when the local avatar is **standing** — enables self "Sit Down".
pub const SELF_STANDING: &str = "self-standing";

/// Holds when the picked agent is **not already a friend** — enables "Add as
/// Friend", matching the reference's `Avatar.EnableAddFriend`.
pub const TARGET_NOT_FRIEND: &str = "target-not-friend";

/// Holds when RLV's `@shownames` lets the user see who the picked agent is —
/// enables the slices that would say or act on it: Profile, IM, Add to Set and
/// the alias (the reference's `RLV.CanShowName` on
/// `menu_pie_avatar_other.xml`).
pub const TARGET_NAME_SHOWN: &str = "target-name-shown";

/// Holds when the picked agent may be paid: RLV shows who they are and its
/// `@pay` does not forbid paying residents — enables Pay, the reference's
/// `EnablePayAvatar` (`canShowName` and `canPayAvatar`).
pub const TARGET_PAYABLE: &str = "target-payable";

/// Holds when the picked agent stands near enough to turn towards — enables
/// Face Towards, the reference's `Avatar.CanFaceTowards`.
pub const TARGET_FACEABLE: &str = "target-faceable";

/// Holds where the region takes a hover height — enables Hover Height, the
/// reference's `Edit.EnableHoverHeight`.
pub const HOVER_HEIGHT_TAKEN: &str = "hover-height-taken";

/// Holds when the picked agent is **not** already pinned to "always draw in
/// full" — enables More ▸ Render ▸ Fully.
pub const TARGET_RENDER_NOT_FULLY: &str = "target-render-not-fully";

/// Holds when the picked agent is **not** already pinned to "never draw in
/// full" — enables More ▸ Render ▸ Never.
pub const TARGET_RENDER_NOT_NEVER: &str = "target-render-not-never";

/// Holds when the picked agent **has** a standing render exception — enables
/// More ▸ Render ▸ Normally, which clears it. The reference shows the three as
/// check items; a pie slice cannot carry a tick, so the decision already in
/// force is the one shown greyed out.
pub const TARGET_RENDER_EXCEPTED: &str = "target-render-excepted";

/// The render conditions that hold for an agent whose standing exception is
/// `setting` — every slice of the Render sub-pie except the one already in
/// force.
#[must_use]
pub fn render_pie_conditions(
    setting: crate::avatar_complexity::RenderOverride,
) -> Vec<&'static str> {
    use crate::avatar_complexity::RenderOverride;
    let mut conditions = Vec::new();
    if setting != RenderOverride::AlwaysFull {
        conditions.push(TARGET_RENDER_NOT_FULLY);
    }
    if setting != RenderOverride::Never {
        conditions.push(TARGET_RENDER_NOT_NEVER);
    }
    if setting != RenderOverride::Normal {
        conditions.push(TARGET_RENDER_EXCEPTED);
    }
    conditions
}

// ---------------------------------------------------------------------------
// The "other avatar" pie. Top level matches menu_pie_avatar_other.xml exactly:
// Profile, Mute>, Go to, Report, Add>, Pay, More>, IM (reference slots 0..7 →
// compass East..SouthEast).
// ---------------------------------------------------------------------------

/// The "Mute >" sub-pie of the other-avatar pie (reference slot 1 / north-east),
/// shared verbatim by the attachment-other pie ([`crate::attachment_menu`]).
pub static OTHER_MUTE_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-avatar-mute",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-mute",
                action: "mute",
                when: None,
            }),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-mute-particle-owner",
                action: "mute-particles",
                when: Some(UNIMPLEMENTED),
            }),
        },
    ],
};

/// The "Add >" sub-pie of the other-avatar pie (reference slot 4 / west).
static OTHER_ADD_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-avatar-add",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-add-as-friend",
                action: "add-friend",
                when: Some(TARGET_NOT_FRIEND),
            }),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-add-to-set",
                action: "add-to-set",
                when: Some(TARGET_NAME_SHOWN),
            }),
        },
        // A **deliberate addition**: the reference reaches its pseudonyms only
        // from the Contact Sets panel, but naming someone is something you do
        // when you are looking at them, and the pie is where that is done. It
        // sits beside Add to Set because both write the same store.
        PieEntry {
            at: Compass::North,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-set-alias",
                action: "set-alias",
                when: Some(TARGET_NAME_SHOWN),
            }),
        },
    ],
};

/// The nested "More >" of the other-avatar `More >` sub-pie (reference slot 5 /
/// south-west of the first `More >`), which is where the reference buries the
/// per-avatar debug actions. Populated from the reference's own level up to
/// **Reset >**; Tex Refresh (the manual bake re-fetch), Textures (the Avatar
/// Textures window) and the Reset sub-pie (shared with the self pie,
/// [`SELF_RESET_PIE`]) are wired, Script Info / Call / Zoom In keep their
/// reference addresses as disabled placeholders, and the reference's later
/// Dump XML / Display tails are deferred (see the module doc's "stop there"
/// rule).
static OTHER_MORE_MORE_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-avatar-more",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-textures",
                action: "textures",
                when: None,
            }),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-script-info",
                action: "script-info",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::North,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-call",
                action: "call",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::NorthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-zoom-in",
                action: "zoom-in",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::West,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-tex-refresh",
                action: "tex-refresh",
                when: None,
            }),
        },
        PieEntry {
            at: Compass::SouthWest,
            content: PieContent::SubPie(&SELF_RESET_PIE),
        },
    ],
};

/// The "More >" sub-pie of the other-avatar pie (reference slot 6 / south).
///
/// Populated from the reference `More >`'s own first level (Freeze, Give Card,
/// Invite to Group, Face towards, Eject, and its nested `More >` at south-west);
/// the reference's deeper derender tails are deferred rather than reproduced as
/// dead slices (see the module doc).
static OTHER_MORE_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-avatar-more",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-freeze",
                action: "freeze",
                when: Some(COND_MODERATE_LAND),
            }),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-give-card",
                action: "give-card",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::North,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-invite-to-group",
                action: "invite-to-group",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::NorthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-face-towards",
                action: "face-towards",
                when: Some(TARGET_FACEABLE),
            }),
        },
        PieEntry {
            at: Compass::West,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-eject",
                action: "eject",
                when: Some(COND_MODERATE_LAND),
            }),
        },
        PieEntry {
            at: Compass::SouthWest,
            content: PieContent::SubPie(&OTHER_MORE_MORE_PIE),
        },
        PieEntry {
            at: Compass::SouthEast,
            content: PieContent::SubPie(&OTHER_DERENDER_PIE),
        },
        PieEntry {
            at: Compass::South,
            content: PieContent::SubPie(&OTHER_RENDER_PIE),
        },
    ],
};

/// The "Render >" sub-pie of the other-avatar `More >`
/// (`viewer-avatar-complexity-limit`): this avatar's standing exception to the
/// automatic complexity limit — always draw them in full whatever they cost,
/// never draw them in full, or go back to letting the limit decide.
///
/// The reference offers the same three as check items in the avatar context
/// menu (`AlwaysRenderFully` / `DoNotRender` / `RenderNormally`). A pick is a
/// standing decision about that person, persisted per account by
/// [`crate::avatar_render_settings`] and managed in its floater
/// (World ▸ Avatar Render Settings).
static OTHER_RENDER_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-avatar-render",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-fully",
                action: "render-fully",
                when: Some(TARGET_RENDER_NOT_FULLY),
            }),
        },
        PieEntry {
            at: Compass::North,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-normally",
                action: "render-normally",
                when: Some(TARGET_RENDER_EXCEPTED),
            }),
        },
        PieEntry {
            at: Compass::West,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-never",
                action: "render-never",
                when: Some(TARGET_RENDER_NOT_NEVER),
            }),
        },
    ],
};

/// The per-avatar render exception a pie action sets, or `None` if the action is
/// not one of [`OTHER_RENDER_PIE`]'s three.
const fn render_override_for(action: &str) -> Option<crate::avatar_complexity::RenderOverride> {
    use crate::avatar_complexity::RenderOverride;
    match action.as_bytes() {
        b"render-fully" => Some(RenderOverride::AlwaysFull),
        b"render-normally" => Some(RenderOverride::Normal),
        b"render-never" => Some(RenderOverride::Never),
        _other => None,
    }
}

/// The "Derender >" sub-pie of the other-avatar `More >`
/// (`viewer-derender-blacklist`): stop drawing this avatar — and, with it, its
/// attachments — in *this* viewer, permanently (the persisted blacklist) or for
/// the session. The reference addresses both slices at the pie's southern
/// slots, leaving the first six empty, and so do we.
static OTHER_DERENDER_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-avatar-derender",
    entries: &[
        PieEntry {
            at: Compass::South,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-blacklist",
                action: "derender-blacklist",
                when: None,
            }),
        },
        PieEntry {
            at: Compass::SouthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-temporary",
                action: "derender",
                when: None,
            }),
        },
    ],
};

/// The pie for **another** avatar. See `menu_pie_avatar_other.xml`.
pub static AVATAR_OTHER_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-avatar-avatar",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-profile",
                action: "profile",
                when: Some(TARGET_NAME_SHOWN),
            }),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::SubPie(&OTHER_MUTE_PIE),
        },
        PieEntry {
            at: Compass::North,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-go-to",
                action: "go-to",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::NorthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-report",
                action: "report",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::West,
            content: PieContent::SubPie(&OTHER_ADD_PIE),
        },
        PieEntry {
            at: Compass::SouthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-pay",
                action: "pay",
                when: Some(TARGET_PAYABLE),
            }),
        },
        PieEntry {
            at: Compass::South,
            content: PieContent::SubPie(&OTHER_MORE_PIE),
        },
        PieEntry {
            at: Compass::SouthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-im",
                action: "im",
                when: Some(TARGET_NAME_SHOWN),
            }),
        },
    ],
};

// ---------------------------------------------------------------------------
// The "self avatar" pie. Top level matches menu_pie_avatar_self.xml: Profile,
// Groups, Take Off>, Sit Down, Stand Up, Script Info, Gestures, Appearance>
// (reference slots 0..7 → compass East..SouthEast). The reference's ninth slice,
// Textures, is folded into Appearance> below.
// ---------------------------------------------------------------------------

/// The "Clothes >" sub-pie of the self "Take Off >" pie.
///
/// The reference's eight-plus clothing layers, its first eight taken at their
/// reference compass positions (its `More >` overflow of undershirt / underpants /
/// tattoo / physics / alpha / all-clothes is deferred). Every layer is disabled —
/// wearables / take-off is not implemented yet.
static SELF_CLOTHES_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-avatar-clothes",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-shirt",
                action: "takeoff-shirt",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-pants",
                action: "takeoff-pants",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::North,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-shoes",
                action: "takeoff-shoes",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::NorthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-socks",
                action: "takeoff-socks",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::West,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-jacket",
                action: "takeoff-jacket",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::SouthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-gloves",
                action: "takeoff-gloves",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::SouthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-skirt",
                action: "takeoff-skirt",
                when: Some(UNIMPLEMENTED),
            }),
        },
    ],
};

/// The self "Take Off >" sub-pie (reference slot 2 / north).
///
/// Its `HUD >` and `Detach >` sub-pies list the attachment points
/// ([`crate::detach_pie`]).
static SELF_TAKEOFF_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-avatar-take-off",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::SubPie(&SELF_CLOTHES_PIE),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::SubPie(&crate::detach_pie::DETACH_HUD_PIE),
        },
        PieEntry {
            at: Compass::North,
            content: PieContent::SubPie(&crate::detach_pie::DETACH_PIE),
        },
        PieEntry {
            at: Compass::NorthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-detach-all",
                action: DETACH_ALL,
                when: Some(DETACH_ALL),
            }),
        },
    ],
};

/// The "Reset >" sub-pie of the self "Appearance >" pie, shared verbatim by
/// the other-avatar pie's nested `More >` and both attachment pies' reset
/// tails ([`crate::attachment_menu`]): Skeleton & Animations, Skeleton and
/// Mesh LOD, on the avatar or the attachment's wearer
/// ([`sl_viewer_world_avatar::skeleton_reset`]). None has an enable gate, as
/// in the reference.
pub static SELF_RESET_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-avatar-reset",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-skeleton-and-animations",
                action: "reset-skel-anim",
                when: None,
            }),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-skeleton",
                action: "reset-skeleton",
                when: None,
            }),
        },
        PieEntry {
            at: Compass::North,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-mesh-lod",
                action: "reset-mesh-lod",
                when: None,
            }),
        },
    ],
};

/// The self "Appearance >" sub-pie (reference slot 7 / south-east), with the
/// reference's ninth top-level slice, `Textures`, folded in at south.
static SELF_APPEARANCE_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-avatar-appearance",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-edit-shape",
                action: "edit-shape",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::SubPie(&SELF_RESET_PIE),
        },
        PieEntry {
            at: Compass::North,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-texture-refresh",
                action: "tex-refresh",
                when: None,
            }),
        },
        PieEntry {
            at: Compass::NorthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-edit-outfit",
                action: "edit-outfit",
                when: None,
            }),
        },
        PieEntry {
            at: Compass::West,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-dump-xml",
                action: "dump-xml",
                when: None,
            }),
        },
        PieEntry {
            at: Compass::SouthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-hover-height",
                action: "hover-height",
                when: Some(HOVER_HEIGHT_TAKEN),
            }),
        },
        PieEntry {
            at: Compass::South,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-textures",
                action: "textures",
                when: None,
            }),
        },
    ],
};

/// The pie for your **own** avatar. See `menu_pie_avatar_self.xml`.
pub static AVATAR_SELF_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-avatar-self",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-profile",
                action: "profile",
                when: None,
            }),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-groups",
                action: "groups",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::North,
            content: PieContent::SubPie(&SELF_TAKEOFF_PIE),
        },
        // Sit Down and Stand Up are two fixed slices, each gated on the state it
        // applies in, exactly as the reference keeps them (two greyed slices, one
        // live at a time) — not one autohide chain. Their addresses never move.
        PieEntry {
            at: Compass::NorthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-sit-down",
                action: "sit-ground",
                when: Some(SELF_STANDING),
            }),
        },
        PieEntry {
            at: Compass::West,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-stand-up",
                action: "stand",
                when: Some(SELF_SITTING),
            }),
        },
        PieEntry {
            at: Compass::SouthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-script-info",
                action: "script-info",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::South,
            content: PieContent::Action(PieAction {
                label_key: "pie-avatar-gestures",
                action: "gestures",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::SouthEast,
            content: PieContent::SubPie(&SELF_APPEARANCE_PIE),
        },
    ],
};

// ---------------------------------------------------------------------------
// The widget-facing wiring: pick → open → dispatch.
// ---------------------------------------------------------------------------

/// How far the pointer may travel between a right-button press and release and
/// still count as a **click** rather than a drag, in logical pixels.
///
/// This viewer binds a right-**drag** to camera free-look ([`sl_viewer_world_view::camera`]), so
/// the menu must open only on a right-*click*: press and release without moving.
/// A few pixels of slop absorbs the tiny motion of an ordinary click.
const RIGHT_CLICK_DRAG_SLOP: f32 = 6.0;

/// Tracks an in-progress right-button gesture, to tell a click from a free-look
/// drag. Reset on each press; the accumulated motion decides at release.
#[derive(Resource, Debug, Default, Clone, Copy)]
struct RightClickGesture {
    /// Whether the right button is currently held from a press this system saw.
    down: bool,
    /// Total pointer travel since the press, in logical pixels.
    moved: f32,
}

/// The agent the currently-open avatar pie acts on.
///
/// The pie's action strings are `&'static` and cannot carry a UUID, so the target
/// is stashed here when the menu opens and read back when an action fires. Set on
/// every open — by `open_avatar_menu`, and by the attachment pies' opener
/// ([`crate::attachment_menu`]), which stores the **wearer** so its
/// avatar-derived slices dispatch through the shared handler. A stale value
/// between opens is harmless because no avatar-menu [`UiAction`] is emitted
/// unless a pie is open.
#[derive(Resource, Debug, Default, Clone, Copy)]
pub struct AvatarMenuTarget {
    /// The picked agent, or `None` before any avatar menu has opened.
    pub agent: Option<AgentKey>,
}

/// A resolved request to open an avatar pie on `agent` at screen point `at`.
///
/// Written by `request_avatar_menu_on_right_click` once a right-click has been
/// resolved to an avatar (by name tag or body), and consumed by
/// `open_avatar_menu`, which decides self vs other and computes the conditions.
#[derive(Message, Debug, Clone, Copy)]
pub struct OpenAvatarMenu {
    /// The picked avatar.
    pub agent: AgentKey,
    /// Where to centre the pie, in logical pixels.
    pub at: Vec2,
}

/// The plugin wiring the avatar context menu into the viewer.
#[derive(Debug, Clone, Copy, Default)]
pub struct AvatarMenuPlugin;

impl Plugin for AvatarMenuPlugin {
    /// Register the target resource, the open request, and the three systems that
    /// turn a right-click into an open pie and a picked slice into an action.
    fn build(&self, app: &mut App) {
        app.init_resource::<AvatarMenuTarget>()
            .init_resource::<RightClickGesture>()
            .init_resource::<SelfGroundSit>()
            .add_message::<OpenAvatarMenu>()
            // The two prompted actions a slice of this pie raises. The
            // features that answer them (the mute list, the friendship
            // offer) register them too — `add_message` is idempotent — but
            // an unregistered `Messages<T>` fails this crate's own systems'
            // param validation the moment a slice is picked, so the writer
            // declares them rather than assuming its answerers are present.
            .add_message::<sl_viewer_intents::RequestBlock>()
            .add_message::<sl_viewer_intents::RequestFriendship>()
            .add_message::<sl_viewer_intents::RequestModeration>()
            .add_message::<sl_viewer_intents::OpenPay>()
            .add_message::<sl_viewer_intents::OpenAvatarTextures>()
            .add_message::<sl_viewer_intents::OpenAppearance>()
            .add_message::<sl_viewer_intents::DumpAppearanceXml>()
            .init_resource::<crate::world_api::HoverHeightSupport>()
            .add_message::<sl_viewer_world_avatar::hover_floater::OpenHoverHeight>()
            .add_message::<DetachAttachments>()
            .add_message::<sl_viewer_world_view::avatar_align::AlignAvatar>()
            .add_systems(
                Update,
                (
                    request_avatar_menu_on_right_click,
                    resolve_right_click_pick,
                    open_avatar_menu,
                    handle_avatar_menu_actions,
                    toggle_sit_on_action,
                    clear_ground_sit_on_move,
                )
                    .chain(),
            );
        // The cursor-following pick inspector, off unless `SL_VIEWER_DEBUG_PICK` is
        // set — a debug aid that shows, live, what a pick at the cursor would hit.
        if pick_inspector_enabled() {
            app.add_systems(Startup, setup_pick_inspector)
                .add_systems(Update, update_pick_inspector);
        }
    }
}

/// The env var that turns on the cursor pick inspector ([`update_pick_inspector`]).
const DEBUG_PICK_ENV: &str = "SL_VIEWER_DEBUG_PICK";

/// Whether the pick inspector is enabled — an internal debugging toggle, so an
/// env var rather than a CLI flag.
fn pick_inspector_enabled() -> bool {
    std::env::var_os(DEBUG_PICK_ENV).is_some()
}

/// Marker on the cursor-following pick-inspector text node.
#[derive(Component, Debug, Clone, Copy)]
struct PickInspector;

/// Spawn the pick-inspector overlay: a small text node that
/// [`update_pick_inspector`] moves to the cursor and rewrites each frame.
fn setup_pick_inspector(mut commands: Commands) {
    commands.spawn((
        Text::new(String::new()),
        UiFont::Mono.at(13.0),
        TextColor(Color::srgb(0.4, 1.0, 0.6)),
        Node {
            position_type: PositionType::Absolute,
            ..default()
        },
        // The inspector must never itself occlude what it inspects.
        Pickable::IGNORE,
        GlobalZIndex(i32::MAX),
        PickInspector,
        Name::new("pick-inspector"),
    ));
}

/// What stands between the cursor and a world pick, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the window the cursor is
/// read from, the HUD ray that occludes the world behind it, and the UI hover
/// map and its pickables — in the reference's occlusion order, UI then HUD
/// then the world (name tags included).
#[derive(bevy::ecs::system::SystemParam)]
struct PickOcclusion<'w, 's> {
    /// The window the cursor position is read from.
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    /// The HUD ray, which occludes the world behind a worn HUD.
    hud: HudRayCast<'w, 's>,
    /// What the pointer is over this frame.
    hover_map: Res<'w, HoverMap>,
    /// Which of those are pickable.
    pickables: Query<'w, 's, &'static Pickable>,
    /// The pickables' laid-out sizes, for the hit test.
    node_sizes: Query<'w, 's, &'static ComputedNode>,
}

/// Everything an avatar-menu action raises, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct AvatarMenuOut<'w> {
    /// The wire.
    commands: MessageWriter<'w, SlCommand>,
    /// A Block.
    blocks: MessageWriter<'w, RequestBlock>,
    /// An Add / Remove Friend.
    friendships: MessageWriter<'w, RequestFriendship>,
    /// A Derender.
    derenders: MessageWriter<'w, RequestDerender>,
    /// A per-avatar render exception.
    exceptions: MessageWriter<'w, crate::avatar_render_settings::RequestRenderException>,
    /// An IM conversation.
    conversations: MessageWriter<'w, OpenConversation>,
    /// The profile floater.
    profiles: MessageWriter<'w, OpenAvatarProfile>,
    /// A texture refetch.
    refetch: MessageWriter<'w, RefetchAvatarTextures>,
    /// The add-to-set floater.
    contact_sets: MessageWriter<'w, crate::intents::OpenAddToContactSet>,
    /// The alias prompt.
    aliases: MessageWriter<'w, crate::contact_sets_panel::OpenSetPseudonym>,
    /// The Pay Resident window.
    pays: MessageWriter<'w, crate::intents::OpenPay>,
    /// The Avatar Textures window.
    textures: MessageWriter<'w, crate::intents::OpenAvatarTextures>,
    /// The Appearance window, on what is worn.
    appearance: MessageWriter<'w, crate::intents::OpenAppearance>,
    /// The Hover Height window.
    hover: MessageWriter<'w, sl_viewer_world_avatar::hover_floater::OpenHoverHeight>,
    /// An appearance dump.
    dumps: MessageWriter<'w, crate::intents::DumpAppearanceXml>,
    /// A skeleton reset (the Reset sub-pie's first two slices).
    resets: MessageWriter<'w, sl_viewer_world_avatar::skeleton_reset::ResetSkeleton>,
    /// A mesh level-of-detail reset (the Reset sub-pie's third slice).
    lod_resets: MessageWriter<'w, sl_viewer_world_avatar::skeleton_reset::ResetMeshLod>,
    /// A turn of the own avatar towards the picked one.
    turns: MessageWriter<'w, sl_viewer_world_view::avatar_align::AlignAvatar>,
    /// A Freeze or an Eject.
    moderations: MessageWriter<'w, crate::intents::RequestModeration>,
    /// Detach All or one point's Detach.
    detaches: MessageWriter<'w, DetachAttachments>,
}

/// Rewrite the pick inspector each frame with what a pick at the cursor would
/// hit: the UI-occlusion verdict, the HUD-occlusion verdict, and the latest
/// resolved GPU ID-buffer pick, name tags included (requested at
/// ~[`crate::gpu_pick::PICK_HZ`] Hz while the inspector runs), so the failing
/// stage is visible without a click.
fn update_pick_inspector(
    time: Res<Time>,
    occlusion: PickOcclusion,
    mut picker: ResMut<GpuPicker>,
    mut picks: MessageReader<GpuPickResolved>,
    mut last_pick: Local<Option<GpuPickResolved>>,
    mut since_pick: Local<f32>,
    mut inspector: Query<(&mut Node, &mut Text), With<PickInspector>>,
) {
    let Ok(window) = occlusion.windows.single() else {
        return;
    };
    let Ok((mut node, mut text)) = inspector.single_mut() else {
        return;
    };
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    node.left = Val::Px(cursor.x + 16.0);
    node.top = Val::Px(cursor.y + 16.0);

    // Keep a rolling GPU pick alive and remember the newest answer.
    *since_pick += time.delta_secs();
    if *since_pick >= 1.0 / crate::gpu_pick::PICK_HZ {
        picker.request(cursor, PickPurpose::Inspector);
        *since_pick = 0.0;
    }
    for pick in picks.read() {
        if pick.purpose == PickPurpose::Inspector {
            *last_pick = Some(pick.clone());
        }
    }

    let ui_blocked = pointer_over_blocking_ui(
        &occlusion.hover_map,
        &occlusion.pickables,
        &occlusion.node_sizes,
    );
    let hud = occlusion.hud.over(cursor);
    let mut lines = vec![
        format!("cursor {:.0},{:.0}", cursor.x, cursor.y),
        format!("UI blocked={ui_blocked}  HUD={hud}"),
    ];
    match last_pick.as_ref() {
        Some(pick) => match pick.hit.as_ref() {
            Some(hit) => {
                let what = match hit.resolution {
                    PickResolution::Avatar { agent, worn: None } => format!("avatar {agent:?}"),
                    PickResolution::Avatar {
                        agent,
                        worn: Some(worn),
                    } => format!("avatar {agent:?} worn {worn:?}"),
                    PickResolution::ObjectFace { scoped, face, .. } => {
                        format!("object {scoped:?} face {}", face.get())
                    }
                    PickResolution::Terrain => "terrain".to_owned(),
                    PickResolution::Water => "water".to_owned(),
                };
                lines.push(format!(
                    "gpu→ {what} @ {:.1}m ({:.1},{:.1},{:.1})",
                    hit.distance, hit.world_point.x, hit.world_point.y, hit.world_point.z,
                ));
            }
            None => lines.push("gpu→ (nothing)".to_owned()),
        },
        None => lines.push("gpu→ (no pick yet)".to_owned()),
    }
    *text = Text::new(lines.join("\n"));
}

/// Resolve a world right-click to its context-menu target — an avatar's pie,
/// the in-world object pie ([`crate::object_menu`]), an attachment pie
/// ([`crate::attachment_menu`]), or the land pie ([`crate::land_menu`]) — and
/// ask for it.
///
/// An avatar is picked by "the name tag or the avatar itself", as in the
/// reference, both through the **GPU ID-buffer pick** ([`crate::gpu_pick`]):
///
/// 1. **The body / sphere** — no mesh-picking backend is installed, so the pick
///    resolves the cursor **mesh-accurately** against what is drawn: the
///    avatar's GPU-posed pixels decide, so a click just *off* an avatar's
///    silhouette picks nothing, matching the reference — and a click on an
///    animated avatar is pixel-accurate, morphs and physics included. A hit
///    whose pixel belongs to a **worn rigged submesh** resolves past the avatar
///    to the worn object, which gets the attachment pie (self vs other by the
///    wearer), as the reference dispatches (`lltoolpie.cpp` `isAttachment()`).
/// 2. **The name tag** — a world-space billboard the ID target does not draw,
///    whose on-screen bubble rect the pick tests beside it
///    ([`sl_viewer_world_objects::name_tag_billboard::NameTagHitTest`]),
///    placing the hit on the
///    plane through its avatar facing the camera. The nearer of the two wins,
///    so a tag is in front of whatever stands behind its avatar.
///
/// The same pick names an object face or bare terrain — the ID buffer's depth
/// test already arbitrated nearest-wins between them, so an object standing
/// in front of an avatar gets the object pie and vice versa; an object hit
/// that is itself a worn (rigid) attachment gets the attachment pie rather
/// than the object one; bare terrain opens the land pie
/// ([`crate::land_menu`]) — the reference's `PICK_LAND` outcome. The world
/// resolution is **asynchronous** (the readback arrives 1–2 frames after the
/// release): this system requests the pick, and [`resolve_right_click_pick`]
/// routes the answer. A **HUD** attachment under the cursor occludes the
/// world and resolves synchronously through its own orthographic ray to the
/// attachment-self pie.
///
/// It opens on the right-button **release** of a click, not the press: a right-
/// *drag* is camera free-look here, so the menu must not appear the moment a look
/// gesture starts. [`RIGHT_CLICK_DRAG_SLOP`] separates the two.
///
/// A right-click over a **blocking** UI element (an open floater) suppresses the
/// pick, name tags included, so a menu drawn over the world does not also open
/// an avatar or object pie behind it.
fn request_avatar_menu_on_right_click(
    buttons: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    mut gesture: ResMut<RightClickGesture>,
    occlusion: PickOcclusion,
    object_picker: ObjectPicker,
    mut picker: ResMut<GpuPicker>,
    mut attachment_requests: MessageWriter<OpenAttachmentMenu>,
) {
    // Track the gesture: a press starts it, motion accumulates, a release decides.
    if buttons.just_pressed(MouseButton::Right) {
        gesture.down = true;
        gesture.moved = 0.0;
    }
    if buttons.pressed(MouseButton::Right) {
        gesture.moved += motion.delta.length();
    }
    let was_click = buttons.just_released(MouseButton::Right)
        && gesture.down
        && gesture.moved <= RIGHT_CLICK_DRAG_SLOP;
    if buttons.just_released(MouseButton::Right) {
        gesture.down = false;
    }
    if !was_click {
        return;
    }
    let Ok(window) = occlusion.windows.single() else {
        return;
    };
    let Some(cursor) = window.cursor_position() else {
        return;
    };

    // Occlusion order: UI, then HUD attachments, then the world, name tags
    // included — the reference's order (its views take the mouse before
    // anything in the world does, and `pickImmediate` tries the HUD before the
    // world), and the hover tip's. A tag is drawn in the world, under the
    // floaters, so a click on a floater over a tag is the floater's.
    if pointer_over_blocking_ui(
        &occlusion.hover_map,
        &occlusion.pickables,
        &occlusion.node_sizes,
    ) {
        // A blocking UI surface (a floater, or the open pie's own ring) is under
        // the cursor: this click is for it, not for an avatar behind it. Passive
        // overlays (the chat heads-up) and non-UI / zero-area hover entries opt out
        // and do not suppress this.
        return;
    }
    if let Some((entity, hit)) = occlusion.hud.hit(cursor) {
        // A HUD attachment is under the cursor: it occludes the world (so no
        // avatar or object pie opens behind it, nor a name tag's), and — only
        // the agent's own HUDs being routed to the screen and shown — it gets
        // the attachment-self pie, resolved through the same orthographic HUD
        // ray the left-click touch uses. A HUD hit that resolves to no tracked
        // object still consumes the click (occlusion).
        if let Some(hit) = object_picker.resolve_hud_hit(entity, &hit) {
            attachment_requests.write(OpenAttachmentMenu {
                summary: hit.summary,
                surface: Some(hit.surface),
                wearer: None,
                hud: true,
                at: cursor,
            });
        }
        return;
    }
    // The world: request the GPU ID-buffer pick at the cursor. The depth test
    // arbitrates avatar / object / terrain nearest-wins in the pick view
    // itself, and the resolve weighs the name tag under the cursor against it;
    // `resolve_right_click_pick` routes the readback to the right pie 1–2
    // frames later.
    picker.request(cursor, PickPurpose::RightClick);
}

/// Route a resolved right-click GPU pick to its pie: an avatar's own pixels to
/// the avatar pies, a worn rigged submesh past the avatar to the attachment
/// pies, an object face (surface-refined) to the object or attachment pies,
/// and bare terrain to the land pie — the same dispatch the synchronous
/// resolver used to run on ray casts.
pub fn resolve_right_click_pick(
    mut picks: MessageReader<GpuPickResolved>,
    object_picker: ObjectPicker,
    ray_cast: TargetedRayCast,
    mut requests: MessageWriter<OpenAvatarMenu>,
    mut object_requests: MessageWriter<OpenObjectMenu>,
    mut attachment_requests: MessageWriter<OpenAttachmentMenu>,
    mut land_requests: MessageWriter<OpenLandMenu>,
) {
    for pick in picks.read() {
        if pick.purpose != PickPurpose::RightClick {
            continue;
        }
        let cursor = pick.cursor;
        let Some(hit) = pick.hit.as_ref() else {
            debug!("right click at {cursor:?}: the pick struck nothing");
            continue;
        };
        debug!(
            "right click at {cursor:?}: the pick struck {:?} at {:?} along a ray from {:?}",
            hit.resolution, hit.world_point, pick.ray.origin
        );
        match hit.resolution {
            PickResolution::Avatar { agent, worn: None } => {
                requests.write(OpenAvatarMenu { agent, at: cursor });
            }
            PickResolution::Avatar {
                agent,
                worn: Some(worn),
            } => {
                // A worn rigged submesh resolves past the avatar to the worn
                // object (submesh → worn object → wearer) and opens the
                // attachment pie. The skinned pick carries no face / UV
                // surface, so Touch on this path goes without one. An
                // unresolvable worn object (already gone from the tracked
                // set) falls back to the wearer's avatar pie.
                match object_picker.summary_of(worn) {
                    Some(summary) => {
                        attachment_requests.write(OpenAttachmentMenu {
                            summary,
                            surface: None,
                            wearer: Some(agent),
                            hud: false,
                            at: cursor,
                        });
                    }
                    None => {
                        requests.write(OpenAvatarMenu { agent, at: cursor });
                    }
                }
            }
            PickResolution::ObjectFace { entity, .. } => {
                // Refine the pick against the one face the ID buffer named
                // (a single-entity ray test, not a scene walk) for the exact
                // struck surface — face index, ST/UV, position, normal.
                let Some(object) = object_picker.pick_entity(pick.ray, &ray_cast, entity) else {
                    debug!("right click: the ray found no surface of {entity:?}");
                    continue;
                };
                if object.summary.attachment {
                    // A worn (rigid) attachment: the attachment pies, self vs
                    // other decided at open time by its wearer.
                    attachment_requests.write(OpenAttachmentMenu {
                        summary: object.summary,
                        surface: Some(object.surface),
                        wearer: None,
                        hud: false,
                        at: cursor,
                    });
                } else {
                    object_requests.write(OpenObjectMenu {
                        hit: object,
                        at: cursor,
                    });
                }
            }
            PickResolution::Terrain => {
                land_requests.write(OpenLandMenu {
                    at: cursor,
                    point: hit.world_point,
                });
            }
            PickResolution::Water => {}
        }
    }
}

/// Turn a resolved pick into an open pie: choose self vs other, snapshot the
/// conditions, and stash the target for the action handler.
fn open_avatar_menu(
    mut requests: MessageReader<OpenAvatarMenu>,
    (facts, avatars, worn): (
        MenuConditionFacts,
        Res<AvatarState>,
        Option<Res<sl_viewer_inventory::detach_attachments::WornRoots>>,
    ),
    exceptions: Res<crate::avatar_render_settings::AvatarRenderSettings>,
    rlv: RlvGate,
    mut target: ResMut<AvatarMenuTarget>,
    mut pies: MessageWriter<OpenPieMenu>,
    display: crate::world_api::rlv_display::RlvDisplayFilter,
) {
    let MenuConditionFacts {
        identity,
        parcel,
        ground_sit,
        friends,
        facing,
        moderation,
        hover,
    } = facts;
    for request in requests.read() {
        target.agent = Some(request.agent);
        let is_self = identity.agent_id == Some(request.agent);
        let (menu, conditions) = if is_self {
            // At most one of sitting / standing holds, so the Stand Up / Sit
            // Down pair shows one live slice and one greyed, whichever way
            // round — or both greyed, when RLV forbids the one that applies.
            // Sitting is either an object-sit (`seated_on`) or a ground-sit
            // (the viewer-tracked flag, since the session keeps no ground-sit
            // state).
            let sitting = self_sitting(&parcel, &ground_sit);
            (
                &AVATAR_SELF_PIE,
                sit_stand_condition(sitting, &rlv)
                    .into_iter()
                    .chain(hover.enabled().then_some(HOVER_HEIGHT_TAKEN))
                    .chain(worn.iter().flat_map(|worn| worn.conditions()))
                    .collect(),
            )
        } else {
            let mut conditions = Vec::new();
            if !friends.is_friend(request.agent) {
                conditions.push(TARGET_NOT_FRIEND);
            }
            if display.can_show_name(request.agent.uuid()) {
                conditions.push(TARGET_NAME_SHOWN);
                if rlv.allows(|rlv| rlv.can_pay_avatar()) {
                    conditions.push(TARGET_PAYABLE);
                }
            }
            if facing.can_face(request.agent) {
                conditions.push(TARGET_FACEABLE);
            }
            conditions.extend(moderation.conditions(&avatars, &[request.agent]));
            // The Render sub-pie greys out the decision already in force for
            // this person, so the pie also *reads* their standing exception.
            conditions.extend(render_pie_conditions(exceptions.setting_of(request.agent)));
            (&AVATAR_OTHER_PIE, conditions)
        };
        pies.write(OpenPieMenu {
            menu,
            at: request.at,
            element: AVATAR_MENU_ELEMENT,
            conditions,
        });
    }
}

/// Dispatch a picked avatar-menu slice to the behaviour behind it.
///
/// Also accepts the **attachment** pies' element ([`ATTACHMENT_MENU_ELEMENT`]):
/// their avatar-derived slices (IM / Mute / Add as Friend acting on the wearer,
/// the sit / stand chain) declare the same action names, and
/// [`crate::attachment_menu`]'s opener stores the wearer in
/// [`AvatarMenuTarget`], so they run through exactly this code. The
/// attachment-specific actions (detach / drop / touch) fall through here and
/// are matched by the attachment module's own handler instead.
///
/// Only the actions this viewer can honour today are matched; every other slice
/// is a disabled placeholder that never emits, so the fall-through is the whole of
/// the not-yet-implemented set and is intentionally silent.
fn handle_avatar_menu_actions(
    mut actions: MessageReader<UiAction>,
    target: Res<AvatarMenuTarget>,
    avatars: Res<AvatarState>,
    mut ground_sit: ResMut<SelfGroundSit>,
    out: AvatarMenuOut,
    rlv: RlvGate,
) {
    let AvatarMenuOut {
        mut commands,
        mut blocks,
        mut friendships,
        mut derenders,
        mut exceptions,
        mut conversations,
        mut profiles,
        mut refetch,
        mut contact_sets,
        mut aliases,
        mut pays,
        mut textures,
        mut appearance,
        mut hover,
        mut dumps,
        mut resets,
        mut lod_resets,
        mut turns,
        mut moderations,
        mut detaches,
    } = out;
    for action in actions.read() {
        if action.element != AVATAR_MENU_ELEMENT && action.element != ATTACHMENT_MENU_ELEMENT {
            continue;
        }
        let Some(agent) = target.agent else {
            continue;
        };
        // Derender (`viewer-derender-blacklist`) is dispatched here only for the
        // **avatar** pies: the attachment pies carry the same action names but
        // target the worn object, and `crate::attachment_menu` dispatches those.
        if matches!(action.action, "derender" | "derender-blacklist") {
            if action.element == AVATAR_MENU_ELEMENT {
                let name = avatars
                    .name_of(agent)
                    .map(ToOwned::to_owned)
                    .unwrap_or_default();
                derenders.write(RequestDerender::new(
                    agent.uuid(),
                    name,
                    DerenderKind::Resident,
                    action.action == "derender-blacklist",
                ));
            }
            continue;
        }
        // Take Off's Detach All and per-point Detach, on the own avatar's pie
        // alone.
        if let Some(detach) = DetachAttachments::of_action(action.action) {
            if action.element == AVATAR_MENU_ELEMENT {
                detaches.write(detach);
            }
            continue;
        }
        // Freeze and Eject: the avatar, or the attachment's wearer.
        if let Some(moderation) = action_named(action.action) {
            moderations.write(crate::intents::RequestModeration {
                action: moderation,
                targets: vec![agent],
            });
            continue;
        }
        // The per-avatar render exception (`viewer-avatar-complexity-limit`),
        // likewise only from the avatar pies — an attachment's pie addresses the
        // worn object, not its wearer.
        if let Some(over) = render_override_for(action.action) {
            if action.element == AVATAR_MENU_ELEMENT {
                exceptions.write(crate::avatar_render_settings::RequestRenderException {
                    agent,
                    name: avatars
                        .name_of(agent)
                        .map(ToOwned::to_owned)
                        .unwrap_or_default(),
                    setting: over,
                });
            }
            continue;
        }
        match action.action {
            "stand" => stand_up(&mut ground_sit, &mut commands, &rlv),
            "sit-ground" => sit_down(&mut ground_sit, &mut commands, &rlv),
            "im" => {
                conversations.write(OpenConversation {
                    key: ConversationKey::Direct(agent),
                });
            }
            "profile" => {
                profiles.write(OpenAvatarProfile { agent });
            }
            "tex-refresh" => {
                refetch.write(RefetchAvatarTextures { agent });
            }
            // The Reset sub-pie (`Avatar.ResetSkeleton`,
            // `Avatar.ResetSkeletonAndAnimations`, `Avatar.ResetMeshLOD`): on
            // the avatar, or on the wearer of the attachment the pie is for, as
            // the reference finds the selection's avatar.
            "reset-skeleton" | "reset-skel-anim" => {
                resets.write(sl_viewer_world_avatar::skeleton_reset::ResetSkeleton {
                    of: sl_viewer_world_avatar::skeleton_reset::SkeletonOf::Avatar(agent),
                    animations: action.action == "reset-skel-anim",
                });
            }
            "reset-mesh-lod" => {
                lod_resets.write(sl_viewer_world_avatar::skeleton_reset::ResetMeshLod { agent });
            }
            // `Avatar.FaceTowards`: the avatar, or the attachment's wearer.
            "face-towards" => {
                turns.write(sl_viewer_world_view::avatar_align::AlignAvatar::Face(agent));
            }
            // The avatar's texture slots (`Avatar.Debug`) and its shape as an
            // archetype (`Advanced.AppearanceToXML`), both answered by
            // `sl-viewer-avatar-debug`. Only the avatar pies carry them.
            "textures" if action.element == AVATAR_MENU_ELEMENT => {
                textures.write(crate::intents::OpenAvatarTextures { agent });
            }
            // `Avatar.EditOutfit`, on the own avatar's and attachments' pies.
            "edit-outfit" => {
                appearance.write(crate::intents::OpenAppearance {
                    page: crate::intents::AppearancePage::Wearing,
                });
            }
            // `Edit.HoverHeight`, on the same two pies.
            "hover-height" => {
                hover.write(sl_viewer_world_avatar::hover_floater::OpenHoverHeight);
            }
            "dump-xml" if action.element == AVATAR_MENU_ELEMENT => {
                dumps.write(crate::intents::DumpAppearanceXml { agent });
            }
            // Pay the person (from an attachment's pie, its wearer, as the
            // reference's `handle_give_money_dialog` pays an attachment's
            // avatar): the pay flow asks RLV and Do Not Disturb again.
            "pay" => {
                pays.write(crate::intents::OpenPay::resident(agent));
            }
            "mute" => {
                let name = avatars
                    .name_of(agent)
                    .map(ToOwned::to_owned)
                    .unwrap_or_default();
                blocks.write(RequestBlock::new(agent.uuid(), name, MuteType::Agent));
            }
            "add-friend" => {
                // The prompted path (`sl_viewer_people::add_friend`) asks for
                // the offer's message and confirms the send.
                friendships.write(RequestFriendship::one(agent));
            }
            // File this person under one of the user's own contact sets
            // (`viewer-contact-sets`) — the floater asks which, since the pie
            // cannot grow a slice per set.
            "add-to-set" if action.element == AVATAR_MENU_ELEMENT => {
                contact_sets.write(crate::intents::OpenAddToContactSet::one(
                    agent,
                    avatars
                        .name_of(agent)
                        .map(ToOwned::to_owned)
                        .unwrap_or_default(),
                ));
            }
            // Give this person a name of the user's own
            // (`viewer-contact-set-pseudonyms`) — the prompt is raised where it
            // is answered, beside the sets it is stored with.
            "set-alias" if action.element == AVATAR_MENU_ELEMENT => {
                aliases.write(crate::contact_sets_panel::OpenSetPseudonym {
                    agent,
                    name: avatars
                        .name_of(agent)
                        .map(ToOwned::to_owned)
                        .unwrap_or_default(),
                });
            }
            // Every other slice is a disabled placeholder: no behaviour yet.
            _other => {}
        }
    }
}

/// **Sit Down**: sit the own avatar on the ground (`AgentSitOnGround`, the
/// reference's `gAgent.sitDown()`), and record the ground sit the wire never
/// reports back. Shared by the self pie, Avatar ▸ Movement and the
/// [`Action::ToggleSit`] binding.
///
/// RLV's `@sit` and `@unsit` refuse it here, the one place every caller goes
/// through (`LLAgent::sitDown` asks `canGroundSit`, `llagent.cpp:1548`).
pub fn sit_down(
    ground_sit: &mut SelfGroundSit,
    commands: &mut MessageWriter<SlCommand>,
    rlv: &RlvGate<'_, '_>,
) {
    if !rlv.allows(|rlv| rlv.can_ground_sit()) {
        info!("sit down: RLV forbids sitting on the ground");
        return;
    }
    ground_sit.sitting = true;
    commands.write(SlCommand(Command::SitOnGround));
}

/// **Stand Up**: stand the own avatar up from any sit (`AgentUpdate`'s stand,
/// the reference's `gAgent.standUp()`), and clear the tracked ground sit.
///
/// RLV's `@unsit` refuses it here (`LLAgent::standUp` asks `canStand`,
/// `llagent.cpp:1140`).
pub fn stand_up(
    ground_sit: &mut SelfGroundSit,
    commands: &mut MessageWriter<SlCommand>,
    rlv: &RlvGate<'_, '_>,
) {
    if !rlv.allows(|rlv| rlv.can_stand()) {
        info!("stand up: RLV forbids standing");
        return;
    }
    ground_sit.sitting = false;
    commands.write(SlCommand(Command::Stand));
}

/// The sit / stand condition the self menus light: [`SELF_SITTING`] (Stand Up)
/// while sitting, [`SELF_STANDING`] (Sit Down) while standing — or neither,
/// when RLV forbids the one that applies.
#[must_use]
pub fn sit_stand_condition(sitting: bool, rlv: &RlvGate<'_, '_>) -> Option<&'static str> {
    if sitting {
        rlv.allows(|rlv| rlv.can_stand()).then_some(SELF_SITTING)
    } else {
        rlv.allows(|rlv| rlv.can_ground_sit())
            .then_some(SELF_STANDING)
    }
}

/// Whether the own avatar sits: on an object (`seated_on`, which the session
/// tracks) or on the ground (which only the viewer does).
#[must_use]
pub const fn self_sitting(parcel: &SlAgentParcel, ground_sit: &SelfGroundSit) -> bool {
    parcel.0.seated_on.is_some() || ground_sit.sitting
}

/// The rebindable **Sit/Stand** action ([`Action::ToggleSit`], the reference's
/// `toggle_sit`): stand up when sitting, sit on the ground when standing.
fn toggle_sit_on_action(
    actions: Res<ButtonInput<Action>>,
    parcel: Res<SlAgentParcel>,
    mut ground_sit: ResMut<SelfGroundSit>,
    mut commands: MessageWriter<SlCommand>,
    rlv: RlvGate,
) {
    if !actions.just_pressed(Action::ToggleSit) {
        return;
    }
    if self_sitting(&parcel, &ground_sit) {
        stand_up(&mut ground_sit, &mut commands, &rlv);
    } else {
        sit_down(&mut ground_sit, &mut commands, &rlv);
    }
}

/// Clear the tracked ground-sit once the avatar walks — a horizontal move stands
/// a ground-sitting avatar up, so the Sit Down / Stand Up enable must follow.
///
/// Only the horizontal movements matter: jump / fly (up / down) do not end a
/// ground sit the way stepping does.
fn clear_ground_sit_on_move(
    actions: Res<ButtonInput<Action>>,
    mut ground_sit: ResMut<SelfGroundSit>,
) {
    if !ground_sit.sitting {
        return;
    }
    if actions.any_pressed([
        Action::MoveForward,
        Action::MoveBackward,
        Action::MoveLeft,
        Action::MoveRight,
    ]) {
        ground_sit.sitting = false;
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AVATAR_OTHER_PIE, AVATAR_SELF_PIE, DETACH_ALL, SELF_SITTING, SELF_STANDING,
        TARGET_NAME_SHOWN, TARGET_NOT_FRIEND, TARGET_PAYABLE, UNIMPLEMENTED,
    };
    use crate::pie_menu::{
        Compass, PieAddress, PieConditions, PieContent, PieMenuDef, ResolvedSlot, SlotOutcome,
        addresses, resolve_slots,
    };
    use pretty_assertions::assert_eq;

    /// A boxed error so tests can use `?` instead of the disallowed
    /// `unwrap` / `expect`.
    type TestError = Box<dyn core::error::Error>;

    /// The two avatar pies, for the sweeps that must hold on both.
    const PIES: [&PieMenuDef; 2] = [&AVATAR_SELF_PIE, &AVATAR_OTHER_PIE];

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

    /// **The other-avatar pie's address table, pinned.**
    ///
    /// Moving any avatar action to a different compass path re-teaches every user
    /// who learned this menu with their hand; this table makes that a loud diff.
    /// If a move is intended, change the table in the same reviewed commit.
    #[test]
    fn other_avatar_pie_keeps_every_address() {
        let expected: Vec<(&str, Vec<Compass>)> = vec![
            ("profile", vec![Compass::East]),
            ("mute", vec![Compass::NorthEast, Compass::East]),
            (
                "mute-particles",
                vec![Compass::NorthEast, Compass::NorthEast],
            ),
            ("go-to", vec![Compass::North]),
            ("report", vec![Compass::NorthWest]),
            ("add-friend", vec![Compass::West, Compass::East]),
            ("add-to-set", vec![Compass::West, Compass::NorthEast]),
            ("set-alias", vec![Compass::West, Compass::North]),
            ("pay", vec![Compass::SouthWest]),
            ("freeze", vec![Compass::South, Compass::East]),
            ("give-card", vec![Compass::South, Compass::NorthEast]),
            ("invite-to-group", vec![Compass::South, Compass::North]),
            ("face-towards", vec![Compass::South, Compass::NorthWest]),
            ("eject", vec![Compass::South, Compass::West]),
            (
                "textures",
                vec![Compass::South, Compass::SouthWest, Compass::East],
            ),
            (
                "script-info",
                vec![Compass::South, Compass::SouthWest, Compass::NorthEast],
            ),
            (
                "call",
                vec![Compass::South, Compass::SouthWest, Compass::North],
            ),
            (
                "zoom-in",
                vec![Compass::South, Compass::SouthWest, Compass::NorthWest],
            ),
            (
                "tex-refresh",
                vec![Compass::South, Compass::SouthWest, Compass::West],
            ),
            (
                "reset-skel-anim",
                vec![
                    Compass::South,
                    Compass::SouthWest,
                    Compass::SouthWest,
                    Compass::East,
                ],
            ),
            (
                "reset-skeleton",
                vec![
                    Compass::South,
                    Compass::SouthWest,
                    Compass::SouthWest,
                    Compass::NorthEast,
                ],
            ),
            (
                "reset-mesh-lod",
                vec![
                    Compass::South,
                    Compass::SouthWest,
                    Compass::SouthWest,
                    Compass::North,
                ],
            ),
            (
                "render-fully",
                vec![Compass::South, Compass::South, Compass::East],
            ),
            (
                "render-normally",
                vec![Compass::South, Compass::South, Compass::North],
            ),
            (
                "render-never",
                vec![Compass::South, Compass::South, Compass::West],
            ),
            (
                "derender-blacklist",
                vec![Compass::South, Compass::SouthEast, Compass::South],
            ),
            (
                "derender",
                vec![Compass::South, Compass::SouthEast, Compass::SouthEast],
            ),
            ("im", vec![Compass::SouthEast]),
        ];
        assert_eq!(
            address_pairs(&AVATAR_OTHER_PIE),
            expected,
            "an other-avatar pie action moved — if intended, bless it by editing this table"
        );
    }

    /// **The self-avatar pie's address table, pinned.** As above, for the self pie.
    #[test]
    fn self_avatar_pie_keeps_every_address() {
        // The points of each sub-pie of Take Off ▸ Detach, and of Detach HUD.
        let hud = [
            ("detach-point-31", Compass::East),
            ("detach-point-32", Compass::NorthEast),
            ("detach-point-33", Compass::North),
            ("detach-point-34", Compass::NorthWest),
            ("detach-point-35", Compass::West),
            ("detach-point-36", Compass::SouthWest),
            ("detach-point-37", Compass::South),
            ("detach-point-38", Compass::SouthEast),
        ];
        let skeleton_first = [
            ("detach-point-46", Compass::East),
            ("detach-point-53", Compass::NorthEast),
            ("detach-point-43", Compass::North),
            ("detach-point-44", Compass::NorthWest),
            ("detach-point-45", Compass::West),
            ("detach-point-54", Compass::SouthWest),
        ];
        let skeleton_more = [
            ("detach-point-49", Compass::East),
            ("detach-point-51", Compass::NorthEast),
            ("detach-point-52", Compass::North),
            ("detach-point-50", Compass::NorthWest),
            ("detach-point-48", Compass::West),
            ("detach-point-41", Compass::SouthWest),
            ("detach-point-47", Compass::South),
            ("detach-point-42", Compass::SouthEast),
        ];
        let right_arm = [
            ("detach-point-4", Compass::East),
            ("detach-point-18", Compass::NorthEast),
            ("detach-point-19", Compass::North),
            ("detach-point-6", Compass::NorthWest),
        ];
        let head = [
            ("detach-point-14", Compass::East),
            ("detach-point-16", Compass::NorthEast),
            ("detach-point-2", Compass::North),
            ("detach-point-15", Compass::NorthWest),
            ("detach-point-13", Compass::West),
            ("detach-point-17", Compass::SouthWest),
            ("detach-point-11", Compass::South),
            ("detach-point-12", Compass::SouthEast),
        ];
        let left_arm = [
            ("detach-point-3", Compass::East),
            ("detach-point-20", Compass::NorthEast),
            ("detach-point-21", Compass::North),
            ("detach-point-5", Compass::NorthWest),
        ];
        let left_leg = [
            ("detach-point-25", Compass::East),
            ("detach-point-26", Compass::NorthEast),
            ("detach-point-27", Compass::North),
            ("detach-point-7", Compass::NorthWest),
        ];
        let torso = [
            ("detach-point-40", Compass::East),
            ("detach-point-30", Compass::NorthEast),
            ("detach-point-1", Compass::North),
            ("detach-point-29", Compass::NorthWest),
            ("detach-point-39", Compass::West),
            ("detach-point-28", Compass::SouthWest),
            ("detach-point-10", Compass::South),
            ("detach-point-9", Compass::SouthEast),
        ];
        let right_leg = [
            ("detach-point-22", Compass::East),
            ("detach-point-23", Compass::NorthEast),
            ("detach-point-24", Compass::North),
            ("detach-point-8", Compass::NorthWest),
        ];
        // The sub-pies in declaration order, by the slices that open them.
        let detach_rows: Vec<(&str, Vec<Compass>)> = [
            (vec![Compass::NorthEast], &hud[..]),
            (vec![Compass::North, Compass::East], &skeleton_first[..]),
            (
                vec![Compass::North, Compass::East, Compass::South],
                &skeleton_more[..],
            ),
            (
                vec![Compass::North, Compass::East],
                &[("detach-point-55", Compass::SouthEast)][..],
            ),
            (vec![Compass::North, Compass::NorthEast], &right_arm[..]),
            (vec![Compass::North, Compass::North], &head[..]),
            (vec![Compass::North, Compass::NorthWest], &left_arm[..]),
            (vec![Compass::North, Compass::SouthWest], &left_leg[..]),
            (vec![Compass::North, Compass::South], &torso[..]),
            (vec![Compass::North, Compass::SouthEast], &right_leg[..]),
        ]
        .into_iter()
        .flat_map(|(opened_by, points)| {
            points.iter().map(move |&(action, at)| {
                let mut path = vec![Compass::North];
                path.extend(opened_by.iter().copied());
                path.push(at);
                (action, path)
            })
        })
        .collect();
        let mut expected: Vec<(&str, Vec<Compass>)> = vec![
            ("profile", vec![Compass::East]),
            ("groups", vec![Compass::NorthEast]),
            (
                "takeoff-shirt",
                vec![Compass::North, Compass::East, Compass::East],
            ),
            (
                "takeoff-pants",
                vec![Compass::North, Compass::East, Compass::NorthEast],
            ),
            (
                "takeoff-shoes",
                vec![Compass::North, Compass::East, Compass::North],
            ),
            (
                "takeoff-socks",
                vec![Compass::North, Compass::East, Compass::NorthWest],
            ),
            (
                "takeoff-jacket",
                vec![Compass::North, Compass::East, Compass::West],
            ),
            (
                "takeoff-gloves",
                vec![Compass::North, Compass::East, Compass::SouthWest],
            ),
            (
                "takeoff-skirt",
                vec![Compass::North, Compass::East, Compass::SouthEast],
            ),
        ];
        expected.extend(detach_rows);
        expected.extend([
            ("detach-all", vec![Compass::North, Compass::NorthWest]),
            ("sit-ground", vec![Compass::NorthWest]),
            ("stand", vec![Compass::West]),
            ("script-info", vec![Compass::SouthWest]),
            ("gestures", vec![Compass::South]),
            ("edit-shape", vec![Compass::SouthEast, Compass::East]),
            (
                "reset-skel-anim",
                vec![Compass::SouthEast, Compass::NorthEast, Compass::East],
            ),
            (
                "reset-skeleton",
                vec![Compass::SouthEast, Compass::NorthEast, Compass::NorthEast],
            ),
            (
                "reset-mesh-lod",
                vec![Compass::SouthEast, Compass::NorthEast, Compass::North],
            ),
            ("tex-refresh", vec![Compass::SouthEast, Compass::North]),
            ("edit-outfit", vec![Compass::SouthEast, Compass::NorthWest]),
            ("dump-xml", vec![Compass::SouthEast, Compass::West]),
            ("hover-height", vec![Compass::SouthEast, Compass::SouthWest]),
            ("textures", vec![Compass::SouthEast, Compass::South]),
        ]);
        assert_eq!(
            address_pairs(&AVATAR_SELF_PIE),
            expected,
            "a self-avatar pie action moved — if intended, bless it by editing this table"
        );
    }

    /// No pie in either tree declares two entries at one compass position — a
    /// silent overwrite whose winner would depend on declaration order.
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
                if let PieContent::SubPie(sub) = entry.content {
                    check(sub, failures);
                }
            }
        }
        let mut failures = Vec::new();
        for pie in PIES {
            check(pie, &mut failures);
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// The wired self actions are enabled exactly in the state they apply to, and
    /// each keeps its slot in both states.
    #[test]
    fn self_stand_and_sit_track_the_seated_state() -> Result<(), TestError> {
        // Sitting: Stand Up is live at west, Sit Down is disabled at north-west.
        let sitting = resolve_slots(&AVATAR_SELF_PIE, &PieConditions::new([SELF_SITTING]));
        let stand = slot_at(&sitting, Compass::West)?;
        assert_eq!(stand.outcome, SlotOutcome::Action("stand"));
        assert!(stand.enabled, "Stand Up must be enabled while sitting");
        assert!(
            !slot_at(&sitting, Compass::NorthWest)?.enabled,
            "Sit Down must be disabled while sitting"
        );

        // Standing: the reverse, at the same two positions.
        let standing = resolve_slots(&AVATAR_SELF_PIE, &PieConditions::new([SELF_STANDING]));
        assert!(
            slot_at(&standing, Compass::NorthWest)?.enabled,
            "Sit Down must be enabled while standing"
        );
        assert!(
            !slot_at(&standing, Compass::West)?.enabled,
            "Stand Up must be disabled while standing"
        );
        Ok(())
    }

    /// "Add as Friend" is enabled only when the target is not already a friend;
    /// "IM" is always available on another avatar.
    #[test]
    fn other_add_friend_tracks_friendship_and_im_is_always_live() -> Result<(), TestError> {
        // A stranger: Add as Friend is live.
        let stranger = resolve_slots(
            &super::OTHER_ADD_PIE,
            &PieConditions::new([TARGET_NOT_FRIEND]),
        );
        let add = slot_at(&stranger, Compass::East)?;
        assert_eq!(add.outcome, SlotOutcome::Action("add-friend"));
        assert!(add.enabled, "Add as Friend must be live for a stranger");

        // A friend (no condition held): Add as Friend is disabled, keeps its slot.
        let friend = resolve_slots(&super::OTHER_ADD_PIE, &PieConditions::default());
        assert!(
            !slot_at(&friend, Compass::East)?.enabled,
            "Add as Friend must be disabled for a friend"
        );

        // IM is live on the other-avatar root whenever RLV lets the user see
        // who it is.
        let other = resolve_slots(&AVATAR_OTHER_PIE, &PieConditions::new([TARGET_NAME_SHOWN]));
        let im = slot_at(&other, Compass::SouthEast)?;
        assert_eq!(im.outcome, SlotOutcome::Action("im"));
        assert!(im.enabled, "IM must be available on another avatar");

        // Under `@shownames` IM and Profile are greyed (`RLV.CanShowName`).
        let anonymous = resolve_slots(&AVATAR_OTHER_PIE, &PieConditions::default());
        assert!(!slot_at(&anonymous, Compass::SouthEast)?.enabled, "IM");
        assert!(!slot_at(&anonymous, Compass::East)?.enabled, "Profile");
        Ok(())
    }

    /// A point's Detach is live only while something on it can come off, and
    /// Detach All only while anything can.
    #[test]
    fn detach_follows_what_can_come_off() -> Result<(), TestError> {
        let skull = |conditions: &PieConditions| -> Result<(bool, bool), TestError> {
            let hud = resolve_slots(&crate::detach_pie::DETACH_HUD_PIE, conditions);
            let take_off = resolve_slots(&super::SELF_TAKEOFF_PIE, conditions);
            Ok((
                slot_at(&hud, Compass::North)?.enabled,
                slot_at(&take_off, Compass::NorthWest)?.enabled,
            ))
        };
        assert_eq!(skull(&PieConditions::default())?, (false, false));
        assert_eq!(
            skull(&PieConditions::new([DETACH_ALL, "detach-point-2"]))?,
            (false, true)
        );
        assert_eq!(
            skull(&PieConditions::new([DETACH_ALL, "detach-point-33"]))?,
            (true, true)
        );
        Ok(())
    }

    /// Face Towards is live only for an avatar near enough to turn towards.
    #[test]
    fn face_towards_follows_its_range() -> Result<(), TestError> {
        for near in [true, false] {
            let conditions = PieConditions::new(near.then_some(super::TARGET_FACEABLE));
            let slots = resolve_slots(&super::OTHER_MORE_PIE, &conditions);
            let face = slot_at(&slots, Compass::NorthWest)?;
            assert_eq!(face.outcome, SlotOutcome::Action("face-towards"));
            assert_eq!(face.enabled, near);
        }
        Ok(())
    }

    /// The Render sub-pie shows which standing exception is in force by greying
    /// out that slice: with no exception only "Normally" is dead, and with one
    /// the slice that would re-decide the same way is.
    #[test]
    fn render_slices_grey_out_the_decision_in_force() -> Result<(), TestError> {
        use crate::avatar_complexity::RenderOverride;

        let live = |setting: RenderOverride, at: Compass| -> Result<bool, TestError> {
            let conditions = PieConditions::new(super::render_pie_conditions(setting));
            let slots = resolve_slots(&super::OTHER_RENDER_PIE, &conditions);
            Ok(slot_at(&slots, at)?.enabled)
        };

        // No exception: Fully and Never are the two things you can decide;
        // "Normally" would clear an exception that is not there.
        assert!(live(RenderOverride::Normal, Compass::East)?);
        assert!(live(RenderOverride::Normal, Compass::West)?);
        assert!(!live(RenderOverride::Normal, Compass::North)?);

        // Pinned to full detail: Fully is the state, not an action.
        assert!(!live(RenderOverride::AlwaysFull, Compass::East)?);
        assert!(live(RenderOverride::AlwaysFull, Compass::North)?);
        assert!(live(RenderOverride::AlwaysFull, Compass::West)?);

        // Pinned to the jellydoll: likewise for Never.
        assert!(live(RenderOverride::Never, Compass::East)?);
        assert!(live(RenderOverride::Never, Compass::North)?);
        assert!(!live(RenderOverride::Never, Compass::West)?);
        Ok(())
    }

    /// Hover Height is live on both of the agent's own Appearance pies exactly
    /// where the region takes a hover height.
    #[test]
    fn hover_height_is_live_where_the_region_takes_one() -> Result<(), TestError> {
        for (pie, point) in [
            (&super::SELF_APPEARANCE_PIE, Compass::SouthWest),
            (
                &crate::attachment_menu::SELF_APPEARANCE_PIE,
                Compass::SouthEast,
            ),
        ] {
            let without = resolve_slots(pie, &PieConditions::default());
            let slot = slot_at(&without, point)?;
            assert_eq!(slot.outcome, SlotOutcome::Action("hover-height"));
            assert!(!slot.enabled);
            let with = resolve_slots(pie, &PieConditions::new([super::HOVER_HEIGHT_TAKEN]));
            assert!(slot_at(&with, point)?.enabled);
        }
        Ok(())
    }

    /// In the live viewer's actual state (the sentinel [`UNIMPLEMENTED`] is never
    /// supplied), every placeholder keeps its slot but reads disabled — so the
    /// reference menu shape is present even before the features are.
    #[test]
    fn unimplemented_entries_are_disabled_but_present() -> Result<(), TestError> {
        // No conditions held but the name being shown (no RLV) — the shape the
        // live viewer opens the other pie in has no sentinel.
        let other = resolve_slots(&AVATAR_OTHER_PIE, &PieConditions::new([TARGET_NAME_SHOWN]));
        let go_to = slot_at(&other, Compass::North)?;
        assert_eq!(go_to.outcome, SlotOutcome::Action("go-to"));
        assert!(
            !go_to.enabled,
            "Go To is a placeholder and must read disabled until it is wired"
        );
        // And it is not alone: none of the sentinel-gated leaves are enabled.
        assert!(
            !slot_at(&other, Compass::NorthWest)?.enabled,
            "Report is a placeholder and must read disabled"
        );
        // Pay is wired (viewer-money-economy-ui), gated on the person being
        // payable (`EnablePayAvatar`): shown by name and RLV's `@pay` clear.
        assert!(
            !slot_at(&other, Compass::SouthWest)?.enabled,
            "Pay must grey while the person is not payable"
        );
        let payable = resolve_slots(
            &AVATAR_OTHER_PIE,
            &PieConditions::new([TARGET_NAME_SHOWN, TARGET_PAYABLE]),
        );
        let pay = slot_at(&payable, Compass::SouthWest)?;
        assert_eq!(pay.outcome, SlotOutcome::Action("pay"));
        assert!(pay.enabled, "Pay must be live for a payable person");
        // Profile went live with the profile floater: gated only on RLV's
        // `@shownames`, like IM.
        let profile = slot_at(&other, Compass::East)?;
        assert_eq!(profile.outcome, SlotOutcome::Action("profile"));
        assert!(
            profile.enabled,
            "Profile is wired to the profile floater and must be enabled"
        );
        // Freeze and Eject follow the agent's right over the land.
        for point in [Compass::East, Compass::West] {
            let without = resolve_slots(&super::OTHER_MORE_PIE, &PieConditions::default());
            assert!(!slot_at(&without, point)?.enabled);
            let with = resolve_slots(
                &super::OTHER_MORE_PIE,
                &PieConditions::new([super::COND_MODERATE_LAND]),
            );
            assert!(slot_at(&with, point)?.enabled);
        }
        // The proof that the sentinel is what disables them: hold it, and they
        // light up. The live viewer never does this.
        let held = resolve_slots(&AVATAR_OTHER_PIE, &PieConditions::new([UNIMPLEMENTED]));
        assert!(
            slot_at(&held, Compass::North)?.enabled,
            "holding the sentinel proves it is the only thing gating the placeholder"
        );
        Ok(())
    }
}
