//! The vision effects: what `@setsphere` and `@setoverlay` leave to draw.

use pretty_assertions::assert_eq;
use uuid::Uuid;

use super::{
    RlvLinkPosition, RlvOverlayFrame, RlvSphereFrame, RlvSphereMode, RlvSphereOrigin, RlvTween,
    RlvVision,
};
use crate::RlvCommand;
use crate::state::{RlvOutcome, RlvState};

/// A boxed error so tests can use `?` instead of the disallowed `unwrap`.
type TestError = Box<dyn core::error::Error>;

/// The restricting object.
const COLLAR: Uuid = Uuid::from_u128(1);
/// A second restricting object.
const CUFFS: Uuid = Uuid::from_u128(2);
/// A HUD linkset's root.
const HUD_ROOT: Uuid = Uuid::from_u128(0x10);
/// A child prim of that HUD.
const HUD_CHILD: Uuid = Uuid::from_u128(0x11);
/// The overlay texture.
const TEXTURE: Uuid = Uuid::from_u128(0xabc);

/// Apply one command from `object`.
fn apply(state: &mut RlvState, object: Uuid, field: &str) -> Result<RlvOutcome, TestError> {
    Ok(state.apply(object, &RlvCommand::parse_field(field)?))
}

/// Apply every command of `fields` from `object`, each of which must succeed.
fn ok(state: &mut RlvState, object: Uuid, fields: &[&str]) -> Result<(), TestError> {
    for field in fields {
        let outcome = apply(state, object, field)?;
        assert!(outcome.succeeded(), "{field} answered {outcome:?}");
    }
    Ok(())
}

/// Every object alone in its own linkset.
fn alone(object: Uuid) -> RlvLinkPosition {
    RlvLinkPosition::alone(object)
}

/// The HUD linkset: its root at link 1 and its child at link 2; everything
/// else alone.
fn hud(object: Uuid) -> RlvLinkPosition {
    match object {
        HUD_ROOT => RlvLinkPosition {
            root: HUD_ROOT,
            link_number: 1,
        },
        HUD_CHILD => RlvLinkPosition {
            root: HUD_ROOT,
            link_number: 2,
        },
        other => RlvLinkPosition::alone(other),
    }
}

/// The one sphere drawn at `now`.
fn only_sphere(vision: &RlvVision, now: f64) -> Result<RlvSphereFrame, TestError> {
    let spheres = vision.spheres(now);
    let [sphere] = spheres.as_slice() else {
        return Err(format!("expected one sphere, got {spheres:?}").into());
    };
    Ok(*sphere)
}

/// The bit patterns of a float array, so it can be compared exactly.
fn bits<const N: usize>(values: [f32; N]) -> [u32; N] {
    values.map(f32::to_bits)
}

/// Assert two floats agree to within rounding.
fn assert_close(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() < 1e-5,
        "{actual} is not {expected}"
    );
}

#[test]
fn a_tween_moves_linearly_and_rests_at_its_end() {
    let mut value = RlvTween::settled(0.0_f32);
    value.start(10.0, 2.0, 100.0);
    assert_close(value.get(100.0), 0.0);
    assert_close(value.get(101.0), 5.0);
    assert_close(value.get(102.0), 10.0);
    assert_close(value.get(500.0), 10.0);
    assert!(value.is_moving(101.0));
    assert!(!value.is_moving(102.0));

    // A tween started mid-way starts from where the value is, not where the
    // last one began.
    value.start(0.0, 1.0, 101.0);
    assert_close(value.get(101.0), 5.0);
    assert_close(value.get(101.5), 2.5);

    // Setting jumps and stops the animation.
    value.set(7.0);
    assert_close(value.get(101.5), 7.0);
    assert!(!value.is_moving(101.5));
}

#[test]
fn a_zero_duration_tween_lands_at_once() {
    let mut value = RlvTween::settled([0.0_f32; 3]);
    value.start([1.0, 1.0, 1.0], 0.0, 5.0);
    assert_eq!(bits(value.get(5.0)), bits([1.0, 1.0, 1.0]));
}

