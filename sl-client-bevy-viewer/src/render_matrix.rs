//! The render **context matrix** (`viewer-render-context-matrix`): every
//! registered subject, captured on its own and then under the contexts it
//! declares, each cell read against a rule rather than a golden image.
//!
//! - **R0, canonical**: every subject once, on the bare rig. Its silhouette is
//!   *measured* — the geometry tier tessellates the same scene, its bounds are
//!   projected through the very camera that draws the frame — and the pixels
//!   inside it must differ from the frame's own sampled background. A scene that
//!   renders nothing at all fails, for every subject at once.
//! - **R1, single axis**: every subject under every value of every axis it lists
//!   in `applies` — an eye under, grazing or over the sea; the four times of
//!   day; a mirror beside it; an opaque or translucent wall in front of or
//!   behind it. `crate::render_stage` stages the cell and its `expectation()`
//!   says what it must read.
//! - **R2, curated pairs**: the combinations worth their capture — the rack's
//!   eyes with a wall behind (whether each face is see-through, not merely
//!   drawn), a mirror under the sea, an avatar under fogged water, a glow prim
//!   over the sea, a translucent box in a mirror over the sea and grazing the
//!   sea with a wall behind, a texture animation in a sunlit mirror.
//! - **All pairs**, opt-in (`SL_VIEWER_RENDER_MATRIX=full`): every subject under
//!   every pair of its axes, generated.
//!
//! Each sweep declares a **capture budget**, and the registry guard fails when a
//! new subject or axis would exceed it — before anyone pays the GPU time.
//!
//! Scenes that stage the whole frame (the skies, the seas, terrain, the light
//! and reflection scenes whose subject *is* an interaction) carry no subject and
//! are listed here with their reasons; a registry guard fails when the list and
//! the registry disagree, so a new scene must choose a side.

use bevy::prelude::*;

use crate::pixel_oracle::{
    Frame, Silhouette, corner_background, coverage_not_background, differing_pixels, health,
};
use crate::render_readback::{Projected, capture};
use crate::render_scene::{
    ActorKind, Axis, ContextSet, Eye, Layering, RenderScene, SCENES, SceneCx, TimeOfDay, Toggle,
    Viewpoint, scene_root_transform,
};
use crate::render_stage::{
    CellOutcome, CellRigs, coverage_floor, measured_bounds, run_cell, silhouette,
};
use crate::render_test::TestError;

/// How far a corner pixel may sit from the corners' own mean before the
/// corners stop counting as one background — at which point the subject has
/// filled the screen and coverage against them would measure nothing.
const CORNER_UNIFORMITY: f32 = 0.05;

/// The scenes with no subject, each with its reason. A scene is a subject or in
/// this list; the registry guard below holds the two to that.
const SELF_STAGED: &[(&str, &str)] = &[
    (
        "sky-sunrise",
        "the sky is the frame; there is no silhouette",
    ),
    ("sky-midday", "the sky is the frame; there is no silhouette"),
    ("sky-sunset", "the sky is the frame; there is no silhouette"),
    (
        "sky-midnight",
        "the sky is the frame; there is no silhouette",
    ),
    ("terrain-patch", "the ground fills the frame"),
    ("terrain-patch-seam", "the ground fills the frame"),
    (
        "water-surface",
        "the sea fills the frame; its own tests read through it",
    ),
    (
        "water-straddling-translucent-prim",
        "covered by its own waterline test",
    ),
    (
        "water-translucent-cap-pair",
        "covered by its own sealed-plate test",
    ),
    (
        "projector-light-on-wall",
        "the subject is light on a wall, not a solid; its cell is the lit region",
    ),
    (
        "point-light-between-prims",
        "the subject is falloff between prims, not a solid",
    ),
    (
        "metallic-sphere-among-prims",
        "covered by the mirror's own reflection test",
    ),
    (
        "particles-fountain",
        "a falling cloud's bounds leave the frame; the timeline tier covers its \
         motion, and its pixels await a staged particle cell",
    ),
];

/// The most axes a subject may declare: past four, its all-pairs cells grow
/// faster than anything they could find.
const MAX_APPLIES: usize = 4;

/// The R1 sweep's capture budget: one capture per subject per value of each axis
/// it declares. Today's registry takes 85 — about four minutes of release GPU
/// time on one adapter.
const R1_BUDGET: usize = 90;

/// The most cells one test may take; a larger sweep is dealt out to several
/// tests (`dealt_tests!`).
///
/// nextest stops a GPU test at 360 s. This limit keeps the matrix tests well under
/// that in a full suite run (2026-12-01: 82 s at most without another viewer).
/// Beside one it needs `scripts/nextest-radv-nosam.sh` as well: with RADV's
/// default settings a test of eight cells was still stopped at 360 s there, and
/// with `nosam` the slowest took 34 s (two runs).
const CELLS_PER_TEST: usize = 8;

/// The R2 sweep's capture budget: its curated cells, plus the untoggled twin of
/// every cell with a toggle.
const R2_BUDGET: usize = 12;

