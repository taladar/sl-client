//! The **land / terrain** context / pie menu (`viewer-land-context-menu`): the
//! entry set offered when bare terrain is the pick target, and the dispatch of
//! each entry.
//!
//! This is the *entries*, not the widget — the radial widget is
//! [`crate::pie_menu`], and this module declares the [`PieMenuDef`] plus the
//! systems that open and act on it, exactly as [`crate::avatar_menu`] and
//! [`crate::object_menu`] do for their targets. The tree reproduces the
//! reference viewer's `menu_pie_land.xml` (shared by every skin — Vintage
//! overrides none) at the reference compass positions: reference slice order
//! maps East → NorthEast → … → SouthEast, the same slot convention every other
//! pie here follows.
//!
//! # What is wired, and what is a disabled placeholder
//!
//! Most of the reference's land actions belong to features this viewer does not
//! have yet. Those sit **in their reference compass positions but disabled**,
//! gated on the never-supplied [`UNIMPLEMENTED`] sentinel, so the menu's shape
//! (the muscle memory) is laid down now and each slice lights up when its
//! feature lands — one `when` edit, address unchanged:
//!
//! - **Edit Terrain** opens the Build Tools floater on the Land tool, whose
//!   panel carries the six terraform brushes and the parcel subdivide / join
//!   (`sl_viewer_edit::edit_land`).
//! - **Go Here** waits for autopilot.
//! - **Mute Part. Own.** waits for particle picking
//!   (`viewer-particle-pick-mute`), like the object pie's twin slice.
//!
//! **Buy Pass** → the pass to the parcel under the click
//! (`sl_viewer_places::about_land`'s `BuyParcelPassAt` handler), the
//! reference's `Land.BuyPass`: confirmed with `LandBuyPass`, then bought. The
//! slice is lit by the reference's `Land.EnableBuyPass` — the parcel sells
//! passes and no ban line said the agent is banned from it — when the parcel
//! under the click is known, and lit for a parcel not yet known, which the
//! simulator's record then decides.
//!
//! **Buy This Land** → the Buy Land window (`sl_viewer_money::buy_land`) on
//! the parcel under the clicked point, the reference's `Land.BuyLand`. It is
//! not greyed by the reference's `canAgentBuyParcel`: the window says why a
//! parcel cannot be bought.
//!
//! Wired for real: **Create** → the Build Tools floater on the Create tool
//! ([`crate::edit_tool::open_build_tools_with`]), the reference's `Land.Build`:
//! the next click on this ground rezzes the base type the create panel offers.
//!
//! **Sit Here** → ground sit ([`Command::SitOnGround`]),
//! standing the avatar up first when it is object-seated, as the reference's
//! `Land.Sit` does. The reference then *autopilots* to the clicked point and
//! sits there; without autopilot (`Go Here` above) ours sits in place — the
//! deliberate simplification, upgraded when autopilot lands.
//!
//! **About Land…** → the About Land floater ([`crate::about_land`]) on the
//! parcel the right-click landed on. The clicked ground point is stashed
//! ([`LandMenuTarget`]) when the pie opens and resolved to a parcel by testing
//! each of the current region's parcel membership bitmaps
//! (`about_land_target`); a click that lands off the current region's parcels
//! falls back to the agent's own parcel.
//!
//! # How a pick reaches here
//!
//! [`crate::avatar_menu`]'s right-click resolver owns the gesture and the
//! occlusion order (UI, then HUD, then world). The world resolution is the
//! GPU ID-buffer pick ([`crate::gpu_pick`]): the terrain patches carry the
//! class-3 pick tag, the depth test arbitrates against avatars and objects
//! (a hill *in front of* either wins, exactly like the reference's unified
//! first-hit pick), and the clicked ground point is the depth unprojection.
//!
//! Reference (Firestorm, read-only): `menu_pie_land.xml` (the compass
//! positions), `lltoolpie.cpp` (the land pick), `llviewermenu.cpp`
//! (`LLLandSit` and friends).

use bevy::prelude::*;
use sl_client_bevy::{Command, SlAgentParcel, SlCommand};
use sl_viewer_intents::{BuyLandParcel, BuyParcelPassAt, OpenBuyLand};

