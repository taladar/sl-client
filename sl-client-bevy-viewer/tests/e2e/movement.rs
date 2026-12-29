//! End-to-end test for the viewer's own avatar being moved by the grid,
//! through the automation driver alone, on both backends
//! ([[gridspec-agent-movement]]).
//!
//! The simulator moves the avatar; the viewer states which keys are held and,
//! on Second Life, says when the avatar's landing and pre-jump animations have
//! played out (`FINISH_ANIM`) — until it does, the simulator holds the avatar
//! where it stands (`book/src/gridspec/movement.md`). So on that grid each
//! step here is also a check of that handshake:
//!
//! - the forward key walks the avatar from where the login put it, which a
//!   Second Life simulator allows only once the arrival's landing animation
//!   has been reported finished;
//! - a tap of the jump key takes it off the ground, which needs the pre-jump
//!   reported finished;
//! - and the forward key walks it again afterwards, past the jump's landing.
//!
//! After each walk the viewer must hold the collision (foot) plane the grid
//! reports under the avatar — a floor beneath it and not under the land —
//! since that plane is what the viewer stands the avatar and its feet on
//! ([[viewer-avatar-ground-from-collision-plane]]). Once it stands, both feet
//! must be planted: the foot IK fully applied and each ankle a sole's height
//! over its ground. An uploaded stand, as an animation overrider plays one on
//! a live grid, keeps its own legs, so the feet go unchecked there. A second
//! stage, on the fake grid only, stands the avatar on a slope and checks that
//! one foot rests higher than the other. A third switches the camera to the
//! flycam and checks that `W` then flies only the camera while the arrow still
//! walks the avatar ([[viewer-flycam-avatar-movement-keys]]). A fourth, on a
//! live grid only (the fake grid's controller collides with no prim), builds a
//! ramp and a floor at its top from the Build window and walks the avatar up
//! onto both: the foot plane has to be each prim's top face, over the land,
//! with the feet planted on it. A fifth, on the fake grid only, plays an
//! animation that holds the feet to the slope by its own ground constraints
//! ([[viewer-avatar-keyframe-constraints]]).
//!
//! It runs on the fake grid, whose avatar controller moves the avatar to each
//! flavour's measurements (`sl_fake_grid::movement`) — the Second Life flavour
//! holding the pre-jump for the viewer's `FINISH_ANIM` as Second Life does —
//! and on a live one: `SL_E2E_GRID=opensim` or `SL_E2E_GRID=aditi`, under
//! `--profile live`. On the local OpenSim it needs a start clear of the test
//! content the default spot stands among, which lets an avatar walk 1.2 m:
//! `SL_E2E_START='uri:Northeast Region&70&180&26'`.

#[cfg(test)]
pub(crate) mod test {
    use core::time::Duration;

    use bevy::math::Quat;
    use pretty_assertions::assert_eq;
    use serde_json::json;
    use sl_automation_proto::{
        AgentReadout, CameraView, FeetReadout, FootReadout, Locator, Probe, Role, WorldLocator,
        WorldNode,
    };
    use sl_e2e::{BodyError, Grid, Need, Stage, StageBuilder};
    use sl_fake_grid::animations::STAND;
    use sl_fake_grid::{Heightfield, RegionConfig, RegionFixture, TerrainFixture};
    use sl_proto::{AssetKey, PlayingAnimation, RegionCoordinates, Uuid};
    use sl_viewer_driver::Viewer;
    use sl_viewer_edit::edit_math::{
        euler_deg_to_rotation, quat_to_rotation, rotation_to_euler_deg,
    };

    use crate::objects::test as objects;
    use crate::sit::test as sit;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How many frames the forward key is held at a time. Frames are not
    /// time — a headless viewer in an empty region runs hundreds a second, and
    /// one loading a busy mainland region a handful — so the hold is short
    /// enough to be answered at any frame rate, and repeated until the avatar
    /// has gone [`WALKED`] or [`WALK_WITHIN`] has passed.
    const WALK_FRAMES: u32 = 30;

    /// How long a walk may take.
    const WALK_WITHIN: Duration = Duration::from_secs(120);

    /// How far a walk must have taken the avatar: more than the metre an
    /// avatar coasts after one step, and well short of anything that stands
    /// in the way on a live grid.
    const WALKED: f32 = 3.0;

    /// How many frames the jump key is held: a tap. A hold takes off once it
    /// has lasted half a second *and* more than four frames (the reference's
    /// `AutomaticFly` rule), and frames are not time — a loaded machine runs a
    /// headless viewer at a handful a second, where six frames outlast the half
    /// second and fly the avatar off. Three never pass the frame bar.
    const JUMP_FRAMES: u32 = 3;

    /// How high a jump must have taken the avatar: Second Life's reaches four
    /// metres and OpenSim's five and a half.
    const JUMPED: f32 = 1.5;

    /// How long the grid is given to show a movement it was asked for.
    const SHOWN_WITHIN: Duration = Duration::from_secs(10);

    /// How long the viewer may take to learn where its avatar is.
    const POSITION_WITHIN: Duration = Duration::from_secs(60);

    /// How often the avatar's position is read while waiting.
    const READ_EVERY: Duration = Duration::from_millis(50);

    /// Where the grid says the avatar of `agent` is.
    fn position_of(agent: &AgentReadout) -> Result<[f32; 3], BodyError> {
        agent
            .position
            .ok_or_else(|| format!("the viewer reports no position: {agent:?}").into())
    }

    /// How high a position is.
    const fn height(at: [f32; 3]) -> f32 {
        let [_x, _y, z] = at;
        z
    }

    /// The distance along the ground between two positions.
    fn ground_distance(a: [f32; 3], b: [f32; 3]) -> f32 {
        let [ax, ay, _az] = a;
        let [bx, by, _bz] = b;
        (ax - bx).hypot(ay - by)
    }

    /// Read the avatar's position until `holds` accepts one or
    /// [`SHOWN_WITHIN`] has passed; the last position either way, and the
    /// highest seen.
    async fn position_until(
        alpha: &Viewer,
        holds: impl Fn([f32; 3]) -> bool,
    ) -> Result<([f32; 3], f32), BodyError> {
        let started = std::time::Instant::now();
        let mut last = position_of(&alpha.agent().await?)?;
        let mut highest = height(last);
        while !holds(last) && started.elapsed() < SHOWN_WITHIN {
            tokio::time::sleep(READ_EVERY).await;
            last = position_of(&alpha.agent().await?)?;
            highest = highest.max(height(last));
        }
        Ok((last, highest))
    }