/// The opt-in all-pairs sweep's capture budget.
const FULL_BUDGET: usize = 160;

/// The environment variable that runs the all-pairs sweep, and its value.
const FULL_SWEEP: (&str, &str) = ("SL_VIEWER_RENDER_MATRIX", "full");

/// Declare the tests a sweep is dealt out to, and the list of them from the same
/// names, so that no part of the sweep can be without its test. Each test calls
/// `$run` with its own name, which says which part is its (see [`part_of`]).
macro_rules! dealt_tests {
    ($(#[$doc:meta])* $list:ident, $run:path: $($name:ident),+ $(,)?) => {
        $(#[$doc])*
        const $list: &[&str] = &[$(stringify!($name)),+];

        $(
            /// One part of a sweep; see the function this calls.
            #[test]
            fn $name() -> Result<(), TestError> {
                $run(stringify!($name))
            }
        )+
    };
}

/// Which part of its sweep the test called `name` runs: its place in `tests`.
fn part_of(tests: &[&str], name: &str) -> Result<usize, TestError> {
    Ok(tests
        .iter()
        .position(|listed| *listed == name)
        .ok_or_else(|| format!("`{name}` is not one of {tests:?}"))?)
}

/// The items of `part` when `items` are dealt out in turn to as many parts as
/// there are `tests`, so that each item is in exactly one part.
fn dealt<I: Iterator>(
    items: I,
    tests: &[&str],
    part: usize,
) -> core::iter::StepBy<core::iter::Skip<I>> {
    items.skip(part).step_by(tests.len())
}

/// The registered subjects.
fn subjects() -> impl Iterator<Item = &'static RenderScene> {
    SCENES.iter().filter(|scene| scene.subject.is_some())
}

/// A registered scene by id.
fn scene(id: &str) -> Result<&'static RenderScene, TestError> {
    Ok(SCENES
        .iter()
        .find(|scene| scene.id == id)
        .ok_or_else(|| format!("the `{id}` scene is not registered"))?)
}

// ---------------------------------------------------------------------------
// R0: every subject paints its own silhouette.
// ---------------------------------------------------------------------------

/// The bounds' centre and its eight real corners, in **Bevy** world space, for
/// projection.
fn bound_points(min: Vec3, max: Vec3) -> Vec<Vec3> {
    let basis = scene_root_transform().rotation;
    let centre = Vec3::new(
        f32::midpoint(min.x, max.x),
        f32::midpoint(min.y, max.y),
        f32::midpoint(min.z, max.z),
    );
    let mut points = vec![basis.mul_vec3(centre)];
    for x in [min.x, max.x] {
        for y in [min.y, max.y] {
            for z in [min.z, max.z] {
                points.push(basis.mul_vec3(Vec3::new(x, y, z)));
            }
        }
    }
    points
}

/// **Every subject paints its own measured silhouette.**
///
/// The R0 cell of the matrix: one capture per subject, the geometry tier's own
/// bounds projected through the camera that drew it, and the disc must (a) hold
/// pixels that differ from the sampled background and (b) not be the whole
/// frame. This is the check that catches "the scene renders nothing at all" —
/// the failure a forgotten plugin, a faulted shader or a broken spawn actually
/// produces — for every subject at once.
fn paints_its_own_silhouette(name: &str) -> Result<(), TestError> {
    let part = part_of(SILHOUETTE_TESTS, name)?;
    let mut failures = Vec::new();
    let mut report = Vec::new();
    for scene in dealt(subjects(), SILHOUETTE_TESTS, part) {
        let Some((min, max)) = measured_bounds(scene) else {
            // No CPU geometry: the geometry tier's own sweep owns that failure.
            report.push(format!("{}: no CPU geometry, not sampled", scene.id));
            continue;
        };
        let points = bound_points(min, max);
        let Some((frame, projected)) = capture(scene, SceneCx::new(), &points) else {
            warn!("skipping: no frame came back, so this machine has no usable GPU adapter");
            return Ok(());
        };
        match check_silhouette(scene.id, &frame, &projected) {
            Ok(line) => report.push(line),
            Err(line) => failures.push(line),
        }
    }
    assert!(
        failures.is_empty(),
        "scene(s) did not paint their own silhouette:\n  {}\n  whole sweep:\n  {}",
        failures.join("\n  "),
        report.join("\n  "),
    );
    Ok(())
}

dealt_tests!(
    /// The tests the R0 sweep is dealt out to.
    SILHOUETTE_TESTS, paints_its_own_silhouette:
    every_subject_paints_its_own_silhouette_part_1,
    every_subject_paints_its_own_silhouette_part_2,
    every_subject_paints_its_own_silhouette_part_3,
);