use crate::about_land::{AboutLandSubject, KnownParcels, OpenAboutLand, PassBans};
use crate::edit_tool::BuildToolsSurfaces;
use crate::menu::UNIMPLEMENTED;
use crate::object_menu::SELF_CAN_BUILD;
use crate::pie_menu::{Compass, OpenPieMenu, PieAction, PieContent, PieEntry, PieMenuDef};
use crate::ui_element::UiAction;
use crate::world_api::rlv_gate::RlvGate;
use crate::world_api::{EditTool, SelfGroundSit};

/// The `element` the land pie attributes its [`UiAction`]s to.
pub const LAND_MENU_ELEMENT: &str = "land-menu";

/// The land pie. See `menu_pie_land.xml`: About Land, Create, Go Here, Sit
/// Here, Mute Part. Own., Buy Pass, Edit Terrain, Buy This Land (reference
/// slots 0..7 → compass East..SouthEast).
pub static LAND_PIE: PieMenuDef = PieMenuDef {
    label_key: "pie-land-land",
    entries: &[
        PieEntry {
            at: Compass::East,
            content: PieContent::Action(PieAction {
                label_key: "pie-land-about-land",
                action: "about-land",
                when: None,
            }),
        },
        PieEntry {
            at: Compass::NorthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-land-create",
                action: "build",
                // Only RLV's `canBuild`, as the object pie's twin slice: the
                // reference's `EnableEdit` asks whether the current *selection*
                // is editable, which says nothing about whether one may build
                // here, and the parcel's build rights are the simulator's to
                // enforce on the `ObjectAdd`.
                when: Some(SELF_CAN_BUILD),
            }),
        },
        PieEntry {
            at: Compass::North,
            content: PieContent::Action(PieAction {
                label_key: "pie-land-go-here",
                action: "go-here",
                when: Some(UNIMPLEMENTED),
            }),
        },
        // The reference enables Sit Here whenever the pick has a valid position
        // (`Land.CanSit`), which an open pie always has here; RLV's `@sit` and
        // `@unsit` are what can still take it away (`LLLandSit`).
        PieEntry {
            at: Compass::NorthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-land-sit-here",
                action: "sit-here",
                when: Some(SELF_CAN_SIT_GROUND),
            }),
        },
        PieEntry {
            at: Compass::West,
            content: PieContent::Action(PieAction {
                label_key: "pie-land-mute-part-own",
                action: "mute-particles",
                when: Some(UNIMPLEMENTED),
            }),
        },
        PieEntry {
            at: Compass::SouthWest,
            content: PieContent::Action(PieAction {
                label_key: "pie-land-buy-pass",
                action: "buy-pass",
                // The reference's `Land.EnableBuyPass`: a parcel that sells
                // passes, to an agent not banned from it.
                when: Some(PARCEL_SELLS_PASS),
            }),
        },
        // The reference's `Land.Edit` -> `LLLandEdit`: show the build floater
        // and select the land tool. Always offered; whether this ground may
        // actually be sculpted is the simulator's answer to the brush stroke.
        PieEntry {
            at: Compass::South,
            content: PieContent::Action(PieAction {
                label_key: "pie-land-edit-terrain",
                action: "edit-terrain",
                when: None,
            }),
        },
        PieEntry {
            at: Compass::SouthEast,
            content: PieContent::Action(PieAction {
                label_key: "pie-land-buy-this-land",
                action: "buy-land",
                when: None,
            }),
        },
    ],
};

// ---------------------------------------------------------------------------
// The widget-facing wiring: open request → open pie → dispatch.
// ---------------------------------------------------------------------------

/// A resolved request to open the land pie at screen point `at`.
///
/// Written by the shared right-click resolver in [`crate::avatar_menu`] once a
/// right-click has resolved to bare terrain nearer than any avatar or object,
/// and consumed by `open_land_menu`. Unlike the object and avatar pies the
/// land pie needs no target stash yet: its one wired action (Sit Here) is
/// global. The clicked ground *position* joins the open request when the first
/// action that consumes it (Go Here, Buy Pass) goes live.
#[derive(Message, Debug, Clone, Copy)]
pub struct OpenLandMenu {
    /// Where to centre the pie, in logical pixels.
    pub at: Vec2,
    /// The world-space ground point the right-click landed on — the subject the
    /// About Land slice resolves to a parcel.
    pub point: Vec3,
}