#[test]
fn a_new_sphere_is_a_black_blend_at_full_strength() -> Result<(), TestError> {
    let mut state = RlvState::new();
    ok(&mut state, COLLAR, &["setsphere=n"])?;
    let mut vision = RlvVision::new();
    vision.sync(&state, 0.0, alone);
    assert_eq!(
        only_sphere(&vision, 0.0)?,
        RlvSphereFrame {
            mode: RlvSphereMode::Blend,
            origin: RlvSphereOrigin::Avatar,
            params: [0.0; 4],
            dist_min: 0.0,
            dist_max: 0.0,
            value_min: 1.0,
            value_max: 1.0,
            keep_below_min: false,
            keep_beyond_max: true,
        }
    );
    assert!(!vision.is_empty());
    Ok(())
}

#[test]
fn the_knobs_configure_the_sphere() -> Result<(), TestError> {
    let mut state = RlvState::new();
    ok(
        &mut state,
        COLLAR,
        &[
            "setsphere=n",
            "setsphere_mode:2=force",
            "setsphere_origin:1=force",
            "setsphere_param:9/0/0/0=force",
            "setsphere_distmin:2=force",
            "setsphere_distmax:6=force",
            "setsphere_distextend:3=force",
            "setsphere_valuemin:0=force",
            "setsphere_valuemax:4=force",
        ],
    )?;
    let mut vision = RlvVision::new();
    vision.sync(&state, 0.0, alone);
    assert_eq!(
        only_sphere(&vision, 0.0)?,
        RlvSphereFrame {
            mode: RlvSphereMode::BlurVariable,
            origin: RlvSphereOrigin::Camera,
            params: [9.0, 0.0, 0.0, 0.0],
            dist_min: 2.0,
            dist_max: 6.0,
            value_min: 0.0,
            value_max: 4.0,
            keep_below_min: true,
            keep_beyond_max: true,
        }
    );

    // Clearing a knob puts it back to the default.
    ok(&mut state, COLLAR, &["setsphere_origin=force"])?;
    vision.sync(&state, 0.0, alone);
    assert_eq!(only_sphere(&vision, 0.0)?.origin, RlvSphereOrigin::Avatar);
    Ok(())
}

#[test]
fn a_mode_the_reference_does_not_know_draws_nothing() -> Result<(), TestError> {
    let mut state = RlvState::new();
    ok(
        &mut state,
        COLLAR,
        &["setsphere=n", "setsphere_mode:9=force"],
    )?;
    let mut vision = RlvVision::new();
    vision.sync(&state, 0.0, alone);
    assert_eq!(vision.spheres(0.0), Vec::new());
    Ok(())
}

/// `color` and `param` write one value, so whichever came last wins — and a
/// colour carries an alpha of one.
#[test]
fn colour_and_parameters_share_one_value() -> Result<(), TestError> {
    let mut state = RlvState::new();
    ok(
        &mut state,
        COLLAR,
        &[
            "setsphere=n",
            "setsphere_param:1/2/3/4=force",
            "setsphere_color:0.5/0/1=force",
        ],
    )?;
    let mut vision = RlvVision::new();
    vision.sync(&state, 0.0, alone);
    assert_eq!(
        bits(only_sphere(&vision, 0.0)?.params),
        bits([0.5, 0.0, 1.0, 1.0])
    );

    ok(&mut state, COLLAR, &["setsphere_param:1/2/3/4=force"])?;
    vision.sync(&state, 0.0, alone);
    assert_eq!(
        bits(only_sphere(&vision, 0.0)?.params),
        bits([1.0, 2.0, 3.0, 4.0])
    );
    Ok(())
}

