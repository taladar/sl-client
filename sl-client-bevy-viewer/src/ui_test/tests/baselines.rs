//! **The UI baseline tier** for the composition root: geometry that is not
//! wrong at any value but must not move by accident, recorded under
//! `baselines/sl-client-bevy-viewer/ui/` (`viewer-ui-baseline-regressions`).
//!
//! The universal and declared tiers ask whether a layout is *broken*; this one
//! asks whether it *moved*. Three families live here because only the
//! composition root can stand them up with the real English strings:
//!
//! - **each registered floater's opening rect** — where the window appears,
//!   and, for a window that declares its default size, how large;
//! - **the bottom toolbar's button order**, as laid out;
//! - **each real top-level pie's measured compass angles**, with its real
//!   labels (the fixture pie's are pinned in `sl-viewer-ui-pie-menu`).
//!
//! A fact that moves fails with the bless command in the message; re-bless
//! with `SL_VIEWER_BLESS_BASELINES=1` in the same commit as the change, so the
//! reviewer reads "this window now opens 40 px lower" as a line of the diff.

use bevy::prelude::*;
use pretty_assertions::assert_eq;

use super::super::baseline::{self, Facts};
use super::super::interact::InteractionTest;
use super::super::{LayoutTest, TestError, find_by_name, settle, settle_until_still};
use super::{ELEMENT_SETTLE_FRAMES, install_cell_strings, spawn_registered_floater};
use crate::floater::{FloaterElement, SPEC_FONT_SIZE};
use crate::floaters::FLOATERS;
use crate::pie_menu::{
    Compass, OpenPieMenu, PieContent, PieGeometry, PieMenuDef, PieMenuPlugin, PiePlacement,
    ui_offset,
};
use crate::ui_element::ElementCx;

/// The crate every subject here is filed under.
const BASELINE_CRATE: &str = "sl-client-bevy-viewer";

/// The tier every subject here is filed under.
const BASELINE_TIER: &str = "ui";

/// The bottom toolbar's subject.
const TOOLBAR_SUBJECT: &str = "bottom-toolbar";

/// The prefix of a floater's subject: `floater-<id>`.
const FLOATER_PREFIX: &str = "floater-";

/// **The real pies with a baseline, and why each has one.** `(subject, menu,
/// reason)`.
///
/// The top-level pies only: a sub-pie opens on the same ring, so its compass
/// angles are the root's, and its addresses are pinned by each menu's own
/// address table.
const PIES: &[(&str, &PieMenuDef, &str)] = &[
    (
        "pie-object",
        &crate::object_menu::OBJECT_PIE,
        "the right-click on a prim, the pie a user opens most",
    ),
    (
        "pie-avatar-other",
        &crate::avatar_menu::AVATAR_OTHER_PIE,
        "the right-click on another resident: profile, IM, pay, mute by hand",
    ),
    (
        "pie-avatar-self",
        &crate::avatar_menu::AVATAR_SELF_PIE,
        "the right-click on the own avatar: stand, appearance, reset",
    ),
    (
        "pie-land",
        &crate::land_menu::LAND_PIE,
        "the right-click on the ground: sit here, about land, create",
    ),
    (
        "pie-attachment-self",
        &crate::attachment_menu::ATTACHMENT_SELF_PIE,
        "the right-click on a worn attachment: edit, detach, drop",
    ),
    (
        "pie-attachment-other",
        &crate::attachment_menu::ATTACHMENT_OTHER_PIE,
        "the right-click on someone else's attachment",
    ),
];

/// How far a recorded window edge or size may move, in logical pixels.
///
/// The rect is laid out from a declared position and size plus the chrome
/// around them, and `bevy_ui` rounds every edge to a whole pixel; a pixel
/// admits the rounding and nothing a hand could notice.
const PIXEL_TOLERANCE: f64 = 1.0;

/// How far a recorded pie angle may move, in degrees — the fixture pie's
/// tolerance, for the same reason (`DEGREE_TOLERANCE` in
/// `sl-viewer-ui-pie-menu`): half a pixel of rounding on each axis at the
/// smallest label ring is 0.62°.
const DEGREE_TOLERANCE: f64 = 1.0;