    /// The smallest up component a foot plane may have and still be a floor:
    /// 60° from level. Second Life lets an avatar stand on steeper ground than
    /// one might think (46° measured on a Mauve bank, `nz` 0.69), and a plane
    /// with no up component at all, `[0, 0, 0, 1]`, is the "nothing under me"
    /// both grids send while the avatar is in the air.
    const FLOOR_UP: f32 = 0.5;

    /// How long an avatar may take to come to stand on a foot plane: Second
    /// Life drops a fresh login in from metres above the ground, and a walk
    /// can end before the fall does.
    const PLANE_WITHIN: Duration = Duration::from_secs(30);

    /// How far below the avatar's centre its foot plane may lie: an avatar's
    /// whole height, with room to spare.
    const PLANE_BELOW: f32 = 2.5;

    /// How far a foot plane may lie under the land height: it is the surface
    /// the avatar rests on, so never metres beneath the ground.
    const PLANE_UNDER_LAND: f32 = 0.5;

    /// Wait until the viewer holds a foot plane the avatar stands on (see
    /// [`foot_plane_holds`]), or [`PLANE_WITHIN`] has passed; the last
    /// reading's fault then.
    async fn stands_on_a_foot_plane(alpha: &Viewer) -> Result<(), BodyError> {
        let started = std::time::Instant::now();
        loop {
            let held = foot_plane_holds(&alpha.agent().await?);
            if held.is_ok() || started.elapsed() >= PLANE_WITHIN {
                return held;
            }
            tokio::time::sleep(READ_EVERY).await;
        }
    }

    /// Whether the viewer holds the foot plane the grid reports under a
    /// standing avatar: a floor (up-facing), under the avatar's centre and
    /// within its height, and not beneath the land. This is the surface the
    /// viewer stands the avatar and its feet on.
    fn foot_plane_holds(agent: &AgentReadout) -> Result<(), BodyError> {
        let [x, y, z] = position_of(agent)?;
        let [nx, ny, nz, w] = agent
            .foot_plane
            .ok_or_else(|| format!("the viewer holds no foot plane: {agent:?}"))?;
        if nz < FLOOR_UP {
            return Err(format!("the foot plane is no floor: {agent:?}").into());
        }
        let plane_z = (w - nx * x - ny * y) / nz;
        let below = z - plane_z;
        if !(0.0..=PLANE_BELOW).contains(&below) {
            return Err(format!(
                "the foot plane lies {below} m below the avatar's centre: {agent:?}"
            )
            .into());
        }
        if let Some(land) = agent.ground_height
            && plane_z < land - PLANE_UNDER_LAND
        {
            return Err(format!(
                "the foot plane lies {} m under the land: {agent:?}",
                land - plane_z
            )
            .into());
        }
        Ok(())
    }

    /// How long a stopped avatar may take to stand with its feet planted:
    /// the walk's coast, the stand animation and the foot IK's ease-in.
    const FEET_WITHIN: Duration = Duration::from_secs(30);

    /// The band a planted ankle sits above the ground under it, metres: the
    /// ankle joint is a sole's height up, never below the ground (a foot sunk
    /// into it) and never well above it (a foot floating). Measured at 5 to
    /// 12 cm on the fake grid's flat ground and slope and 8 cm on OpenSim.
    const ANKLE_CLEARANCE: core::ops::RangeInclusive<f32> = 0.02..=0.2;

    /// How far the two ankles' clearances may differ, metres: a planted pair
    /// stands the same height over its ground, slope or not.
    const CLEARANCE_AGREES: f32 = 0.05;

    /// Wait until the viewer poses the standing avatar with both feet
    /// planted (see [`feet_hold`]), or [`FEET_WITHIN`] has passed; the feet,
    /// or the last reading's fault. [`None`] when the avatar stands in an
    /// uploaded stand rather than a built-in one, as an animation overrider
    /// plays it: such a stand keeps its own legs, in the reference viewer as
    /// here, so there are no planted feet to check.
    async fn feet_planted(alpha: &Viewer) -> Result<Option<FeetReadout>, BodyError> {
        let started = std::time::Instant::now();
        loop {
            let agent = alpha.agent().await?;
            let held = feet_hold(&agent);
            if held.is_ok() || started.elapsed() >= FEET_WITHIN {
                if let Some(feet) = agent.feet
                    && !feet.standing
                    && held.is_err()
                {
                    tracing::warn!(
                        ?feet,
                        "the avatar plays no built-in stand (an animation overrider's \
                         stand keeps its own legs), so its planted feet go unchecked"
                    );
                    return Ok(None);
                }
                return held.map(Some);
            }
            tokio::time::sleep(READ_EVERY).await;
        }
    }

    /// Whether the viewer poses the avatar standing with both feet planted:
    /// a built-in stand playing with the foot IK fully applied, ground found
    /// under each ankle, each ankle a sole's height above its ground, and the
    /// two at the same clearance.
    fn feet_hold(agent: &AgentReadout) -> Result<FeetReadout, BodyError> {
        let feet = agent
            .feet
            .ok_or_else(|| format!("the viewer poses no feet: {agent:?}"))?;
        if !feet.standing {
            return Err(format!("the avatar plays no built-in stand: {feet:?}").into());
        }
        if feet.foot_ik_weight < 1.0 {
            return Err(format!("the foot IK is not fully applied: {feet:?}").into());
        }
        let clearance = |foot: FootReadout| -> Result<f32, BodyError> {
            let ground = foot
                .ground
                .ok_or_else(|| format!("no ground under a foot: {feet:?}"))?;
            let [_x, _y, z] = foot.ankle;
            let clearance = z - ground;
            if ANKLE_CLEARANCE.contains(&clearance) {
                Ok(clearance)
            } else {
                Err(format!("an ankle stands {clearance} m over its ground: {feet:?}").into())
            }
        };
        let (left, right) = (clearance(feet.left)?, clearance(feet.right)?);
        if (left - right).abs() > CLEARANCE_AGREES {
            return Err(format!(
                "the ankles stand {left} m and {right} m over their ground: {feet:?}"
            )
            .into());
        }
        Ok(feet)
    }