/// A write after `tween` animates; one before it jumped — the order of the
/// line decides, even though the viewer looks only once the line is done.
#[test]
fn a_write_after_tween_animates_and_one_before_jumps() -> Result<(), TestError> {
    let mut state = RlvState::new();
    ok(
        &mut state,
        COLLAR,
        &[
            "setsphere=n",
            "setsphere_distmax:4=force",
            "setsphere_tween:2=force",
            "setsphere_distmin:2=force",
        ],
    )?;
    let mut vision = RlvVision::new();
    vision.sync(&state, 10.0, alone);
    let start = only_sphere(&vision, 10.0)?;
    assert_close(start.dist_max, 4.0);
    assert_close(start.dist_min, 0.0);
    assert_close(only_sphere(&vision, 11.0)?.dist_min, 1.0);
    assert_close(only_sphere(&vision, 12.0)?.dist_min, 2.0);
    assert!(vision.is_moving(11.0));
    assert!(!vision.is_moving(12.0));
    Ok(())
}

#[test]
fn a_sphere_lifted_and_taken_again_starts_over() -> Result<(), TestError> {
    let mut state = RlvState::new();
    ok(
        &mut state,
        COLLAR,
        &["setsphere=n", "setsphere_mode:4=force"],
    )?;
    let mut vision = RlvVision::new();
    vision.sync(&state, 0.0, alone);
    assert_eq!(only_sphere(&vision, 0.0)?.mode, RlvSphereMode::Pixelate);

    // Both in one line, so the viewer never sees the gap.
    ok(&mut state, COLLAR, &["setsphere=y", "setsphere=n"])?;
    vision.sync(&state, 0.0, alone);
    assert_eq!(only_sphere(&vision, 0.0)?.mode, RlvSphereMode::Blend);

    ok(&mut state, COLLAR, &["setsphere=y"])?;
    vision.sync(&state, 0.0, alone);
    assert_eq!(vision.spheres(0.0), Vec::new());
    assert!(vision.is_empty());
    Ok(())
}

#[test]
fn spheres_run_in_the_order_they_were_taken() -> Result<(), TestError> {
    let mut state = RlvState::new();
    // The later object has the smaller id, so the order is not the id order.
    ok(
        &mut state,
        CUFFS,
        &["setsphere=n", "setsphere_mode:3=force"],
    )?;
    ok(
        &mut state,
        COLLAR,
        &["setsphere=n", "setsphere_mode:4=force"],
    )?;
    let mut vision = RlvVision::new();
    vision.sync(&state, 0.0, alone);
    let modes: Vec<RlvSphereMode> = vision
        .spheres(0.0)
        .into_iter()
        .map(|sphere| sphere.mode)
        .collect();
    assert_eq!(
        modes,
        vec![RlvSphereMode::ChromaticAberration, RlvSphereMode::Pixelate]
    );
    Ok(())
}

/// The shader's ramp, with the reference's `distextend` bits as its shader
/// reads them.
#[test]
fn the_strength_ramps_between_the_distances() {
    let mut sphere = RlvSphereFrame {
        mode: RlvSphereMode::Blend,
        origin: RlvSphereOrigin::Avatar,
        params: [0.0; 4],
        dist_min: 2.0,
        dist_max: 6.0,
        value_min: 0.2,
        value_max: 1.0,
        keep_below_min: true,
        keep_beyond_max: false,
    };
    assert_close(sphere.strength(2.0), 0.2);
    assert_close(sphere.strength(4.0), 0.6);
    assert_close(sphere.strength(6.0), 1.0);
    assert_close(sphere.strength(1.0), 0.2);
    assert_close(sphere.strength(100.0), 0.0);

    sphere.keep_below_min = false;
    sphere.keep_beyond_max = true;
    assert_close(sphere.strength(1.0), 0.0);
    assert_close(sphere.strength(100.0), 1.0);
}

#[test]
fn distextend_bit_one_keeps_the_outside_and_bit_two_the_inside() -> Result<(), TestError> {
    let mut state = RlvState::new();
    let mut vision = RlvVision::new();
    for (extend, below, beyond) in [
        (0, false, false),
        (1, false, true),
        (2, true, false),
        (3, true, true),
    ] {
        ok(
            &mut state,
            COLLAR,
            &[
                "setsphere=n",
                &format!("setsphere_distextend:{extend}=force"),
            ],
        )?;
        vision.sync(&state, 0.0, alone);
        let sphere = only_sphere(&vision, 0.0)?;
        assert_eq!(
            (sphere.keep_below_min, sphere.keep_beyond_max),
            (below, beyond),
            "distextend {extend}"
        );
    }
    Ok(())
}