/// One scene's silhouette verdict: a report line, or a failure line.
fn check_silhouette(id: &str, frame: &Frame, projected: &Projected) -> Result<String, String> {
    let state = health(frame);
    if state.all_black || state.all_transparent {
        return Err(format!("{id}: the whole frame is black or transparent"));
    }
    let Some(silhouette) = silhouette(projected, 0) else {
        return Err(format!(
            "{id}: the measured bounds did not project onto the frame"
        ));
    };
    let background = corner_background(frame);
    // The corners must agree with each other, or they are not background at
    // all — the direct form of "the subject must not fill the screen".
    if !corners_uniform(frame, background) {
        return Err(format!(
            "{id}: the frame's corners disagree about the background — the subject \
             fills the screen and coverage against the corners would measure nothing"
        ));
    }
    let painted = coverage_not_background(frame, silhouette, background);
    let minimum = coverage_floor(id);
    if painted < minimum {
        return Err(format!(
            "{id}: painted only {painted:.3} of its own silhouette (centre {}, radius {:.0} px)",
            silhouette.centre, silhouette.radius
        ));
    }
    Ok(format!("{id}: painted {painted:.3}"))
}

/// Whether every corner pixel sits within [`CORNER_UNIFORMITY`] of the
/// corners' mean, per colour channel.
fn corners_uniform(frame: &Frame, mean: Vec4) -> bool {
    let UVec2 {
        x: width,
        y: height,
    } = frame.size();
    let corners = [
        (0, 0),
        (width.saturating_sub(1), 0),
        (0, height.saturating_sub(1)),
        (width.saturating_sub(1), height.saturating_sub(1)),
    ];
    corners.into_iter().all(|(x, y)| {
        frame.pixel(x, y).is_some_and(|pixel| {
            let delta = [pixel.x - mean.x, pixel.y - mean.y, pixel.z - mean.z];
            delta
                .iter()
                .all(|channel| channel.abs() <= CORNER_UNIFORMITY)
        })
    })
}

// ---------------------------------------------------------------------------
// The registry guards.
// ---------------------------------------------------------------------------