/// Half a slice, in degrees — the branch cut of a recorded angle, midway
/// between two compass points so the east label never sits on the seam.
const HALF_SLICE_DEGREES: f32 = 22.5;

/// Where a pie is opened: the centre of the harness's 1600×1200 window, so no
/// pie is clamped inward and every one is measured on the same footing.
const PIE_AT: Vec2 = Vec2::new(800.0, 600.0);

/// The cell a floater's opening rect is recorded in: native strings at the
/// font size every `FloaterSpec` is written for, which is the size the live
/// windows build their content at. A larger font grows a declared window
/// (`FloaterSpec::at_font_size`), and that cell is the sweeps' business.
const FLOATER_CELL: ElementCx = ElementCx {
    font_size: SPEC_FONT_SIZE,
    ..ElementCx::new()
};

/// A floater's subject id.
fn floater_subject(floater: &FloaterElement) -> String {
    format!("{FLOATER_PREFIX}{}", floater.id)
}

/// The laid-out rect of the named node, in logical pixels: `(top-left, size)`.
fn logical_rect(app: &mut App, name: &str) -> Result<(Vec2, Vec2), TestError> {
    let entity = find_by_name(app, name).ok_or_else(|| format!("no node named `{name}`"))?;
    let node = app
        .world()
        .get::<ComputedNode>(entity)
        .ok_or_else(|| format!("`{name}` has not been laid out"))?;
    let transform = app
        .world()
        .get::<UiGlobalTransform>(entity)
        .ok_or_else(|| format!("`{name}` has no transform"))?;
    let scale = node.inverse_scale_factor();
    let width = node.size.x * scale;
    let height = node.size.y * scale;
    let centre = transform.translation;
    let left = centre.x.mul_add(scale, -width / 2.0);
    let top = centre.y.mul_add(scale, -height / 2.0);
    Ok((Vec2::new(left, top), Vec2::new(width, height)))
}

/// One floater's baselined facts: where it opens, how it is sized, and — when
/// it declares a default size — the size it opens at.
///
/// A content-sized window records no size. Its size is its content's, so
/// recording it would fail every commit that adds a checkbox to the window —
/// a content detector, which teaches everyone to re-bless without reading. A
/// window switching between the two is recorded, though (`sizing`), because
/// that changes whether its size can be remembered at all.
fn floater_facts(floater: &FloaterElement) -> Result<Facts, TestError> {
    let mut app = spawn_registered_floater(LayoutTest::new(), floater, FLOATER_CELL);
    let (origin, size) = logical_rect(&mut app, &format!("floater:{}", floater.id))?;
    let mut facts = Facts::new();
    facts.vec2("window.origin", origin, PIXEL_TOLERANCE);
    if (floater.spec)().default_size.is_some() {
        facts.text("window.sizing", "declared");
        facts.vec2("window.size", size, PIXEL_TOLERANCE);
    } else {
        facts.text("window.sizing", "content");
    }
    Ok(facts)
}