#[test]
fn a_distmax_below_distmin_is_raised_to_it() -> Result<(), TestError> {
    let mut state = RlvState::new();
    ok(
        &mut state,
        COLLAR,
        &[
            "setsphere=n",
            "setsphere_distmin:5=force",
            "setsphere_distmax:3=force",
        ],
    )?;
    let mut vision = RlvVision::new();
    vision.sync(&state, 0.0, alone);
    assert_close(only_sphere(&vision, 0.0)?.dist_max, 5.0);
    Ok(())
}

#[test]
fn an_overlay_draws_only_with_a_texture() -> Result<(), TestError> {
    let mut state = RlvState::new();
    ok(&mut state, COLLAR, &["setoverlay=n"])?;
    let mut vision = RlvVision::new();
    vision.sync(&state, 0.0, alone);
    assert_eq!(vision.overlays(0.0), Vec::new());
    assert!(vision.is_empty());

    ok(
        &mut state,
        COLLAR,
        &[
            &format!("setoverlay_texture:{TEXTURE}=force"),
            "setoverlay_alpha:0.5=force",
            "setoverlay_tint:1/0/0=force",
        ],
    )?;
    vision.sync(&state, 0.0, alone);
    assert_eq!(
        vision.overlays(0.0),
        vec![RlvOverlayFrame {
            object: COLLAR,
            texture: TEXTURE,
            tint: [1.0, 0.0, 0.0],
            alpha: 0.5,
            blocks_touch: false,
        }]
    );

    // The alpha the effect is drawn with is held to `0..=1`.
    ok(&mut state, COLLAR, &["setoverlay_alpha:3=force"])?;
    vision.sync(&state, 0.0, alone);
    assert_close(
        vision
            .overlays(0.0)
            .first()
            .map_or(0.0, |overlay| overlay.alpha),
        1.0,
    );
    Ok(())
}

#[test]
fn setoverlay_touch_makes_the_overlay_block_clicks() -> Result<(), TestError> {
    let mut state = RlvState::new();
    ok(
        &mut state,
        COLLAR,
        &[
            "setoverlay=n",
            &format!("setoverlay_texture:{TEXTURE}=force"),
            "setoverlay_touch=n",
        ],
    )?;
    let mut vision = RlvVision::new();
    vision.sync(&state, 0.0, alone);
    assert!(
        vision
            .overlays(0.0)
            .first()
            .is_some_and(|overlay| overlay.blocks_touch)
    );
    ok(&mut state, COLLAR, &["setoverlay_touch=y"])?;
    vision.sync(&state, 0.0, alone);
    assert!(
        vision
            .overlays(0.0)
            .first()
            .is_some_and(|overlay| !overlay.blocks_touch)
    );
    Ok(())
}

#[test]
fn setoverlay_tween_animates_alpha_and_tint() -> Result<(), TestError> {
    let mut state = RlvState::new();
    ok(
        &mut state,
        COLLAR,
        &[
            "setoverlay=n",
            &format!("setoverlay_texture:{TEXTURE}=force"),
            "setoverlay_alpha:0=force",
        ],
    )?;
    let mut vision = RlvVision::new();
    vision.sync(&state, 0.0, alone);

    ok(&mut state, COLLAR, &["setoverlay_tween:1;0/0/1;4=force"])?;
    vision.sync(&state, 10.0, alone);
    let halfway = vision.overlays(12.0);
    let overlay = halfway.first().ok_or("no overlay")?;
    assert_close(overlay.alpha, 0.5);
    assert_eq!(bits(overlay.tint), bits([0.5, 0.5, 1.0]));
    let done = vision.overlays(14.0);
    let overlay = done.first().ok_or("no overlay")?;
    assert_close(overlay.alpha, 1.0);
    assert_eq!(bits(overlay.tint), bits([0.0, 0.0, 1.0]));

    // The values land in the knobs too, as the reference stores them.
    assert_eq!(
        state.local_modifier(COLLAR, crate::RlvLocalModifier::OverlayAlpha),
        Some(crate::RlvModifierValue::Float(1.0))
    );

    // A field left empty is left alone; a plain write jumps.
    ok(&mut state, COLLAR, &["setoverlay_tween:;1/1/1;2=force"])?;
    ok(&mut state, COLLAR, &["setoverlay_alpha:0.25=force"])?;
    vision.sync(&state, 20.0, alone);
    let overlays = vision.overlays(20.0);
    let overlay = overlays.first().ok_or("no overlay")?;
    assert_close(overlay.alpha, 0.25);
    assert_eq!(bits(overlay.tint), bits([0.0, 0.0, 1.0]));
    Ok(())
}