    /// Where the avatar is, once the viewer knows: a settled scene on a live
    /// grid can come before the first update that places the own avatar.
    async fn position_known(alpha: &Viewer) -> Result<[f32; 3], BodyError> {
        let started = std::time::Instant::now();
        loop {
            let agent = alpha.agent().await?;
            if let Some(at) = agent.position {
                return Ok(at);
            }
            if started.elapsed() >= POSITION_WITHIN {
                return position_of(&agent);
            }
            tokio::time::sleep(READ_EVERY).await;
        }
    }

    /// Hold the forward key, again and again, until the avatar has gone
    /// [`WALKED`]; how far it went.
    async fn walk(alpha: &Viewer) -> Result<f32, BodyError> {
        let from = position_known(alpha).await?;
        walk_from(alpha, from, WALKED).await
    }

    /// Hold the forward key, again and again, until the avatar is `far` along
    /// the ground from `from`; how far from `from` it went.
    async fn walk_from(alpha: &Viewer, from: [f32; 3], far: f32) -> Result<f32, BodyError> {
        let started = std::time::Instant::now();
        let mut gone = 0.0;
        while started.elapsed() < WALK_WITHIN {
            alpha.hold("ArrowUp", WALK_FRAMES).await?;
            gone = ground_distance(position_of(&alpha.agent().await?)?, from);
            if gone >= far {
                return Ok(gone);
            }
        }
        // The last hold's steps may still be on their way back from the grid.
        let (to, _highest) = position_until(alpha, |at| ground_distance(at, from) >= far).await?;
        Ok(gone.max(ground_distance(to, from)))
    }

    /// Where the walking stage's avatar starts: open ground well south of the
    /// stock box east of the landing point, which two walks east from the
    /// landing point would meet and be stopped by, as at a live grid's prim.
    const IN_THE_OPEN: (f32, f32) = (100.0, 100.0);