/// The self-staged list names only registered scenes, and a scene has no subject
/// exactly when it is listed — a new scene must choose a side, and a deleted one
/// must leave the list.
#[test]
fn every_scene_is_a_subject_or_self_staged_for_a_reason() {
    let mut wrong = Vec::new();
    for (id, _reason) in SELF_STAGED {
        match SCENES.iter().find(|scene| scene.id == *id) {
            None => wrong.push(format!("self-staged scene `{id}` is not registered")),
            Some(scene) if scene.subject.is_some() => wrong.push(format!(
                "`{id}` is listed as self-staged but declares a subject"
            )),
            Some(_) => {}
        }
    }
    for scene in SCENES {
        let listed = SELF_STAGED.iter().any(|(id, _reason)| *id == scene.id);
        if scene.subject.is_none() && !listed {
            wrong.push(format!(
                "`{}` declares no subject and is not listed as self-staged",
                scene.id
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Every subject's `applies` names each axis once and at most [`MAX_APPLIES`]
/// of them, and a self-staged scene names none.
#[test]
fn every_subject_declares_a_small_distinct_set_of_axes() {
    let mut wrong = Vec::new();
    for scene in SCENES {
        if scene.subject.is_none() && !scene.applies.is_empty() {
            wrong.push(format!(
                "`{}` is self-staged but declares axes, which it cannot take",
                scene.id
            ));
        }
        if scene.applies.len() > MAX_APPLIES {
            wrong.push(format!(
                "`{}` declares {} axes, past the {MAX_APPLIES} the matrix allows",
                scene.id,
                scene.applies.len()
            ));
        }
        for (index, axis) in scene.applies.iter().enumerate() {
            if scene
                .applies
                .iter()
                .skip(index.saturating_add(1))
                .any(|other| other == axis)
            {
                wrong.push(format!("`{}` declares {} twice", scene.id, axis.name()));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The subjects that declare `axis`, in registry order.
fn r1_subjects(axis: Axis) -> impl Iterator<Item = &'static RenderScene> {
    subjects().filter(move |scene| scene.applies.contains(&axis))
}

/// The R1 cells of `scenes`: each one under each value of `axis`.
fn r1_cells(
    scenes: impl Iterator<Item = &'static RenderScene>,
    axis: Axis,
) -> Vec<(&'static RenderScene, ContextSet)> {
    scenes
        .flat_map(|scene| {
            ContextSet::along(axis)
                .into_iter()
                .map(move |cell| (scene, cell))
        })
        .collect()
}

/// Every all-pairs cell: each subject under every combination of two values of
/// two different axes it declares.
fn full_cells() -> Vec<(&'static RenderScene, ContextSet)> {
    let mut cells = Vec::new();
    for scene in subjects() {
        for (index, first) in scene.applies.iter().enumerate() {
            for second in scene.applies.iter().skip(index.saturating_add(1)) {
                for a in ContextSet::along(*first) {
                    for b in ContextSet::along(*second) {
                        if let Some(cell) = a.with(b) {
                            cells.push((scene, cell));
                        }
                    }
                }
            }
        }
    }
    cells
}

/// The curated R2 cells: the combinations worth their capture, each with what
/// it asks. Built from the named scenes at run time, so a typo is a failure
/// rather than a cell that silently never runs.
const CURATED: &[(&str, ContextSet, &str)] = &[
    (
        "translucent-box-rack",
        ContextSet {
            eye: Some(Eye::Under),
            layering: Some(Layering::Behind(ActorKind::OpaquePrim)),
            ..ContextSet::NONE
        },
        "every face seen from under the sea shows the wall behind it",
    ),
    (
        "translucent-box-rack",
        ContextSet {
            eye: Some(Eye::Grazing),
            layering: Some(Layering::Behind(ActorKind::OpaquePrim)),
            ..ContextSet::NONE
        },
        "every face seen grazing the sea shows the wall behind it",
    ),
    (
        "translucent-box-rack",
        ContextSet {
            eye: Some(Eye::Over),
            layering: Some(Layering::Behind(ActorKind::OpaquePrim)),
            ..ContextSet::NONE
        },
        "every face seen from over the sea shows the wall behind it",
    ),
    (
        "prim-box",
        ContextSet {
            eye: Some(Eye::Under),
            viewpoint: Some(Viewpoint::InMirror),
            ..ContextSet::NONE
        },
        "a mirror half under the sea still shows the box beside it",
    ),
    (
        "avatar-morphed-body",
        ContextSet {
            eye: Some(Eye::Under),
            toggle: Some(Toggle::UnderwaterFog),
            ..ContextSet::NONE
        },
        "an avatar a few metres away under fogged water is still drawn",
    ),
    (
        "bump-face",
        ContextSet {
            eye: Some(Eye::Over),
            time: Some(TimeOfDay::Midday),
            ..ContextSet::NONE
        },
        "the glow, shiny, bump and fullbright prims are drawn over a sunlit sea",
    ),
    (
        "prim-translucent-box",
        ContextSet {
            eye: Some(Eye::Over),
            viewpoint: Some(Viewpoint::InMirror),
            ..ContextSet::NONE
        },
        "a translucent box over the sea is reflected in a mirror",
    ),
    (
        "prim-translucent-box",
        ContextSet {
            eye: Some(Eye::Grazing),
            layering: Some(Layering::Behind(ActorKind::OpaquePrim)),
            ..ContextSet::NONE
        },
        "a translucent box grazing the sea shows the wall behind it",
    ),
    (
        "texture-anim-flipbook",
        ContextSet {
            time: Some(TimeOfDay::Midday),
            viewpoint: Some(Viewpoint::InMirror),
            ..ContextSet::NONE
        },
        "a texture-animated prim is reflected in a sunlit mirror",
    ),
];

/// How many captures the curated `cells` take: one per cell, and a second for
/// each cell with a toggle (the same cell untoggled, which must differ).
fn curated_captures<'cells>(
    cells: impl Iterator<Item = &'cells (&'static str, ContextSet, &'static str)>,
) -> usize {
    cells
        .map(|(_id, cell, _what)| if cell.toggle.is_some() { 2 } else { 1 })
        .sum()
}

/// **The sweeps stay inside their capture budgets**, and every curated cell
/// names a registered subject and only axes it declares (or a toggle).
#[test]
fn the_sweeps_stay_inside_their_capture_budgets() {
    let r1: usize = [Axis::Eye, Axis::Time, Axis::Viewpoint, Axis::Layering]
        .into_iter()
        .map(|axis| r1_cells(r1_subjects(axis), axis).len())
        .sum();
    assert!(
        r1 <= R1_BUDGET,
        "the R1 sweep takes {r1} captures, past its budget of {R1_BUDGET} — trim a subject's \
         `applies` or raise the budget deliberately"
    );
    let r2 = curated_captures(CURATED.iter());
    assert!(
        r2 <= R2_BUDGET,
        "the R2 sweep takes {r2} captures, past its budget of {R2_BUDGET}"
    );
    let full = full_cells().len();
    assert!(
        full <= FULL_BUDGET,
        "the all-pairs sweep takes {full} captures, past its budget of {FULL_BUDGET}"
    );
    let mut wrong = Vec::new();
    for (id, cell, _what) in CURATED {
        match SCENES.iter().find(|scene| scene.id == *id) {
            None => wrong.push(format!("curated cell names unregistered `{id}`")),
            Some(scene) if scene.subject.is_none() => {
                wrong.push(format!("curated cell names self-staged `{id}`"));
            }
            Some(scene) => {
                let set = [
                    (cell.eye.is_some(), Axis::Eye),
                    (cell.time.is_some(), Axis::Time),
                    (cell.viewpoint.is_some(), Axis::Viewpoint),
                    (cell.layering.is_some(), Axis::Layering),
                ];
                for (on, axis) in set {
                    if on && !scene.applies.contains(&axis) {
                        wrong.push(format!(
                            "curated `{id}` [{}] uses the {} axis, which `{id}` does not declare",
                            cell.name(),
                            axis.name()
                        ));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// **No test takes more than its share of cells**, and the tests a sweep is
/// dealt out to hold all of it, each item once.
#[test]
fn every_test_stays_inside_its_cell_budget() -> Result<(), TestError> {
    let mut tests: Vec<(&str, usize)> = vec![(
        "the R1 mirror sweep",
        r1_cells(r1_subjects(Axis::Viewpoint), Axis::Viewpoint).len(),
    )];
    let mut sweeps: Vec<(&[&str], Vec<&str>, Vec<&str>)> = Vec::new();

    for (names, axis) in [
        (EYE_TESTS, Axis::Eye),
        (LAYERING_TESTS, Axis::Layering),
        (TIME_TESTS, Axis::Time),
    ] {
        let mut held = Vec::new();
        for name in names {
            let part = part_of(names, name)?;
            let scenes = || dealt(r1_subjects(axis), names, part);
            tests.push((*name, r1_cells(scenes(), axis).len()));
            held.extend(scenes().map(|scene| scene.id));
        }
        sweeps.push((
            names,
            held,
            r1_subjects(axis).map(|scene| scene.id).collect(),
        ));
    }

    let mut held = Vec::new();
    for name in SILHOUETTE_TESTS {
        let part = part_of(SILHOUETTE_TESTS, name)?;
        let scenes = || dealt(subjects(), SILHOUETTE_TESTS, part);
        tests.push((*name, scenes().count()));
        held.extend(scenes().map(|scene| scene.id));
    }
    sweeps.push((
        SILHOUETTE_TESTS,
        held,
        subjects().map(|scene| scene.id).collect(),
    ));

    let mut held = Vec::new();
    for name in CURATED_TESTS {
        let part = part_of(CURATED_TESTS, name)?;
        let cells = || dealt(CURATED.iter(), CURATED_TESTS, part);
        tests.push((*name, curated_captures(cells())));
        held.extend(cells().map(|(_id, _cell, what)| *what));
    }
    sweeps.push((
        CURATED_TESTS,
        held,
        CURATED.iter().map(|(_id, _cell, what)| *what).collect(),
    ));

    for (name, cells) in tests {
        assert!(cells > 0, "`{name}` captures nothing");
        assert!(
            cells <= CELLS_PER_TEST,
            "`{name}` takes {cells} cells, past the {CELLS_PER_TEST} one test may take — deal \
             its sweep out to more tests (add a name to its `dealt_tests!`)"
        );
    }
    for (names, mut held, mut all) in sweeps {
        held.sort_unstable();
        all.sort_unstable();
        pretty_assertions::assert_eq!(
            held,
            all,
            "the tests {names:?} do not hold their whole sweep, each item once"
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Running sweeps.
// ---------------------------------------------------------------------------

/// What a sweep collected: every report line, every failure, and each cell's
/// outcome for a caller that compares cells.
#[derive(Default)]
struct Sweep {
    /// Every reading's line.
    report: Vec<String>,
    /// The readings that broke their expectation.
    failures: Vec<String>,
    /// Each cell's outcome, by scene id and cell.
    outcomes: Vec<(&'static str, ContextSet, CellOutcome)>,
}

/// Run `cells` in `rigs`. `Ok(None)` when no frame came back (no GPU adapter).
fn sweep(
    rigs: &mut CellRigs,
    cells: Vec<(&'static RenderScene, ContextSet)>,
) -> Result<Option<Sweep>, TestError> {
    let mut collected = Sweep::default();
    for (scene, cell) in cells {
        let Some(mut outcome) = run_cell(rigs, scene, cell)? else {
            return Ok(None);
        };
        collected.report.append(&mut outcome.report);
        collected.failures.append(&mut outcome.failures);
        collected.outcomes.push((scene.id, cell, outcome));
    }
    Ok(Some(collected))
}

/// Fail with the sweep's failures and its whole report, if there are any.
fn assert_sweep(name: &str, collected: &Sweep) {
    assert!(
        collected.failures.is_empty(),
        "the {name} sweep found cell(s) that broke their expectation:\n  {}\n  whole sweep:\n  {}",
        collected.failures.join("\n  "),
        collected.report.join("\n  "),
    );
}

/// Run `scenes` along one R1 axis and assert them.
fn r1(
    scenes: impl Iterator<Item = &'static RenderScene>,
    axis: Axis,
) -> Result<Option<Sweep>, TestError> {
    let Some(collected) = sweep(&mut CellRigs::new(), r1_cells(scenes, axis))? else {
        warn!("skipping: no frame came back, so this machine has no usable GPU adapter");
        return Ok(None);
    };
    assert_sweep(&format!("R1 {}", axis.name()), &collected);
    Ok(Some(collected))
}

/// **R1, eye**: every subject that declares the eye axis, centred on the
/// waterline, is drawn from under, grazing and over the sea — and every band of
/// the translucent box rack survives the depth-writing sea from every eye, the
/// verdict set the hand-staged translucency matrix used to give.
fn r1_drawn_from_every_eye(name: &str) -> Result<(), TestError> {
    let part = part_of(EYE_TESTS, name)?;
    r1(dealt(r1_subjects(Axis::Eye), EYE_TESTS, part), Axis::Eye)?;
    Ok(())
}

dealt_tests!(
    /// The tests the R1 eye sweep is dealt out to.
    EYE_TESTS, r1_drawn_from_every_eye:
    r1_every_subject_is_drawn_from_every_eye_part_1,
    r1_every_subject_is_drawn_from_every_eye_part_2,
    r1_every_subject_is_drawn_from_every_eye_part_3,
    r1_every_subject_is_drawn_from_every_eye_part_4,
);

/// **R1, layering**: an opaque wall in front hides the subject, a translucent
/// one shows it through, and a wall behind shows through a translucent subject
/// and is covered by an opaque one. The opaque-in-front cell is the matrix's
/// teeth: drawing through an opaque surface fails it, and its visible siblings
/// prove the hidden verdict is not vacuous.
fn r1_layered_by_its_actor(name: &str) -> Result<(), TestError> {
    let part = part_of(LAYERING_TESTS, name)?;
    r1(
        dealt(r1_subjects(Axis::Layering), LAYERING_TESTS, part),
        Axis::Layering,
    )?;
    Ok(())
}

dealt_tests!(
    /// The tests the R1 layering sweep is dealt out to.
    LAYERING_TESTS, r1_layered_by_its_actor:
    r1_every_subject_is_layered_by_its_actor_part_1,
    r1_every_subject_is_layered_by_its_actor_part_2,
    r1_every_subject_is_layered_by_its_actor_part_3,
);

/// **R1, viewpoint**: every subject that declares it is reflected in a mirror
/// beside it.
#[test]
fn r1_every_subject_is_reflected_in_a_mirror() -> Result<(), TestError> {
    r1(r1_subjects(Axis::Viewpoint), Axis::Viewpoint)?;
    Ok(())
}

/// The luminance a sweep recorded for `id` at `time`: the plate's and the
/// subject's own.
fn luminance_at(collected: &Sweep, id: &str, time: TimeOfDay) -> (Option<f32>, Option<f32>) {
    collected
        .outcomes
        .iter()
        .find(|(scene, cell, _outcome)| *scene == id && cell.time == Some(time))
        .map_or((None, None), |(_scene, _cell, outcome)| {
            (outcome.plate_luminance, outcome.subject_luminance)
        })
}

/// **R1, time of day**: every subject that declares it is drawn under the real
/// sky at each anchor, and the light follows the sun — the matte white plate
/// beside it is brighter at midday than at midnight, and so is a lit
/// (non-emissive) subject's own surface.
///
/// A subject's four times stay in one test, because its midday is compared with
/// its own midnight.
fn r1_lit_by_the_time_of_day(name: &str) -> Result<(), TestError> {
    let part = part_of(TIME_TESTS, name)?;
    let scenes = || dealt(r1_subjects(Axis::Time), TIME_TESTS, part);
    let Some(collected) = r1(scenes(), Axis::Time)? else {
        return Ok(());
    };
    let mut wrong = Vec::new();
    for scene in scenes() {
        let (plate_noon, subject_noon) = luminance_at(&collected, scene.id, TimeOfDay::Midday);
        let (plate_night, subject_night) = luminance_at(&collected, scene.id, TimeOfDay::Midnight);
        match plate_noon.zip(plate_night) {
            Some((noon, night)) if noon > night => {}
            Some((noon, night)) => wrong.push(format!(
                "{}: the plate reads {noon:.3} at midday and {night:.3} at midnight — the sky's \
                 light does not follow the sun",
                scene.id
            )),
            None => wrong.push(format!("{}: the plate did not project", scene.id)),
        }
        let emissive = scene.subject.is_some_and(|subject| subject.emissive);
        if !emissive {
            match subject_noon.zip(subject_night) {
                Some((noon, night)) if noon > night => {}
                Some((noon, night)) => wrong.push(format!(
                    "{}: the subject's own surface reads {noon:.3} at midday and {night:.3} at \
                     midnight — a lit surface must be brighter under the sun",
                    scene.id
                )),
                None => wrong.push(format!("{}: the subject showed no pixels", scene.id)),
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "the time-of-day luminance ordering failed:\n  {}",
        wrong.join("\n  ")
    );
    Ok(())
}

dealt_tests!(
    /// The tests the R1 time-of-day sweep is dealt out to.
    TIME_TESTS, r1_lit_by_the_time_of_day:
    r1_every_subject_is_lit_by_the_time_of_day_part_1,
    r1_every_subject_is_lit_by_the_time_of_day_part_2,
    r1_every_subject_is_lit_by_the_time_of_day_part_3,
    r1_every_subject_is_lit_by_the_time_of_day_part_4,
    r1_every_subject_is_lit_by_the_time_of_day_part_5,
);

/// **R2, the curated pairs** — and each toggled cell differs from the same cell
/// untoggled, or the toggle did nothing and the cell proved nothing.
fn r2_curated_pairs_hold(name: &str) -> Result<(), TestError> {
    let part = part_of(CURATED_TESTS, name)?;
    let mut cells = Vec::new();
    for (id, cell, _what) in dealt(CURATED.iter(), CURATED_TESTS, part) {
        cells.push((scene(id)?, *cell));
    }
    let mut rigs = CellRigs::new();
    let Some(collected) = sweep(&mut rigs, cells)? else {
        warn!("skipping: no frame came back, so this machine has no usable GPU adapter");
        return Ok(());
    };
    assert_sweep("R2", &collected);
    let mut wrong = Vec::new();
    for (id, cell, outcome) in &collected.outcomes {
        let Some(toggle) = cell.toggle else {
            continue;
        };
        let untoggled = ContextSet {
            toggle: None,
            ..*cell
        };
        let Some(twin) = run_cell(&mut rigs, scene(id)?, untoggled)? else {
            return Ok(());
        };
        let differing = outcome
            .frames
            .as_ref()
            .zip(twin.frames.as_ref())
            .map_or(0, |((with, _), (twin_with, _))| {
                differing_pixels(with, twin_with, None)
            });
        if differing < TOGGLE_MIN_DIFFERING {
            wrong.push(format!(
                "{id} [{}]: switching on {} changed only {differing} pixels",
                cell.name(),
                toggle.name()
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}

dealt_tests!(
    /// The tests the R2 sweep is dealt out to.
    CURATED_TESTS, r2_curated_pairs_hold:
    r2_the_curated_pairs_hold_part_1,
    r2_the_curated_pairs_hold_part_2,
);

/// The most any channel of a cell's frames may differ between a rig that has
/// captured another cell first and a new one: what two new rigs already differ
/// by ([`crate::render_readback`]'s `RECAPTURE_ROUNDS` measured at most 1/255),
/// and a step more.
const USED_RIG_TOLERANCE: f32 = 2.0 / 255.0;

/// The largest difference of any channel of any pixel between two frames, or
/// `None` for frames of different sizes.
fn largest_difference(a: &Frame, b: &Frame) -> Option<f32> {
    if a.size() != b.size() {
        return None;
    }
    let mut largest = 0.0_f32;
    for y in 0..a.size().y {
        for x in 0..a.size().x {
            if let Some((p, q)) = a.pixel(x, y).zip(b.pixel(x, y)) {
                let delta = [p.x - q.x, p.y - q.y, p.z - q.z, p.w - q.w];
                largest = delta
                    .into_iter()
                    .fold(largest, |most, channel| most.max(channel.abs()));
            }
        }
    }
    Some(largest)
}

/// Both frames of `outcome`.
fn frames_of(outcome: &CellOutcome) -> Result<&(Frame, Frame), TestError> {
    Ok(outcome
        .frames
        .as_ref()
        .ok_or("a cell came back without frames")?)
}

/// **A cell reads the same in a used rig as in a new one.** The cells of a test
/// share one rig (`crate::render_stage::CellRigs`), so nothing of one cell — its
/// sky, its sea, its wall, its mirror, the default probe's captures of them, the
/// scene clock — may reach the next. After a box in a mirror under the midday
/// sky, and a box under the sea and that sky with a translucent wall behind it, a
/// translucent box over the sea, and then the same in a mirror, must each give
/// the frames they get in a rig of their own.
///
/// The mirror goes first for `viewer-hero-probe-rig-reuse-carries-state`: the
/// translucent box in a mirror, captured after it, drew 30 pixels up to 36/255
/// off while a batch of the box's faces ran past the end of the pre-water prefix
/// (`sl_viewer_world_scene::transparency`'s `EarlyDraw`), so that its later faces
/// were drawn again from stale batch data the earlier cell had left.
///
/// Teeth: two different cells' frames differ by far more than the tolerance, so
/// the comparison can fail; and a rig holding an entity no cell owns fails the
/// check every cell ends with.
#[test]
fn a_cell_reads_the_same_in_a_used_rig_as_in_a_new_one() -> Result<(), TestError> {
    let before = [
        (
            scene("prim-box")?,
            ContextSet {
                time: Some(TimeOfDay::Midday),
                viewpoint: Some(Viewpoint::InMirror),
                ..ContextSet::NONE
            },
        ),
        (
            scene("prim-box")?,
            ContextSet {
                eye: Some(Eye::Under),
                time: Some(TimeOfDay::Midday),
                layering: Some(Layering::Behind(ActorKind::TranslucentPrim)),
                ..ContextSet::NONE
            },
        ),
    ];
    let over_the_sea = ContextSet {
        eye: Some(Eye::Over),
        ..ContextSet::NONE
    };
    let cells = [
        (scene("prim-translucent-box")?, over_the_sea),
        (
            scene("prim-translucent-box")?,
            ContextSet {
                viewpoint: Some(Viewpoint::InMirror),
                ..over_the_sea
            },
        ),
    ];
    let mut new = Vec::new();
    for (subject, contexts) in cells {
        let Some(outcome) = run_cell(&mut CellRigs::new(), subject, contexts)? else {
            warn!("skipping: no frame came back, so this machine has no usable GPU adapter");
            return Ok(());
        };
        new.push(outcome);
    }
    let mut rigs = CellRigs::new();
    let mut first = None;
    for (subject, contexts) in before {
        let Some(outcome) = run_cell(&mut rigs, subject, contexts)? else {
            return Ok(());
        };
        first = Some(outcome);
    }
    let first = first.ok_or("no cell ran before the compared ones")?;
    let mut wrong = Vec::new();
    for ((subject, contexts), new) in cells.into_iter().zip(&new) {
        let Some(used) = run_cell(&mut rigs, subject, contexts)? else {
            return Ok(());
        };
        let (new_with, new_without) = frames_of(new)?;
        let (used_with, used_without) = frames_of(&used)?;
        let with = largest_difference(new_with, used_with).ok_or("frames of different sizes")?;
        let without =
            largest_difference(new_without, used_without).ok_or("frames of different sizes")?;
        if with > USED_RIG_TOLERANCE || without > USED_RIG_TOLERANCE {
            wrong.push(format!(
                "{} [{}] differs by {:.1}/255 (with the subject) and {:.1}/255 (without) after \
                 another cell, past {:.1}/255: something of that cell reached it",
                subject.id,
                contexts.name(),
                with * 255.0,
                without * 255.0,
                USED_RIG_TOLERANCE * 255.0
            ));
        }
        let (first_with, _first_without) = frames_of(&first)?;
        let other = largest_difference(first_with, used_with).ok_or("frames of different sizes")?;
        if other <= USED_RIG_TOLERANCE {
            wrong.push(format!(
                "{} [{}] reads like the cell before it ({:.1}/255), so the comparison cannot fail",
                subject.id,
                contexts.name(),
                other * 255.0
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    match rigs.clear_with_a_stray() {
        Some(Err(_left)) => Ok(()),
        Some(Ok(())) => {
            Err("a rig holding a stray entity passed the check a cell ends with".into())
        }
        None => Err("the cells did not build the rig without fog".into()),
    }
}

/// The least number of pixels a toggle must change in its cell: a pass that ran
/// over a 65 536-pixel frame and changed a few dozen did not run.
const TOGGLE_MIN_DIFFERING: u32 = 500;

/// **All pairs**, opt-in: every subject under every pair of its axes. Skipped
/// unless `SL_VIEWER_RENDER_MATRIX=full`.
#[test]
fn all_pairs_hold_when_asked_for() -> Result<(), TestError> {
    let (variable, value) = FULL_SWEEP;
    if std::env::var(variable).ok().as_deref() != Some(value) {
        return Ok(());
    }
    let Some(collected) = sweep(&mut CellRigs::new(), full_cells())? else {
        warn!("skipping: no frame came back, so this machine has no usable GPU adapter");
        return Ok(());
    };
    assert_sweep("all-pairs", &collected);
    Ok(())
}

/// The silhouette reader stays honest on a synthetic frame: a disc of colour on
/// a uniform background reads as painted, and an empty frame does not.
#[test]
fn the_silhouette_check_tells_painted_from_empty() -> Result<(), TestError> {
    let size = crate::render_readback::FRAME;
    let mut bytes = Vec::new();
    let mut painted = Vec::new();
    let centre = Vec2::splat(crate::pixel_oracle::f32_from_u32(size) / 2.0);
    for y in 0..size {
        for x in 0..size {
            let at = Vec2::new(
                crate::pixel_oracle::f32_from_u32(x),
                crate::pixel_oracle::f32_from_u32(y),
            );
            bytes.extend_from_slice(&[30, 30, 30, 255]);
            if at.distance(centre) <= 30.0 {
                painted.extend_from_slice(&[200, 120, 60, 255]);
            } else {
                painted.extend_from_slice(&[30, 30, 30, 255]);
            }
        }
    }
    let empty = Frame::from_rgba8(bytes, size, size).ok_or("a full frame")?;
    let drawn = Frame::from_rgba8(painted, size, size).ok_or("a full frame")?;
    let projected = Projected(
        core::iter::once(Some(centre))
            .chain(core::iter::repeat_n(
                Some(Vec2::new(centre.x + 30.0, centre.y)),
                8,
            ))
            .collect(),
    );
    let disc = Silhouette {
        centre,
        radius: 30.0,
    };
    assert!(coverage_not_background(&drawn, disc, corner_background(&drawn)) > 0.9);
    check_silhouette("synthetic", &drawn, &projected)?;
    if let Ok(line) = check_silhouette("synthetic", &empty, &projected) {
        return Err(format!("an empty frame read as painted: {line}").into());
    }
    Ok(())
}