#[test]
fn setoverlay_tween_needs_an_overlay_and_a_duration() -> Result<(), TestError> {
    let mut state = RlvState::new();
    assert_eq!(
        apply(&mut state, COLLAR, "setoverlay_tween:1;;2=force")?,
        RlvOutcome::FailedNoBehaviour
    );
    ok(&mut state, COLLAR, &["fly=n"])?;
    assert_eq!(
        apply(&mut state, COLLAR, "setoverlay_tween:1;;2=force")?,
        RlvOutcome::FailedLock
    );
    ok(&mut state, COLLAR, &["setoverlay=n"])?;
    assert_eq!(
        apply(&mut state, COLLAR, "setoverlay_tween:1;;=force")?,
        RlvOutcome::FailedOption
    );
    assert_eq!(
        apply(&mut state, COLLAR, "setoverlay_tween:1;2=force")?,
        RlvOutcome::FailedOption
    );
    assert_eq!(
        apply(&mut state, COLLAR, "setoverlay_tween:1;;2=force")?,
        RlvOutcome::Success
    );
    Ok(())
}

/// One linkset's overlays show, the root under its children; another
/// object's waits until they are gone.
#[test]
fn one_linksets_overlays_show_at_a_time() -> Result<(), TestError> {
    let mut state = RlvState::new();
    let texture = format!("setoverlay_texture:{TEXTURE}=force");
    ok(&mut state, HUD_CHILD, &["setoverlay=n", &texture])?;
    ok(&mut state, HUD_ROOT, &["setoverlay=n", &texture])?;
    let mut vision = RlvVision::new();
    vision.sync(&state, 0.0, hud);
    let shown: Vec<Uuid> = vision
        .overlays(0.0)
        .into_iter()
        .map(|overlay| overlay.object)
        .collect();
    assert_eq!(shown, vec![HUD_ROOT, HUD_CHILD]);

    // A collar taking it later does not take the screen from the HUD.
    ok(&mut state, COLLAR, &["setoverlay=n", &texture])?;
    vision.sync(&state, 0.0, hud);
    let shown: Vec<Uuid> = vision
        .overlays(0.0)
        .into_iter()
        .map(|overlay| overlay.object)
        .collect();
    assert_eq!(shown, vec![HUD_ROOT, HUD_CHILD]);

    // Once the HUD lets go, the collar's shows.
    ok(&mut state, HUD_ROOT, &["setoverlay=y"])?;
    ok(&mut state, HUD_CHILD, &["setoverlay=y"])?;
    vision.sync(&state, 0.0, hud);
    let shown: Vec<Uuid> = vision
        .overlays(0.0)
        .into_iter()
        .map(|overlay| overlay.object)
        .collect();
    assert_eq!(shown, vec![COLLAR]);
    Ok(())
}

#[test]
fn a_sync_with_nothing_held_leaves_nothing() {
    let state = RlvState::new();
    let mut vision = RlvVision::new();
    vision.sync(&state, 0.0, alone);
    assert!(vision.is_empty());
    assert_eq!(vision.spheres(0.0), Vec::new());
    assert_eq!(vision.overlays(0.0), Vec::new());
}