/// **Every registered floater opens where it was recorded opening.**
///
/// A window's opening spot is learned: a user who opens the inventory a few
/// times a session reaches for where it appears before it has drawn. Nothing
/// is wrong if it opens 60 px further right, and a refactor of the floater
/// manager, of a spec, or of the inset maths can do it for free.
#[test]
fn every_floater_opens_at_its_recorded_rect() -> Result<(), TestError> {
    let mut failures = Vec::new();
    for floater in FLOATERS {
        let facts = floater_facts(floater)?;
        if let Err(error) = baseline::check_subject(
            BASELINE_CRATE,
            BASELINE_TIER,
            &floater_subject(floater),
            facts,
        ) {
            failures.push(error.to_string());
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

/// **The bottom toolbar keeps its button order, as laid out.**
///
/// The order is the bar's table (`TOOLBAR_BUTTONS`), and the toolbar's own
/// tests pin which buttons are wired; this pins the order a user *sees*,
/// read back off the laid-out row, so a reorder — in the table, or in a
/// layout change that reverses the row — is a line in the diff.
///
/// Positions are not recorded: each button is as wide as its label, so a
/// position is a fact about the font. The order and the side of the state
/// slot are what a hand finds the buttons by.
#[test]
fn the_bottom_toolbar_keeps_its_button_order() -> Result<(), TestError> {
    let mut app = LayoutTest::new().build();
    install_cell_strings(&mut app, ElementCx::new());
    app.add_systems(
        Startup,
        crate::bottom_toolbar::spawn_bottom_toolbar.after(crate::ui::UiScaffoldSystems::SpawnRoot),
    );
    settle_until_still(&mut app, ELEMENT_SETTLE_FRAMES);

    let mut buttons: Vec<(f32, String)> = Vec::new();
    let mut query = app.world_mut().query::<(&Name, &UiGlobalTransform)>();
    for (name, transform) in query.iter(app.world()) {
        if let Some(action) = name.as_str().strip_prefix("bottom-toolbar-button:") {
            buttons.push((transform.translation.x, action.to_owned()));
        }
    }
    if buttons.is_empty() {
        return Err("the toolbar laid out no buttons".into());
    }
    buttons.sort_by(|a, b| a.0.total_cmp(&b.0));
    let first = buttons.first().map_or(0.0, |button| button.0);
    let (slot, _size) = logical_rect(&mut app, "bottom-toolbar-state-slot")?;
    let order: Vec<&str> = buttons.iter().map(|(_x, action)| action.as_str()).collect();

    let mut facts = Facts::new();
    facts.text("buttons.order", order.join(" "));
    facts.text(
        "state-slot.side",
        if slot.x < first {
            "leading"
        } else {
            "trailing"
        },
    );
    // Through `Display`, which lists each moved fact on a line of its own.
    baseline::check_subject(BASELINE_CRATE, BASELINE_TIER, TOOLBAR_SUBJECT, facts)
        .map_err(|error| error.to_string())?;
    Ok(())
}

/// Every condition a pie's root level names — the set it is opened with, so
/// every slot that can hold an entry does, and an autohide chain shows its
/// first member.
fn root_conditions(menu: &PieMenuDef) -> Vec<&'static str> {
    let mut conditions = Vec::new();
    for entry in menu.entries {
        let candidates: &[crate::pie_menu::PieAction] = match &entry.content {
            PieContent::Action(action) => core::slice::from_ref(action),
            PieContent::Chain(members) | PieContent::ChainThenSubPie { members, .. } => members,
            PieContent::SubPie(_) => &[],
        };
        for when in candidates.iter().filter_map(|action| action.when) {
            if !conditions.contains(&when) {
                conditions.push(when);
            }
        }
    }
    conditions
}

/// Open `menu` the way the viewer opens one — the whole [`PieMenuPlugin`], an
/// [`OpenPieMenu`] request, the real English strings — and settle it into
/// place.
fn open_pie(menu: &'static PieMenuDef) -> Result<App, TestError> {
    let mut app = InteractionTest::new().build();
    crate::i18n_keys::install_english_strings(&mut app);
    // The plugin's `build` writes its shader with `load_internal_asset!`, which
    // needs the store a CPU-only app has no renderer to create.
    app.init_asset::<Shader>();
    app.add_plugins(PieMenuPlugin);
    settle(&mut app);
    app.world_mut().write_message(OpenPieMenu {
        menu,
        at: PIE_AT,
        element: "baseline",
        conditions: root_conditions(menu),
    });
    // Spawn, measure, fit, then the two agreeing placement frames the reveal
    // waits for.
    for _frame in 0..6 {
        app.update();
    }
    let pie = find_by_name(&mut app, "pie-menu").ok_or("the pie did not open")?;
    let placed = app
        .world()
        .get::<PiePlacement>(pie)
        .is_some_and(|placement| placement.placed);
    if !placed {
        return Err("the pie never settled into place".into());
    }
    Ok(app)
}

/// One pie's baselined facts: which compass points hold an entry, the
/// measured angle to each label, and the dead zone.
///
/// Measured exactly as the fixture pie's are
/// (`the_fixture_pie_keeps_its_measured_angles`): from the root's centre, in
/// the y-up frame the compass is stated in, with the branch cut half a slice
/// below east. Radii are not recorded: the ring grows to fit the measured
/// labels, so a radius is a fact about the font.
fn pie_facts(menu: &'static PieMenuDef) -> Result<Facts, TestError> {
    let mut app = open_pie(menu)?;
    let root = find_by_name(&mut app, "pie-menu").ok_or("the pie did not open")?;
    let centre = app
        .world()
        .get::<UiGlobalTransform>(root)
        .ok_or("the pie has not been laid out")?
        .translation;
    let mut facts = Facts::new();
    let mut occupied: Vec<&'static str> = Vec::new();
    for point in Compass::ALL {
        let Some(label) = find_by_name(&mut app, &format!("pie-label:{}", point.name())) else {
            continue;
        };
        let at = app
            .world()
            .get::<UiGlobalTransform>(label)
            .ok_or("a spawned label has not been laid out")?
            .translation;
        occupied.push(point.name());
        let offset = ui_offset(Vec2::new(at.x - centre.x, at.y - centre.y));
        let degrees = (offset.to_angle().to_degrees() + HALF_SLICE_DEGREES).rem_euclid(360.0)
            - HALF_SLICE_DEGREES;
        facts.float(
            &format!("label.{}.angle-deg", point.name()),
            degrees,
            DEGREE_TOLERANCE,
        );
    }
    facts.text("slots.occupied", occupied.join(" "));
    let geometry = app
        .world()
        .get::<PieGeometry>(root)
        .ok_or("the pie lost its geometry")?;
    facts.float("geometry.dead-zone-px", geometry.dead_zone, PIXEL_TOLERANCE);
    Ok(facts)
}

/// **Every real pie keeps its measured angles**, with its real labels.
///
/// Each menu's address table pins *which* compass point an action is declared
/// at. This pins where those points come out after real layout, with the
/// English the user reads: the fixture pie's labels are its keys, short and
/// even, and a label four times as long as its neighbour is where a box
/// measured off-centre would first show.
#[test]
fn every_real_pie_keeps_its_measured_angles() -> Result<(), TestError> {
    let mut failures = Vec::new();
    for (subject, menu, _why) in PIES {
        if let Err(error) =
            baseline::check_subject(BASELINE_CRATE, BASELINE_TIER, subject, pie_facts(menu)?)
        {
            failures.push(error.to_string());
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

/// Every pie subject says why it is baselined, and none is listed twice.
#[test]
fn every_pie_subject_has_a_reason() {
    let mut subjects: Vec<&str> = PIES.iter().map(|(subject, _menu, _why)| *subject).collect();
    for (subject, _menu, why) in PIES {
        assert!(!why.is_empty(), "`{subject}` is baselined without a reason");
    }
    let total = subjects.len();
    subjects.sort_unstable();
    subjects.dedup();
    assert_eq!(subjects.len(), total, "a pie subject is listed twice");
}

/// **No baseline file outlives its subject**: a floater removed or renamed, a
/// pie dropped from [`PIES`], leaves no recording behind.
#[test]
fn no_ui_baseline_is_an_orphan() -> Result<(), TestError> {
    let floaters: Vec<String> = FLOATERS.iter().map(floater_subject).collect();
    let mut known: Vec<&str> = floaters.iter().map(String::as_str).collect();
    known.push(TOOLBAR_SUBJECT);
    known.extend(PIES.iter().map(|(subject, _menu, _why)| *subject));
    assert_eq!(
        baseline::orphans(BASELINE_CRATE, BASELINE_TIER, &known)?,
        Vec::<String>::new(),
        "a committed baseline names a subject nothing baselines any more — delete the file, or \
         put the subject back"
    );
    Ok(())
}