/// The world-space ground point the currently-open land pie was opened on,
/// stashed by `open_land_menu` so a slice picked later (`handle_land_menu_actions`)
/// can act on it. The land pie carries no target entity; this is its equivalent.
#[derive(Resource, Debug, Default)]
pub struct LandMenuTarget {
    /// The world-space ground point of the pick, or `None` before any pick.
    pub point: Option<Vec3>,
}

/// The plugin wiring the land context menu into the viewer.
#[derive(Debug, Clone, Copy, Default)]
pub struct LandMenuPlugin;

impl Plugin for LandMenuPlugin {
    /// Register the open request and the systems that turn a resolved terrain
    /// pick into an open pie and a picked slice into a command.
    fn build(&self, app: &mut App) {
        app.add_message::<OpenLandMenu>()
            .add_message::<OpenBuyLand>()
            .add_message::<BuyParcelPassAt>()
            .init_resource::<LandMenuTarget>()
            .init_resource::<PassBans>()
            .add_systems(Update, (open_land_menu, handle_land_menu_actions).chain());
    }
}

/// Holds unless RLV forbids sitting on the ground (`@sit`, or `@unsit` while
/// seated) — enables Sit Here.
pub const SELF_CAN_SIT_GROUND: &str = "self-can-sit-ground";

/// Holds when the parcel under the click sells passes to the agent, or is not
/// known yet (the simulator's record then decides) — enables Buy Pass.
pub const PARCEL_SELLS_PASS: &str = "parcel-sells-pass";

/// The land pie's conditions: only what RLV leaves of Create and Sit Here,
/// every other live slice (About Land, Edit Terrain) being unconditional and
/// every placeholder gated on the never-supplied [`UNIMPLEMENTED`].
fn land_conditions(rlv: &RlvGate<'_, '_>) -> Vec<&'static str> {
    let mut conditions = Vec::new();
    if rlv.allows(|rlv| rlv.can_ground_sit()) {
        conditions.push(SELF_CAN_SIT_GROUND);
    }
    if rlv.allows(|rlv| rlv.can_build()) {
        conditions.push(SELF_CAN_BUILD);
    }
    conditions
}

/// Turn a resolved terrain pick into an open pie.
fn open_land_menu(
    mut requests: MessageReader<OpenLandMenu>,
    mut pies: MessageWriter<OpenPieMenu>,
    mut target: ResMut<LandMenuTarget>,
    rlv: RlvGate,
    parcels: KnownParcels,
) {
    for request in requests.read() {
        target.point = Some(request.point);
        let mut conditions = land_conditions(&rlv);
        let local = crate::coords::bevy_to_sl_vec(request.point);
        if parcels.pass_offered_at(local.x, local.y) {
            conditions.push(PARCEL_SELLS_PASS);
        }
        pies.write(OpenPieMenu {
            menu: &LAND_PIE,
            at: request.at,
            element: LAND_MENU_ELEMENT,
            conditions,
        });
    }
}