    /// **Walking and jumping**: the forward key walks the
    /// avatar from where the login put it, a tap of the jump key takes it off
    /// the ground, and the forward key walks it again once it is down.
    #[sl_e2e::stage_test]
    fn the_own_avatar_walks_and_jumps_on_a_grid_that_moves_it() -> Result<(), TestError> {
        let (east, north) = IN_THE_OPEN;
        let ground = RegionConfig::default().terrain.height_at(east, north);
        StageBuilder::new("movement")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .start_position(RegionCoordinates::new(east, north, ground + 1.0))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;

                let walked = walk(alpha).await?;
                assert!(
                    walked >= WALKED,
                    "the forward key moved the avatar {walked} m from where it logged in"
                );
                stands_on_a_foot_plane(alpha).await?;
                let _feet = feet_planted(alpha).await?;

                let ground = height(position_of(&alpha.agent().await?)?);
                alpha.hold("PageUp", JUMP_FRAMES).await?;
                let (_at, highest) =
                    position_until(alpha, |at| height(at) - ground >= JUMPED).await?;
                assert!(
                    highest - ground >= JUMPED,
                    "a tap of the jump key took the avatar {} m off the ground",
                    highest - ground
                );
                // Back down before the next walk: at rest within a step of
                // the height it jumped from.
                let (down, _highest) =
                    position_until(alpha, |at| (height(at) - ground).abs() < 0.5).await?;
                assert!(
                    (height(down) - ground).abs() < 0.5,
                    "the jump left the avatar {} m off the ground it jumped from: {:?}",
                    height(down) - ground,
                    alpha.agent().await?
                );

                let walked = walk(alpha).await?;
                assert!(
                    walked >= WALKED,
                    "the forward key moved the avatar {walked} m after its jump"
                );
                stands_on_a_foot_plane(alpha).await?;
                let _feet = feet_planted(alpha).await?;
                Ok(())
            })?;
        Ok(())
    }

    /// The ridge the slope stage stands on: level along west to east, rising
    /// from the south edge to the centre line at about 21°, so an avatar
    /// facing along it has one foot uphill of the other.
    const RIDGE: Heightfield = Heightfield::Ridge {
        base: 20.0,
        peak: 70.0,
    };

    /// Where the slope stage's avatar starts: halfway up the ridge's south
    /// flank, well clear of its crest.
    const ON_THE_FLANK: (f32, f32) = (128.0, 64.0);

    /// How much higher the ground under one foot must be than under the
    /// other for the stage to be standing on a slope at all, metres.
    const UPHILL: f32 = 0.02;

    /// **Feet on a slope**: an avatar that walks along a hillside and stops
    /// stands with both feet planted on it — one higher than the other, each
    /// a sole's height over its own ground — rather than one buried in the
    /// hill and the other in the air.
    #[sl_e2e::stage_test]
    fn the_own_avatar_stands_with_both_feet_on_a_slope() -> Result<(), TestError> {
        let (east, north) = ON_THE_FLANK;
        StageBuilder::new("movement_slope")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .region(RegionConfig {
                terrain: TerrainFixture::default().with_heights(RIDGE),
                ..RegionConfig::default()
            })
            .start_position(RegionCoordinates::new(
                east,
                north,
                RIDGE.height_at(east, north) + 1.0,
            ))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let walked = walk(alpha).await?;
                assert!(
                    walked >= WALKED,
                    "the forward key moved the avatar {walked} m along the slope"
                );
                stands_on_a_foot_plane(alpha).await?;
                // The fake grid plays the built-in stand, so the feet are
                // always there to check.
                let feet = feet_planted(alpha)
                    .await?
                    .ok_or("the avatar plays no built-in stand on the fake grid")?;
                let (Some(left), Some(right)) = (feet.left.ground, feet.right.ground) else {
                    return Err(format!("no ground under a foot: {feet:?}").into());
                };
                assert!(
                    (left - right).abs() >= UPHILL,
                    "the feet stand on level ground, not the slope: {feet:?}"
                );
                Ok(())
            })?;
        Ok(())
    }

    /// The uploaded animation the constraint stage plays.
    const PLANTED_FEET: Uuid = Uuid::from_u128(0x7F01);

    /// **An animation's own ground constraints**
    /// ([[viewer-avatar-keyframe-constraints]]): an uploaded animation whose
    /// keyframes lift both feet 17 cm, but which holds each to the ground
    /// under it, leaves an avatar on a hillside standing with one foot higher
    /// than the other, each a sole's height over its own ground. The built-in
    /// stand still plays beneath it, but its foot IK leaves the legs alone.
    #[sl_e2e::stage_test]
    fn an_animations_ground_constraints_hold_the_feet_to_a_slope() -> Result<(), TestError> {
        let (east, north) = ON_THE_FLANK;
        let mut fixture = RegionFixture::new();
        fixture.terrain = TerrainFixture::default().with_heights(RIDGE);
        let _previous = fixture.assets.insert(
            AssetKey::from(PLANTED_FEET),
            sl_test_assets::anim::planted_feet_animation_asset(),
        );
        StageBuilder::new("movement_constraints")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .region(fixture.into_region(RegionConfig::default()))
            .start_position(RegionCoordinates::new(
                east,
                north,
                RIDGE.height_at(east, north) + 1.0,
            ))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                // Face along the slope and come to rest in the built-in stand.
                let _walked = walk(alpha).await?;
                let _feet = feet_planted(alpha)
                    .await?
                    .ok_or("the avatar plays no built-in stand on the fake grid")?;

                let agent_id = stage.agent_id("Alpha")?;
                let agent = stage.agent("Alpha").await?;
                let now = std::time::Instant::now();
                agent
                    .with_sim(|sim| {
                        sim.send_avatar_animation(
                            agent_id,
                            &[
                                PlayingAnimation {
                                    anim_id: STAND,
                                    sequence_id: 1,
                                    source_id: None,
                                },
                                PlayingAnimation {
                                    anim_id: PLANTED_FEET,
                                    sequence_id: 2,
                                    source_id: None,
                                },
                            ],
                            now,
                        )
                    })
                    .await?;

                let started = std::time::Instant::now();
                let feet = loop {
                    let held = constrained_feet(&alpha.agent().await?);
                    if held.is_ok() || started.elapsed() >= FEET_WITHIN {
                        break held?;
                    }
                    tokio::time::sleep(READ_EVERY).await;
                };
                let (Some(left), Some(right)) = (feet.left.ground, feet.right.ground) else {
                    return Err(format!("no ground under a foot: {feet:?}").into());
                };
                assert!(
                    (left - right).abs() >= UPHILL,
                    "the feet stand on level ground, not the slope: {feet:?}"
                );
                Ok(())
            })?;
        Ok(())
    }

    /// Whether the viewer poses the avatar with both feet on the ground by an
    /// animation's own constraints: over a built-in stand whose foot IK has
    /// let go of the legs, each ankle a sole's height above its ground.
    fn constrained_feet(agent: &AgentReadout) -> Result<FeetReadout, BodyError> {
        let feet = agent
            .feet
            .ok_or_else(|| format!("the viewer poses no feet: {agent:?}"))?;
        if !feet.standing {
            return Err(format!("the built-in stand has stopped: {feet:?}").into());
        }
        if feet.foot_ik_weight > 0.01 {
            return Err(format!("the stand's foot IK still moves the legs: {feet:?}").into());
        }
        for foot in [feet.left, feet.right] {
            let [_x, _y, z] = foot.ankle;
            let ground = foot
                .ground
                .ok_or_else(|| format!("no ground under a foot: {feet:?}"))?;
            if !ANKLE_CLEARANCE.contains(&(z - ground)) {
                return Err(format!("an ankle is not on its ground: {feet:?}").into());
            }
        }
        Ok(feet)
    }

    /// The ramp the prim-floor stage builds: its length up the slope, its
    /// width and its thickness, metres.
    pub(crate) const RAMP_SIZE: [f32; 3] = [6.0, 2.5, 0.2];

    /// The floor at the ramp's top: its length on along the walk, its width
    /// and its thickness, metres.
    pub(crate) const FLOOR_SIZE: [f32; 3] = [5.0, 4.0, 0.2];

    /// How steeply the ramp rises, degrees: well within what either grid
    /// lets an avatar walk up, and enough to lift it a metre and a quarter
    /// over its length.
    const RAMP_PITCH_DEG: f32 = 12.0;

    /// How far ahead of the avatar the ramp starts, metres: clear of its
    /// body.
    const RAMP_AHEAD: f32 = 1.5;

    /// How far the ramp's lower edge is sunk under the land, metres, so that
    /// the walk meets no lip there.
    const RAMP_SINK: f32 = 0.05;

    /// How far the floor reaches back under the ramp's upper edge, metres,
    /// so that there is no gap between the two.
    const FLOOR_OVERLAP: f32 = 0.1;

    /// How far up the ramp the first walk goes, metres past its start: the
    /// metre a walk coasts on still leaves it on the ramp, metres short of
    /// its top.
    const UP_THE_RAMP: f32 = 2.0;

    /// How far onto the floor the second walk goes, metres past its near
    /// edge: the coast still leaves it metres short of the far one.
    const ONTO_THE_FLOOR: f32 = 1.0;

    /// The least the foot plane's normal may agree with the prim face's, as
    /// the cosine of the angle between them: about 8°.
    const FACE_ALIGNED: f32 = 0.99;

    /// How far the foot plane may lie from the prim's top face under the
    /// avatar, metres.
    const ON_THE_FACE: f32 = 0.1;

    /// How far above the land the foot plane must lie under the avatar,
    /// metres, for the avatar to stand on the prim rather than the ground: a
    /// metre up the ramp it is already a quarter of a metre.
    const ABOVE_THE_LAND: f32 = 0.2;

    /// How long the grid may take to hold a prim as it was shaped.
    const HELD_WITHIN: Duration = Duration::from_secs(60);

    /// How closely a prim's size and position must match what was typed,
    /// metres.
    const HELD_TO: f32 = 0.05;

    /// How far the avatar's heading may have turned while it built, radians:
    /// the ramp lies along the heading it had before.
    const HEADING_KEPT: f32 = 0.03;

    /// `v` turned by the quaternion `rotation` (`[x, y, z, w]`).
    fn turned(rotation: [f32; 4], v: [f32; 3]) -> [f32; 3] {
        let [qx, qy, qz, qw] = rotation;
        let [vx, vy, vz] = v;
        // t = 2 q × v; v' = v + w t + q × t.
        let (tx, ty, tz) = (
            2.0 * (qy * vz - qz * vy),
            2.0 * (qz * vx - qx * vz),
            2.0 * (qx * vy - qy * vx),
        );
        [
            vx + qw * tx + (qy * tz - qz * ty),
            vy + qw * ty + (qz * tx - qx * tz),
            vz + qw * tz + (qx * ty - qy * tx),
        ]
    }

    /// The top face of the box prim `node` as a plane `[nx, ny, nz, w]` with
    /// `n · p = w`, as the grid holds the prim.
    fn top_face(node: &WorldNode) -> Result<[f32; 4], BodyError> {
        let (Some(at), Some(rotation), Some([_x, _y, thickness])) =
            (node.position, node.rotation, node.scale)
        else {
            return Err(format!("the prim is not placed: {node:?}").into());
        };
        let [nx, ny, nz] = turned(rotation, [0.0, 0.0, 1.0]);
        let [x, y, z] = at;
        Ok([nx, ny, nz, nx * x + ny * y + nz * z + thickness / 2.0])
    }

    /// The height of `plane` (`[nx, ny, nz, w]`) over the point `(x, y)`.
    fn height_on(plane: [f32; 4], x: f32, y: f32) -> f32 {
        let [nx, ny, nz, w] = plane;
        (w - nx * x - ny * y) / nz
    }

    /// Read the prim `prim` until the grid holds it at `size`, centred on
    /// `at`, or [`HELD_WITHIN`] has passed.
    async fn held(
        alpha: &Viewer,
        prim: sl_proto::Uuid,
        size: [f32; 3],
        at: [f32; 3],
    ) -> Result<WorldNode, BodyError> {
        let close = |held: Option<[f32; 3]>, wanted: [f32; 3]| {
            held.is_some_and(|held| {
                held.iter()
                    .zip(wanted)
                    .all(|(side, wanted)| (side - wanted).abs() < HELD_TO)
            })
        };
        let started = std::time::Instant::now();
        loop {
            let node = alpha
                .world()
                .locator(WorldLocator::full_id(prim))
                .timeout(HELD_WITHIN)
                .node()
                .await?;
            if close(node.scale, size) && close(node.position, at) {
                return Ok(node);
            }
            if started.elapsed() >= HELD_WITHIN {
                return Err(
                    format!("the grid holds {node:?}, not a prim of {size:?} at {at:?}").into(),
                );
            }
            tokio::time::sleep(READ_EVERY).await;
        }
    }

    /// Wait until the viewer holds a foot plane on the prim face `face` (see
    /// [`on_the_face`]), or [`PLANE_WITHIN`] has passed; the last reading's
    /// fault then.
    async fn stands_on(alpha: &Viewer, face: [f32; 4]) -> Result<(), BodyError> {
        let started = std::time::Instant::now();
        loop {
            let held = on_the_face(&alpha.agent().await?, face);
            if held.is_ok() || started.elapsed() >= PLANE_WITHIN {
                return held;
            }
            tokio::time::sleep(READ_EVERY).await;
        }
    }

    /// Whether the foot plane the viewer holds is the prim face `face`: the
    /// same tilt, the same height under the avatar, and above the land there.
    fn on_the_face(agent: &AgentReadout, face: [f32; 4]) -> Result<(), BodyError> {
        let [x, y, _z] = position_of(agent)?;
        let plane = agent
            .foot_plane
            .ok_or_else(|| format!("the viewer holds no foot plane: {agent:?}"))?;
        let [nx, ny, nz, _w] = plane;
        let [fx, fy, fz, _fw] = face;
        let length = (nx * nx + ny * ny + nz * nz).sqrt();
        if length * FACE_ALIGNED > nx * fx + ny * fy + nz * fz {
            return Err(format!(
                "the foot plane {plane:?} is not tilted as the prim's face {face:?}: {agent:?}"
            )
            .into());
        }
        let (on, face_height) = (height_on(plane, x, y), height_on(face, x, y));
        if (on - face_height).abs() > ON_THE_FACE {
            return Err(format!(
                "the foot plane lies at {on} m under the avatar, the prim's face at \
                 {face_height} m: {agent:?}"
            )
            .into());
        }
        let land = agent
            .ground_height
            .ok_or_else(|| format!("the viewer knows no land height: {agent:?}"))?;
        if on - land < ABOVE_THE_LAND {
            return Err(format!(
                "the foot plane lies {} m over the land, not on a prim: {agent:?}",
                on - land
            )
            .into());
        }
        Ok(())
    }

    /// The Build window's rotation fields (degrees about X, Y, Z) for the
    /// ramp: pitched [`RAMP_PITCH_DEG`] about its own Y, which tips its +X
    /// end up, then turned to `heading` (radians from east). The fields
    /// compose as the reference's `LLQuaternion::setQuat(roll, pitch, yaw)`,
    /// the yaw applied first and the pitch then about the region's Y, so
    /// `[0, -pitch, heading]` tilts the ramp sideways for any heading but
    /// east; the triple is read off the wanted rotation instead.
    fn ramp_turn_deg(heading: f32) -> [f32; 3] {
        let turn = Quat::from_rotation_z(heading)
            .mul_quat(Quat::from_rotation_y(-RAMP_PITCH_DEG.to_radians()));
        rotation_to_euler_deg(&quat_to_rotation(turn))
    }

    /// Where the rotation the Build window makes of `fields` (degrees about
    /// X, Y, Z) carries a prim's +X and +Y axes.
    fn axes_of(fields: [f32; 3]) -> ([f32; 3], [f32; 3]) {
        let rotation = euler_deg_to_rotation(fields);
        let quat = [rotation.x, rotation.y, rotation.z, rotation.s];
        (turned(quat, [1.0, 0.0, 0.0]), turned(quat, [0.0, 1.0, 0.0]))
    }

    /// The ramp's rotation fields tip its +X end up along every heading and
    /// keep its sides level, read through the Build window's own Euler
    /// composition; the plain `[0, -pitch, heading]` the stage typed before
    /// tilted a ramp built south sideways, as aditi showed.
    #[test]
    fn the_ramp_rises_along_every_heading_and_keeps_its_sides_level() {
        let pitch = RAMP_PITCH_DEG.to_radians();
        for heading_deg in [0.0_f32, 45.0, 90.0, 180.0, -90.0, -135.0] {
            let heading = heading_deg.to_radians();
            let (up_the_ramp, across) = axes_of(ramp_turn_deg(heading));
            let wanted = [
                heading.cos() * pitch.cos(),
                heading.sin() * pitch.cos(),
                pitch.sin(),
            ];
            for (got, want) in up_the_ramp.into_iter().zip(wanted) {
                assert!(
                    (got - want).abs() < 1.0e-4,
                    "heading {heading_deg}°: +X goes to {up_the_ramp:?}, not {wanted:?}"
                );
            }
            let [_x, _y, side_rise] = across;
            assert!(
                side_rise.abs() < 1.0e-4,
                "heading {heading_deg}°: the ramp's side rises {side_rise}"
            );
        }
        let (_up, across) = axes_of([0.0, -RAMP_PITCH_DEG, -90.0]);
        let [_x, _y, side_rise] = across;
        assert!(
            side_rise.abs() > 0.2,
            "the plain triple tilts a ramp built south sideways: {across:?}"
        );
    }

    /// The prims the floor stage builds, by full id: the ramp and the floor.
    struct Built {
        /// The ramp.
        ramp: sl_proto::Uuid,
        /// The floor at its top.
        floor: sl_proto::Uuid,
    }

    /// Build, from the Build window, a ramp rising from just ahead of the
    /// avatar along `heading` (radians from east) and a level floor at its
    /// top, the ramp's lower edge sunk just under `land`; and leave build
    /// mode again. The ramp is the first prim rezzed and shaped, the floor
    /// rezzed on it.
    async fn build_ramp_and_floor(
        stage: &Stage,
        alpha: &Viewer,
        from: [f32; 3],
        heading: f32,
        land: f32,
    ) -> Result<(Built, [f32; 4], [f32; 4]), BodyError> {
        let (ahead_x, ahead_y) = (heading.cos(), heading.sin());
        let [x, y, _z] = from;
        let ahead = |along: f32| (x + along * ahead_x, y + along * ahead_y);
        let pitch = RAMP_PITCH_DEG.to_radians();
        let [length, _width, thickness] = RAMP_SIZE;
        let [floor_length, _floor_width, floor_thickness] = FLOOR_SIZE;
        let (run, rise) = (length * pitch.cos(), length * pitch.sin());
        let foot_z = land - RAMP_SINK;
        // The ramp's top face runs from its lower edge `RAMP_AHEAD` ahead up
        // to `rise` over it; the box's centre is half its thickness below
        // that face's centre, along the face's normal.
        let (ramp_x, ramp_y) = ahead(RAMP_AHEAD + run / 2.0 + thickness / 2.0 * pitch.sin());
        let ramp_at = [
            ramp_x,
            ramp_y,
            foot_z + rise / 2.0 - thickness / 2.0 * pitch.cos(),
        ];
        let (floor_x, floor_y) = ahead(RAMP_AHEAD + run - FLOOR_OVERLAP + floor_length / 2.0);
        let floor_at = [floor_x, floor_y, foot_z + rise - floor_thickness / 2.0];
        let heading_deg = heading.to_degrees();

        let (build, _spot) = objects::rez_a_prim(stage, alpha).await?;
        let ramp = objects::the_selected_prim(alpha).await?;
        let _ramp_name = objects::name_it(stage, alpha, &build, "Ramp").await?;
        objects::shape_and_place(&build, RAMP_SIZE, ramp_turn_deg(heading), ramp_at).await?;
        let _spot = objects::place_a_prim(stage, alpha, &build, Some(ramp)).await?;
        let floor = objects::the_selected_prim(alpha).await?;
        let _floor_name = objects::name_it(stage, alpha, &build, "Floor").await?;
        objects::shape_and_place(&build, FLOOR_SIZE, [0.0, 0.0, heading_deg], floor_at).await?;

        alpha.press("Escape").await?;
        alpha.press("Escape").await?;
        let _cleared = alpha
            .expect_state(Probe::Selection)
            .timeout(HELD_WITHIN)
            .to_equal(json!([]))
            .await?;
        alpha.press("Ctrl+B").await?;
        let _closed = alpha
            .expect(&build)
            .timeout(HELD_WITHIN)
            .to_be_hidden()
            .await?;

        let ramp_face = top_face(&held(alpha, ramp, RAMP_SIZE, ramp_at).await?)?;
        let floor_face = top_face(&held(alpha, floor, FLOOR_SIZE, floor_at).await?)?;
        // The ramp's face has to rise along the heading: a turn written
        // another way than meant tips it sideways or down.
        let wanted = [-pitch.sin() * ahead_x, -pitch.sin() * ahead_y, pitch.cos()];
        let [nx, ny, nz, _w] = ramp_face;
        let [wx, wy, wz] = wanted;
        if nx * wx + ny * wy + nz * wz < FACE_ALIGNED {
            return Err(format!(
                "the ramp's top face points {ramp_face:?}, not {wanted:?} up the walk"
            )
            .into());
        }
        Ok((Built { ramp, floor }, ramp_face, floor_face))
    }

    /// How many clicks a select is given to leave exactly its prim selected.
    const SELECT_TRIES: u32 = 3;

    /// How long a click's selection may take to arrive.
    const SELECTED_WITHIN: Duration = Duration::from_secs(10);

    /// Select `object`, the prim `prim`, and wait until it is all that is
    /// selected, clicking again if something else was: the select action
    /// waits for build mode, not for the selection, and a click on the
    /// floor under the avatar has hit a probe volume round other content.
    /// The Delete that follows must not reach anything else.
    async fn select_only(
        alpha: &Viewer,
        object: &sl_viewer_driver::WorldHandle,
        prim: sl_proto::Uuid,
    ) -> Result<(), BodyError> {
        let mut selected = Vec::new();
        for _try in 0..SELECT_TRIES {
            let _clicked = object.select().await?;
            let started = std::time::Instant::now();
            loop {
                selected = alpha.selection().await?;
                if let [only] = selected.as_slice()
                    && only.full_id == prim
                {
                    return Ok(());
                }
                if started.elapsed() >= SELECTED_WITHIN {
                    break;
                }
                tokio::time::sleep(READ_EVERY).await;
            }
        }
        Err(format!("a click on {prim} left {selected:?} selected").into())
    }

    /// Delete the prims the floor stage built, each selected with the Build
    /// window's Move tool: a pie opened on the floor under the avatar's feet
    /// puts its lower slices under the toolbar.
    async fn take_down(alpha: &Viewer, built: &Built) -> Result<(), BodyError> {
        let build = alpha.ui().window("build-tools");
        alpha.press("Ctrl+B").await?;
        let _open = alpha
            .expect(&build)
            .timeout(HELD_WITHIN)
            .to_be_visible()
            .await?;
        let _move = build
            .get(Locator::role(Role::Radio).name_key("build-tool-move"))
            .click()
            .await?;
        for prim in [built.floor, built.ramp] {
            let object = alpha
                .world()
                .locator(WorldLocator::full_id(prim))
                .timeout(HELD_WITHIN);
            select_only(alpha, &object, prim).await?;
            alpha.press("Delete").await?;
            let _gone = alpha
                .expect_world(&object)
                .timeout(HELD_WITHIN)
                .to_be_detached()
                .await?;
        }
        alpha.press("Escape").await?;
        alpha.press("Ctrl+B").await?;
        let _closed = alpha
            .expect(&build)
            .timeout(HELD_WITHIN)
            .to_be_hidden()
            .await?;
        Ok(())
    }

    /// How many frames the forward key is held for one step towards a spot:
    /// a tap, after which the avatar is let come to rest. A walk held until
    /// the avatar reads far enough runs metres past it, as the readout lags
    /// the walk.
    const STEP_FRAMES: u32 = 10;

    /// How far the avatar may still move between two reads [`REST_EVERY`]
    /// apart and count as at rest, metres.
    const AT_REST: f32 = 0.02;

    /// How far apart the avatar's position is read while it comes to rest.
    const REST_EVERY: Duration = Duration::from_millis(300);

    /// How long a step may take to come to rest.
    const REST_WITHIN: Duration = Duration::from_secs(10);

    /// Wait until the avatar stops moving, or [`REST_WITHIN`] has passed;
    /// where it is.
    async fn at_rest(alpha: &Viewer) -> Result<[f32; 3], BodyError> {
        let started = std::time::Instant::now();
        let mut last = position_of(&alpha.agent().await?)?;
        loop {
            tokio::time::sleep(REST_EVERY).await;
            let now = position_of(&alpha.agent().await?)?;
            if distance(now, last) < AT_REST || started.elapsed() >= REST_WITHIN {
                return Ok(now);
            }
            last = now;
        }
    }

    /// Step the avatar forward, a tap at a time and at rest after each, until
    /// it is `far` along the ground from `from`.
    async fn step_from(alpha: &Viewer, from: [f32; 3], far: f32) -> Result<(), BodyError> {
        let started = std::time::Instant::now();
        loop {
            let at = at_rest(alpha).await?;
            let gone = ground_distance(at, from);
            if gone >= far {
                tracing::info!(gone, far, ?at, "stepped far enough");
                return Ok(());
            }
            if started.elapsed() >= WALK_WITHIN {
                return Err(format!(
                    "the forward key moved the avatar {gone} m of {far} m: {:?}",
                    alpha.agent().await?
                )
                .into());
            }
            alpha.hold("ArrowUp", STEP_FRAMES).await?;
        }
    }

    /// Walk the avatar up the ramp and onto the floor, checking it stands on
    /// each.
    async fn up_the_ramp_onto_the_floor(
        alpha: &Viewer,
        from: [f32; 3],
        ramp_face: [f32; 4],
        floor_face: [f32; 4],
    ) -> Result<(), BodyError> {
        step_from(alpha, from, RAMP_AHEAD + UP_THE_RAMP).await?;
        stands_on(alpha, ramp_face).await?;
        let _feet = feet_planted(alpha).await?;

        let [length, _width, _thickness] = RAMP_SIZE;
        let onto = RAMP_AHEAD + length * RAMP_PITCH_DEG.to_radians().cos() - FLOOR_OVERLAP
            + ONTO_THE_FLOOR;
        step_from(alpha, from, onto).await?;
        stands_on(alpha, floor_face).await?;
        let _feet = feet_planted(alpha).await?;
        Ok(())
    }

    /// The heading the stage builds along on aditi, radians from east:
    /// south, down the land. At [`sit::build_spot`] the land rises some 6°
    /// to the east and as much to the north, so a ramp built east rose no
    /// faster than the land (the foot plane 0.03 and 0.1 m over it two
    /// metres up). The process backend's spot, 16 m north of the other's,
    /// ends its ramp and floor some 4 m short of where the other stands.
    const BUILD_HEADING: f32 = -core::f32::consts::FRAC_PI_2;

    /// How far from a heading the avatar may face once turned to it,
    /// radians.
    const FACING_WITHIN: f32 = 0.08;

    /// How many frames a turn key is held at most: halved after each turn
    /// past the heading.
    const TURN_FRAMES: u32 = 8;

    /// How long a turn to a heading may take.
    const TURN_WITHIN: Duration = Duration::from_secs(60);

    /// `heading` less `target`, wrapped to `-π..=π`.
    fn heading_off(heading: f32, target: f32) -> f32 {
        (heading - target + core::f32::consts::PI).rem_euclid(core::f32::consts::TAU)
            - core::f32::consts::PI
    }

    /// The heading the viewer knows the avatar faces.
    async fn heading_known(alpha: &Viewer) -> Result<f32, BodyError> {
        let agent = alpha.agent().await?;
        agent
            .heading
            .ok_or_else(|| format!("the viewer knows no heading: {agent:?}").into())
    }

    /// Turn the avatar with the arrow keys until it faces `target` (radians
    /// from east) to within `within`. A turn key is held for fewer frames
    /// each time a turn passes the heading, and for more when one moved the
    /// avatar not at all.
    async fn turn_to(alpha: &Viewer, target: f32, within: f32) -> Result<(), BodyError> {
        let started = std::time::Instant::now();
        let mut frames = TURN_FRAMES;
        let mut off = heading_off(heading_known(alpha).await?, target);
        loop {
            if off.abs() <= within {
                return Ok(());
            }
            if started.elapsed() >= TURN_WITHIN {
                return Err(format!(
                    "the avatar still faces {off} rad off {target} after {TURN_WITHIN:?}"
                )
                .into());
            }
            // The left arrow turns counter-clockwise, raising the heading.
            let key = if off < 0.0 { "ArrowLeft" } else { "ArrowRight" };
            alpha.hold(key, frames).await?;
            tokio::time::sleep(REST_EVERY).await;
            let now = heading_off(heading_known(alpha).await?, target);
            if now.signum() != off.signum() {
                frames = (frames / 2).max(1);
            } else if (now - off).abs() < f32::EPSILON {
                frames = frames.saturating_mul(2).min(TURN_FRAMES);
            }
            off = now;
        }
    }

    /// On aditi, bring the avatar to the Morris sandbox spot the seated
    /// crossing rezzes at ([`sit::build_spot`]), which a map teleport reaches
    /// directly, and turn it to [`BUILD_HEADING`].
    async fn to_the_aditi_build_spot(stage: &Stage, alpha: &Viewer) -> Result<(), BodyError> {
        sit::teleport_to(alpha, sit::build_spot(stage)).await?;
        turn_to(alpha, BUILD_HEADING, FACING_WITHIN).await
    }

    /// **A prim ramp and floor** ([[viewer-avatar-ground-from-collision-plane]]):
    /// on a live grid, whose avatar controller collides with prims (the fake
    /// grid's has none), the avatar builds a ramp rising ahead of it and a
    /// floor at its top, and walks up onto both. Halfway up the ramp the foot
    /// plane the viewer holds is the ramp's tilted top face, over the land,
    /// and on the floor it is the floor's level one, a metre and more over
    /// it; each time the feet are planted on it as on the ground, unless an
    /// overrider's stand keeps its own legs. The prims are deleted again.
    ///
    /// It needs a dozen metres of empty land the avatar may build on ahead
    /// of it: on the local OpenSim each start is on such ground. On aditi,
    /// which logs the avatar in wherever the last stage left it, the avatar
    /// first teleports to the Morris sandbox the seated crossing rezzes in
    /// and turns south, down the land.
    #[sl_e2e::stage_test]
    fn the_own_avatar_walks_up_a_prim_ramp_onto_a_prim_floor() -> Result<(), TestError> {
        StageBuilder::new("movement_prim_floor")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::LiveGrid(
                "a grid's avatar controller colliding with prims (the fake grid's has none)",
            ))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                objects::arrived(alpha).await?;
                if stage.on_grid() == Grid::Aditi {
                    to_the_aditi_build_spot(stage, alpha).await?;
                }
                stands_on_a_foot_plane(alpha).await?;
                let from = position_known(alpha).await?;
                let readout = alpha.agent().await?;
                let heading = readout
                    .heading
                    .ok_or_else(|| format!("the viewer knows no heading: {readout:?}"))?;
                let land = readout
                    .ground_height
                    .ok_or_else(|| format!("the viewer knows no land height: {readout:?}"))?;
                let (built, ramp_face, floor_face) =
                    build_ramp_and_floor(stage, alpha, from, heading, land).await?;
                let walked: Result<(), BodyError> = async {
                    let now = alpha.agent().await?;
                    let turned_by = now.heading.map(|now| {
                        let turn = (now - heading).abs();
                        turn.min(core::f32::consts::TAU - turn)
                    });
                    if turned_by.is_none_or(|turn| turn > HEADING_KEPT) {
                        return Err(format!(
                            "the avatar turned from heading {heading} while it built: {now:?}"
                        )
                        .into());
                    }
                    up_the_ramp_onto_the_floor(alpha, from, ramp_face, floor_face).await
                }
                .await;
                // Taken down whether or not the walk held, so that a failed
                // run leaves nothing in the next one's way.
                take_down(alpha, &built).await?;
                walked
            })?;
        Ok(())
    }

    /// How many frames the flycam's own forward key is held: at its 10 m/s
    /// and the headless viewer's 60 Hz, ten metres.
    const FLY_FRAMES: u32 = 60;

    /// How far the flycam must have flown from where it started.
    const FLOWN: f32 = 4.0;

    /// How long the grid is given to show a walk nobody asked for, after the
    /// camera has flown: a step it was sent would be back well within it.
    const NO_WALK_WITHIN: Duration = Duration::from_secs(2);

    /// How far the avatar may drift while only the camera flies: well under
    /// the metre a single step coasts on.
    const STILL_WITHIN: f32 = 0.25;

    /// The agent's camera eye, or an error saying the viewer reports none.
    fn eye_of(agent: &AgentReadout) -> Result<[f32; 3], BodyError> {
        agent
            .camera_eye
            .ok_or_else(|| format!("the viewer reports no camera eye: {agent:?}").into())
    }

    /// The straight-line distance between two points.
    fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
        let [ax, ay, az] = a;
        let [bx, by, bz] = b;
        ((ax - bx).powi(2) + (ay - by).powi(2) + (az - bz).powi(2)).sqrt()
    }

    /// **The avatar keys in the flycam** ([[viewer-flycam-avatar-movement-keys]]):
    /// with the camera switched to the flycam, `W` — the flycam's own forward
    /// key — flies the camera and leaves the avatar where it stands, while the
    /// arrow still walks the avatar, as the reference's flycam leaves the
    /// keyboard's movement keys to the avatar. Until the fix every avatar key
    /// was dead in the flycam.
    ///
    /// It starts where the login puts it, so it runs on a live grid too: it
    /// walks once, which stops short of the fake grid's stock box east of the
    /// landing point.
    #[sl_e2e::stage_test]
    fn the_arrow_walks_the_avatar_in_the_flycam_and_w_flies_only_the_camera()
    -> Result<(), TestError> {
        StageBuilder::new("movement_flycam")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let from = position_known(alpha).await?;
                alpha.press("Alt+Shift+F").await?;
                let _flycam = alpha
                    .expect_state(Probe::Agent)
                    .at("/camera")
                    .to_equal(json!(CameraView::Flycam))
                    .await?;

                // The flycam's own key: the camera flies, the body stays.
                let started = eye_of(&alpha.agent().await?)?;
                alpha.hold("w", FLY_FRAMES).await?;
                let mut flown = eye_of(&alpha.agent().await?)?;
                for _read in 0..60 {
                    if distance(flown, started) >= FLOWN {
                        break;
                    }
                    flown = eye_of(&alpha.agent().await?)?;
                }
                assert!(
                    distance(flown, started) >= FLOWN,
                    "W flew the flycam from {started:?} to {flown:?}"
                );
                tokio::time::sleep(NO_WALK_WITHIN).await;
                let stayed = position_of(&alpha.agent().await?)?;
                assert!(
                    ground_distance(stayed, from) < STILL_WITHIN,
                    "W in the flycam moved the avatar from {from:?} to {stayed:?}"
                );

                // The avatar's key: the body walks, and the camera stays a
                // flycam.
                let walked = walk(alpha).await?;
                assert!(
                    walked >= WALKED,
                    "the arrow in the flycam moved the avatar {walked} m"
                );
                let after = alpha.agent().await?;
                assert_eq!(
                    after.camera,
                    Some(CameraView::Flycam),
                    "walking the avatar left the flycam"
                );
                Ok(())
            })?;
        Ok(())
    }
}