/// Dispatch a picked land-menu slice to the command behind it.
///
/// Every slice but Go Here and Mute Part. Own. is wired; those two are
/// disabled placeholders that never emit, so the fall-through is intentionally
/// silent.
fn handle_land_menu_actions(
    mut actions: MessageReader<UiAction>,
    (parcel, rlv): (Res<SlAgentParcel>, RlvGate),
    target: Res<LandMenuTarget>,
    mut ground_sit: ResMut<SelfGroundSit>,
    mut build_tools: BuildToolsSurfaces,
    mut commands: MessageWriter<SlCommand>,
    (mut about_land, mut buy_land, mut buy_pass): (
        MessageWriter<OpenAboutLand>,
        MessageWriter<OpenBuyLand>,
        MessageWriter<BuyParcelPassAt>,
    ),
) {
    for action in actions.read() {
        if action.element != LAND_MENU_ELEMENT {
            continue;
        }
        // A restriction that arrived while the pie was open refuses what its
        // slice was lit for.
        let lit = land_conditions(&rlv);
        let refused = match action.action {
            "sit-here" => !lit.contains(&SELF_CAN_SIT_GROUND),
            "build" => !lit.contains(&SELF_CAN_BUILD),
            _other => false,
        };
        if refused {
            info!("land menu: RLV forbids {:?}", action.action);
            continue;
        }
        match action.action {
            // Create (the reference's `Land.Build` → `LLLandBuild`): open the
            // Build Tools floater on the Create tool, so the next click on this
            // ground rezzes. The reference also deselects the *parcel* first;
            // this viewer holds no parcel selection to drop.
            "build" => {
                build_tools.open_with(EditTool::Create);
            }
            // The reference's `LLLandEdit`: the same floater, on the land tool.
            "edit-terrain" => {
                build_tools.open_with(EditTool::SelectLand);
            }
            "sit-here" => {
                // The reference's `LLLandSit` stands an already-seated avatar up
                // before sitting on the ground; an object-seated avatar would
                // otherwise ignore the ground-sit control bit.
                if parcel.seated_on.is_some() {
                    commands.write(SlCommand(Command::Stand));
                }
                ground_sit.sitting = true;
                commands.write(SlCommand(Command::SitOnGround));
            }
            "about-land" => {
                // Open on the clicked ground point: the simulator resolves which
                // parcel contains it (so a click on *any* parcel opens on that
                // parcel, not just one already fetched). The current region's
                // terrain sits at the scene origin, so the Bevy world point
                // converts straight to region-local metres. With no point (should
                // not happen for a land pick) fall back to the agent's parcel.
                if let Some(point) = target.point {
                    let local = crate::coords::bevy_to_sl_vec(point);
                    about_land.write(OpenAboutLand {
                        subject: AboutLandSubject::AtPoint {
                            x: local.x,
                            y: local.y,
                        },
                        read_only: false,
                    });
                } else if let Some(parcel) = parcel.current.as_ref() {
                    about_land.write(OpenAboutLand {
                        subject: AboutLandSubject::CurrentParcel(parcel.local_id),
                        read_only: false,
                    });
                }
            }
            // The reference's `LLLandBuy`: the parcel under the click, the
            // agent's own without one.
            "buy-land" => {
                let parcel = target.point.map_or(BuyLandParcel::AgentParcel, |point| {
                    let local = crate::coords::bevy_to_sl_vec(point);
                    BuyLandParcel::AtPoint {
                        x: local.x,
                        y: local.y,
                    }
                });
                buy_land.write(OpenBuyLand {
                    parcel,
                    for_group: false,
                });
            }
            // The reference's `LLLandBuyPass`: the pass to the parcel under
            // the click, confirmed before it is bought.
            "buy-pass" => {
                if let Some(point) = target.point {
                    let local = crate::coords::bevy_to_sl_vec(point);
                    buy_pass.write(BuyParcelPassAt {
                        x: local.x,
                        y: local.y,
                    });
                }
            }
            // Every other slice is a disabled placeholder: no behaviour yet.
            _other => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{LAND_PIE, PARCEL_SELLS_PASS, SELF_CAN_BUILD, SELF_CAN_SIT_GROUND};
    use crate::menu::UNIMPLEMENTED;
    use crate::pie_menu::{
        Compass, PieAddress, PieConditions, ResolvedSlot, SlotOutcome, addresses, resolve_slots,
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

    /// **The land pie's address table, pinned.**
    ///
    /// Moving any land action to a different compass position re-teaches every
    /// user who learned this menu with their hand; this table makes that a loud
    /// diff. If a move is intended, change the table in the same reviewed
    /// commit.
    #[test]
    fn land_pie_keeps_every_address() {
        use Compass::{East, North, NorthEast, NorthWest, South, SouthEast, SouthWest, West};
        let expected: Vec<(&str, Vec<Compass>)> = vec![
            ("about-land", vec![East]),
            ("build", vec![NorthEast]),
            ("go-here", vec![North]),
            ("sit-here", vec![NorthWest]),
            ("mute-particles", vec![West]),
            ("buy-pass", vec![SouthWest]),
            ("edit-terrain", vec![South]),
            ("buy-land", vec![SouthEast]),
        ];
        let actual: Vec<(&str, Vec<Compass>)> = addresses(&LAND_PIE)
            .into_iter()
            .map(|(action, PieAddress(path))| (action, path))
            .collect();
        assert_eq!(
            actual, expected,
            "a land pie action moved — if intended, bless it by editing this table"
        );
    }

    /// The land pie declares no two entries at one compass position — a silent
    /// overwrite whose winner would depend on declaration order.
    #[test]
    fn no_two_entries_share_a_position() {
        for point in Compass::ALL {
            let count = LAND_PIE
                .entries
                .iter()
                .filter(|entry| entry.at == point)
                .count();
            assert!(
                count <= 1,
                "the land pie declares {count} entries at {}",
                point.name()
            );
        }
    }

    /// In the live viewer's actual state (RLV allowing everything, so the
    /// opener states both RLV keys), the wired slices are live and every
    /// remaining placeholder keeps its slot but reads disabled — the
    /// reference menu shape present before the features are.
    #[test]
    fn wired_slices_are_live_and_placeholders_are_disabled() -> Result<(), TestError> {
        let plain = resolve_slots(
            &LAND_PIE,
            &PieConditions::new([SELF_CAN_SIT_GROUND, SELF_CAN_BUILD]),
        );
        let sit = slot_at(&plain, Compass::NorthWest)?;
        assert_eq!(sit.outcome, SlotOutcome::Action("sit-here"));
        assert!(sit.enabled, "Sit Here must be live while RLV allows it");
        // About Land is wired (viewer-parcel-options-general): live unconditionally.
        let about = slot_at(&plain, Compass::East)?;
        assert_eq!(about.outcome, SlotOutcome::Action("about-land"));
        assert!(about.enabled, "About Land must be live unconditionally");
        // Create is wired (viewer-build-tools-default-to-create): live
        // unconditionally, like the object pie's twin slice.
        let create = slot_at(&plain, Compass::NorthEast)?;
        assert_eq!(create.outcome, SlotOutcome::Action("build"));
        assert!(create.enabled, "Create must be live unconditionally");
        // Edit Terrain is wired (viewer-terrain-edit-brushes): live
        // unconditionally — whether this ground may actually be sculpted is the
        // simulator's answer to the brush stroke, not a menu condition.
        let terrain = slot_at(&plain, Compass::South)?;
        assert_eq!(terrain.outcome, SlotOutcome::Action("edit-terrain"));
        assert!(terrain.enabled, "Edit Terrain must be live unconditionally");
        // Buy This Land is wired (viewer-money-economy-ui): live
        // unconditionally — the window says why a parcel cannot be bought.
        let buy = slot_at(&plain, Compass::SouthEast)?;
        assert_eq!(buy.outcome, SlotOutcome::Action("buy-land"));
        assert!(buy.enabled, "Buy This Land must be live unconditionally");
        // Buy Pass is wired (viewer-land-transactions): lit by the parcel's
        // pass list, greyed without it.
        let no_pass = slot_at(&plain, Compass::SouthWest)?;
        assert_eq!(no_pass.outcome, SlotOutcome::Action("buy-pass"));
        assert!(
            !no_pass.enabled,
            "Buy Pass must grey on a parcel selling none"
        );
        let passes = resolve_slots(&LAND_PIE, &PieConditions::new([PARCEL_SELLS_PASS]));
        assert!(
            slot_at(&passes, Compass::SouthWest)?.enabled,
            "Buy Pass must be live on a parcel selling passes"
        );
        for (point, name) in [
            (Compass::North, "Go Here"),
            (Compass::West, "Mute Part. Own."),
        ] {
            assert!(
                !slot_at(&plain, point)?.enabled,
                "{name} is a placeholder and must read disabled until it is wired"
            );
        }
        // RLV's `@sit` / `@rez` answers withheld: Sit Here and Create grey.
        let refused = resolve_slots(&LAND_PIE, &PieConditions::default());
        assert!(
            !slot_at(&refused, Compass::NorthWest)?.enabled,
            "Sit Here must grey when RLV forbids sitting on the ground"
        );
        assert!(
            !slot_at(&refused, Compass::NorthEast)?.enabled,
            "Create must grey when RLV forbids building"
        );
        // The proof that the sentinel is what disables the placeholders: hold it,
        // and they light up. The live viewer never does this.
        let held = resolve_slots(&LAND_PIE, &PieConditions::new([UNIMPLEMENTED]));
        assert!(
            slot_at(&held, Compass::North)?.enabled,
            "holding the sentinel proves it is the only thing gating a placeholder"
        );
        Ok(())
    }
}
