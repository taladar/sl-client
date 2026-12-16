//! End-to-end test for sitting on an object and standing up again, through
//! the automation driver alone, against each flavour of the fake grid
//! ([[gridspec-sit-stand]]).
//!
//! The two live grids answer a sit alike where it matters to a viewer — an
//! `AvatarSitResponse` with its `AutoPilot` flag set, and the avatar's own
//! object re-sent as a child of the seat — and differ in three things a
//! viewer has to take as they come (`book/src/gridspec/movement.md`
//! § Sitting):
//!
//! - where the avatar is put when it stands up: a third of a metre in front
//!   of where it sat on Second Life, two thirds of a metre in front and more
//!   than half a metre up on OpenSim, from where both drop it to the
//!   ground;
//! - what the response says of a scripted seat's position, which the viewer
//!   must not place the avatar by;
//! - and a sit on an object the region does not have, which Second Life
//!   refuses with a named alert and OpenSim does not answer at all.
//!
//! Each flavour is run through the same steps: sit by the object's pie, be
//! shown seated, stand by the same pie, be shown standing where that grid
//! puts an avatar and come to rest on the ground beneath it; then sit on an
//! object the grid has dropped without a word, and be told so on the one grid
//! that says it.
//!
//! On a live grid, whose scripts run, the avatar also rides a scripted cube
//! over a region border, and the viewer is held to keeping it seated and drawn
//! on its seat through the hand-over ([[viewer-seated-region-crossing]]).

#[cfg(test)]
pub(crate) mod test {
    use core::time::Duration;

    use pretty_assertions::assert_eq;
    use serde_json::json;
    use sl_automation_proto::{Anchor, Locator, Probe, Role, WorldKind, WorldLocator, WorldNode};
    use sl_e2e::{Backend, BodyError, Grid, Need, Stage, StageBuilder};
    use sl_fake_grid::{AVATAR_CENTRE_ABOVE_GROUND_M, ImitatedGrid, TerrainFixture};
    use sl_proto::{AgentKey, ObjectKey, RegionLocalObjectId, Uuid, Vector};
    use sl_viewer_driver::Viewer;

    use crate::handover::test as handover;
    use crate::objects::test as objects;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long the viewer is given to show what the grid sent.
    const WAIT: Duration = Duration::from_secs(60);

    /// How long a sit the grid does not answer is left before the viewer is
    /// read: long enough for an answer to have come had there been one.
    const UNANSWERED: Duration = Duration::from_secs(3);

    /// The box the test sits on.
    const SEAT: &str = "Seat";

    /// Its region-local id, clear of the stock scene's.
    const SEAT_LOCAL_ID: u32 = 0x5EA7;

    /// Where it stands: beside the stock box, in view of an avatar at the
    /// region's centre.
    const SEAT_AT: Vector = Vector {
        x: 132.0,
        y: 124.0,
        z: 25.5,
    };

    /// The object pie's slice that stands a seated avatar up.
    const STAND_UP: &str = "pie-object-stand-up";

    /// The notification Second Life's refusal of a sit raises.
    const REFUSAL: &str = "SitFailNotSameRegion";

    /// How far from where a grid puts a standing avatar the viewer may report
    /// it, in metres.
    const PLACED_WITHIN: f32 = 0.1;

    /// The seat's full id.
    fn seat_key() -> ObjectKey {
        ObjectKey::from(Uuid::from_u128(0x5EA7_0B1E))
    }

    /// Put a box named [`SEAT`] on the grid and show it to the viewer `label`.
    async fn rez_seat(stage: &Stage, label: &str) -> Result<(), BodyError> {
        let agent = stage.agent(label).await?;
        let now = agent.now();
        let mut seat = sl_fake_grid::world::box_prim(
            RegionLocalObjectId(SEAT_LOCAL_ID),
            seat_key(),
            AgentKey::from(Uuid::from_u128(0x5EA7_0A11)),
            SEAT_AT,
            Vector {
                x: 1.0,
                y: 1.0,
                z: 1.0,
            },
        );
        let mut properties = sl_fake_grid::world::default_object_properties(&seat);
        properties.name = SEAT.to_owned();
        seat.properties = Some(properties);
        agent
            .with_world(|world, sim| {
                world.objects.push(seat.clone());
                sl_fake_grid::world::send_objects(sim, &[seat], now)
            })
            .await
            .map_err(|error| format!("showing the seat: {error}"))?;
        Ok(())
    }

    /// Where `flavour` puts an avatar that stands up from [`SEAT`], a box
    /// with no sit target: in front of where the grid's plain seat put it,
    /// which on Second Life faces back out over its edge.
    fn stands_at(flavour: ImitatedGrid) -> [f32; 3] {
        let policy = flavour.sit_policy();
        let plain = policy.plain_seat;
        let forward = if plain.faces_outwards {
            -policy.stand_forward_m
        } else {
            policy.stand_forward_m
        };
        [
            SEAT_AT.x + plain.off_centre_m + forward,
            SEAT_AT.y,
            SEAT_AT.z + plain.above_m + policy.stand_up_m,
        ]
    }

    /// Where an avatar stood up from [`SEAT`] by `flavour` comes to rest: on
    /// the stock ground beneath [`stands_at`]. Both grids put a standing
    /// avatar in the air beside the box and drop it from there
    /// (`book/src/gridspec/movement.md` § The ground, standing up and
    /// teleporting), so the stand point itself lasts only as long as the fall
    /// takes, about a third of a second: a viewer read later than that is
    /// rightly showing the ground.
    fn comes_down_at(flavour: ImitatedGrid) -> [f32; 3] {
        let [x, y, _] = stands_at(flavour);
        [
            x,
            y,
            TerrainFixture::default().height_at(x, y) + AVATAR_CENTRE_ABOVE_GROUND_M,
        ]
    }

    /// Whether `at` lies on the drop from where `flavour` stands an avatar up
    /// to where it comes down, within [`PLACED_WITHIN`].
    fn on_the_drop(at: [f32; 3], flavour: ImitatedGrid) -> bool {
        let [x, y, top] = stands_at(flavour);
        let [_, _, bottom] = comes_down_at(flavour);
        let [at_x, at_y, at_z] = at;
        (at_x - x).abs() <= PLACED_WITHIN
            && (at_y - y).abs() <= PLACED_WITHIN
            && ((bottom - PLACED_WITHIN)..=(top + PLACED_WITHIN)).contains(&at_z)
    }

    /// The largest difference between two positions along any axis.
    fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
        a.into_iter()
            .zip(b)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max)
    }

    /// **Sitting and standing on each flavour**: the pie's *Sit Here* seats
    /// the avatar, its *Stand Up* puts it where that grid puts a standing
    /// avatar and lets it drop to the ground from there, and a sit on an
    /// object the grid no longer has is refused aloud on Second Life and met
    /// with silence on OpenSim.
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn the_avatar_sits_stands_and_is_refused_as_each_grid_does(
        flavour: ImitatedGrid,
    ) -> Result<(), TestError> {
        let name = &sl_e2e::flavoured("sit", flavour);
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .configure_grid(move |grid| grid.imitates(flavour))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                rez_seat(stage, "Alpha").await?;
                let seat = alpha.world().object_named(SEAT).timeout(WAIT);

                let _sat = seat.sit().await?;
                let _seated = alpha
                    .expect_state(Probe::Agent)
                    .at("/seated_on")
                    .timeout(WAIT)
                    .to_equal(json!(seat_key().uuid().to_string()))
                    .await?;
                assert_eq!(
                    stage
                        .agent("Alpha")
                        .await?
                        .with_sim(|sim| sim.seated_on())
                        .await,
                    Some(seat_key()),
                    "the grid has the avatar on the seat"
                );

                let _pie = seat.open_pie().await?;
                let _stood = alpha
                    .pie_slice(Locator::default().name_key(STAND_UP))
                    .await?;
                let _standing = alpha
                    .expect_state(Probe::Agent)
                    .at("/seated_on")
                    .timeout(WAIT)
                    .to_be_absent()
                    .await?;
                // The viewer may still report the seated offset until the
                // grid's stand arrives; from then on every position it
                // reports is on the drop to the ground, wherever a slow
                // viewer happens to be read along it.
                let expected = comes_down_at(flavour);
                let started = std::time::Instant::now();
                let mut placed = alpha.agent().await?.position;
                let mut freed = false;
                while placed.is_none_or(|at| apart(at, expected) > PLACED_WITHIN)
                    && started.elapsed() < WAIT
                {
                    if let Some(at) = placed {
                        if on_the_drop(at, flavour) {
                            freed = true;
                        } else {
                            assert!(
                                !freed,
                                "{flavour:?} drops a stood avatar from {:?} to {expected:?}; \
                                     the viewer had it at {at:?} on the way",
                                stands_at(flavour)
                            );
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    placed = alpha.agent().await?.position;
                }
                let placed = placed.ok_or("the viewer reports no position")?;
                assert!(
                    apart(placed, expected) <= PLACED_WITHIN,
                    "{flavour:?} stands an avatar at {:?} and drops it to {expected:?}; the \
                         viewer has it at {placed:?}",
                    stands_at(flavour)
                );

                // The grid drops the seat and tells nobody, so the viewer
                // asks to sit on an object the region does not have.
                stage
                    .agent("Alpha")
                    .await?
                    .with_world(|world, _sim| {
                        world.objects.retain(|object| object.full_id != seat_key());
                    })
                    .await;
                let _asked = seat.sit().await?;
                match flavour {
                    ImitatedGrid::SecondLife => {
                        let _refused = alpha
                            .expect_notification()
                            .timeout(WAIT)
                            .to_show(REFUSAL)
                            .await?;
                    }
                    ImitatedGrid::OpenSim => {
                        tokio::time::sleep(UNANSWERED).await;
                        let raised = alpha.notifications().await?;
                        assert!(
                            raised
                                .iter()
                                .all(|notification| notification.template != REFUSAL),
                            "OpenSim refuses nothing: {raised:?}"
                        );
                    }
                }
                assert_eq!(
                    alpha.agent().await?.seated_on,
                    None,
                    "a sit on nothing seats nobody"
                );
                Ok(())
            })?;
        Ok(())
    }

    /// Where the ride starts on the local OpenSim: twelve metres from the
    /// eastern border `Default Region` shares with `East Region`, where
    /// `seated-crossing` rides from.
    const OPENSIM_RIDE_FROM: (&str, [u16; 3]) = ("Default Region", [244, 128, 25]);

    /// Where the ride starts on aditi: the sandbox parcel in Morris that
    /// `seated-crossing` rides from, fourteen metres from its western border
    /// (rather than the case's ten, so that no spot the rez tries lies over
    /// it). Which of its borders the vehicle takes depends on which
    /// neighbours the region has today; the script picks the nearest it has.
    const ADITI_RIDE_FROM: (&str, [u16; 3]) = ("Morris", [14, 100, 35]);

    /// Where on a live grid `stage`'s avatar may rez beside a border, a map
    /// teleport away: [`ADITI_RIDE_FROM`] or [`OPENSIM_RIDE_FROM`], moved
    /// [`PROCESS_SPOT_NORTH_M`] north on the process backend. The friendship
    /// stage's contested prim and the prim-floor stage's ramp are built there
    /// on aditi too, where a login lands wherever the last stage left the
    /// avatar.
    pub(crate) fn build_spot(stage: &Stage) -> (&'static str, [u16; 3]) {
        let (region, [x, y, z]) = if stage.on_grid() == Grid::Aditi {
            ADITI_RIDE_FROM
        } else {
            OPENSIM_RIDE_FROM
        };
        let y = if stage.backend() == Backend::Process {
            y.saturating_add(PROCESS_SPOT_NORTH_M)
        } else {
            y
        };
        (region, [x, y, z])
    }

    /// How far north of the other backend's spot the process backend's
    /// ride starts, in metres. The two backends run at once on their own
    /// avatars, and at one spot the second rez lands on the first's cube and
    /// selects it.
    const PROCESS_SPOT_NORTH_M: u16 = 16;

    /// How far from the spot asked for a teleport may land, horizontally, in
    /// metres.
    const LANDED_WITHIN: f32 = 4.0;

    /// How long a teleport is given to arrive.
    const TELEPORTED_WITHIN: Duration = Duration::from_secs(120);

    /// The vehicle's name (with the run's stamp on a live grid).
    const VEHICLE: &str = "Ridden Over";

    /// The vehicle's script, one line, as the editor is typed into key by
    /// key: an `Enter` with the completion list open accepts the completion.
    ///
    /// It gives the cube a sit target a metre above it and asks its rider for
    /// the two permissions a sit grants without a dialog, taking two controls
    /// once granted. Then it waits five seconds (ten ticks) and steps the
    /// cube 1.9 m every half second with `llSetPos` towards the nearest
    /// border that has a region behind it (`llEdgeOfWorld`), two steps past
    /// it: still moving in the region entered, but short of what stands
    /// beyond the border (five steps carried it into a pavilion in Ahern,
    /// and against a building there, where the stand-up and the delete
    /// could not click it). If that leaves it in the region it started in, it is made physical
    /// and weightless and pushed with `llSetVelocity` instead, as
    /// `seated-crossing` does; aditi has carried it each way. Everything it
    /// says to its owner starts `SC|`, then what happened, its region and
    /// position.
    const VEHICLE_SCRIPT: &str = "float STEP = 1.9; vector dir; integer steps; \
        integer hold = 10; integer pushing; integer started; string from; key rider; \
        say(string what) { llOwnerSay(\"SC|\" + what + \"|\" + llGetRegionName() + \"|\" + \
        (string)llGetPos()); } \
        integer ahead() { vector p = llGetPos(); list ways = [256.0 - p.x, <1.0, 0.0, 0.0>, \
        p.x, <-1.0, 0.0, 0.0>, 256.0 - p.y, <0.0, 1.0, 0.0>, p.y, <0.0, -1.0, 0.0>]; \
        float best = 1000.0; integer i; for (i = 0; i < 8; i += 2) { \
        float far = llList2Float(ways, i); vector way = llList2Vector(ways, i + 1); \
        if (far < best && !llEdgeOfWorld(p, way)) { best = far; dir = way; } } \
        if (best > 999.0) return 0; return (integer)(best / STEP) + 2; } \
        default { state_entry() { llSitTarget(<0.0, 0.0, 1.0>, ZERO_ROTATION); say(\"ready\"); } \
        changed(integer change) { if (change & CHANGED_LINK) { key sitter = llAvatarOnSitTarget(); \
        if (sitter != NULL_KEY && sitter != rider) { rider = sitter; \
        llRequestPermissions(sitter, PERMISSION_TAKE_CONTROLS | PERMISSION_TRIGGER_ANIMATION); } } \
        if (change & CHANGED_REGION) say(\"region \" + (string)llGetPermissions()); } \
        run_time_permissions(integer granted) { say(\"granted \" + (string)granted); \
        if (granted & PERMISSION_TAKE_CONTROLS) llTakeControls(CONTROL_FWD | CONTROL_BACK, TRUE, TRUE); \
        if (started) return; started = TRUE; from = llGetRegionName(); steps = ahead(); \
        if (steps == 0) { say(\"nowhere\"); return; } \
        say(\"go \" + (string)dir + \" \" + (string)steps); llSetTimerEvent(0.5); } \
        timer() { if (hold > 0) { hold = hold - 1; return; } \
        if (steps > 0) { steps = steps - 1; if (pushing) llSetVelocity(dir * STEP * 2.0, FALSE); \
        else llSetPos(llGetPos() + dir * STEP); return; } \
        if (!pushing && llGetRegionName() == from) { pushing = TRUE; steps = ahead(); \
        llSetPos(llGetPos() + <0.0, 0.0, 1.0>); llSetBuoyancy(1.0); llSetStatus(STATUS_PHYSICS, TRUE); \
        say(\"push \" + (string)steps); return; } \
        llSetTimerEvent(0.0); if (pushing) { llSetVelocity(ZERO_VECTOR, FALSE); \
        llSetStatus(STATUS_PHYSICS, FALSE); } say(\"done \" + (string)llGetPermissions()); } }";

    /// What every line the vehicle's script says starts with.
    const SAID: &str = "SC|";

    /// How long the script is given to compile once saved.
    const COMPILED_WITHIN: Duration = Duration::from_secs(120);

    /// How long the ride is given to cross: two rides of up to 160 m at
    /// 3.8 m/s, the five seconds' hold, and room for a slow region.
    const CROSSED_WITHIN: Duration = Duration::from_secs(180);

    /// How long the ride is watched once the avatar is in the region
    /// entered: past the two steps the vehicle goes on, and the grid's
    /// re-sends of the riders.
    const WATCHED_AFTER: Duration = Duration::from_secs(10);

    /// How far the avatar may be drawn from where it sat on the vehicle, in
    /// metres, relative to the vehicle: a step moves both in one frame, so
    /// anything near this is the seat lost, not a lag.
    const KEPT_WITHIN: f32 = 0.5;

    /// How far around the own avatar the vehicle is looked for, in metres.
    const AROUND_M: f32 = 6.0;

    /// The dialog a script's request for permissions raises.
    const QUESTION: &str = "ScriptQuestion";

    /// The straight-line distance between two points.
    fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
        let [ax, ay, az] = a;
        let [bx, by, bz] = b;
        ((ax - bx).powi(2) + (ay - by).powi(2) + (az - bz).powi(2)).sqrt()
    }

    /// `a` less `b`.
    fn less(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        let [ax, ay, az] = a;
        let [bx, by, bz] = b;
        [ax - bx, ay - by, az - bz]
    }

    /// The name of the region `alpha` stands in, if it knows it.
    async fn region_of(alpha: &Viewer) -> Result<Option<String>, BodyError> {
        Ok(alpha.agent().await?.region.and_then(|region| region.name))
    }

    /// Teleport `alpha` by the world map to `at` in `region`, and wait until
    /// it stands within [`LANDED_WITHIN`] of it.
    pub(crate) async fn teleport_to(
        alpha: &Viewer,
        (region, at): (&str, [u16; 3]),
    ) -> Result<(), BodyError> {
        handover::ask_teleport_to(alpha, region, at).await?;
        let [x, y, _z] = at.map(f32::from);
        let started = tokio::time::Instant::now();
        loop {
            let agent = alpha.agent().await?;
            let here = agent
                .region
                .as_ref()
                .and_then(|region| region.name.as_deref());
            if here == Some(region)
                && let Some([px, py, _pz]) = agent.position
                && (px - x).hypot(py - y) <= LANDED_WITHIN
            {
                break;
            }
            if started.elapsed() >= TELEPORTED_WITHIN {
                return Err(format!(
                    "the teleport to {region} {at:?} has not landed there: {agent:?}"
                )
                .into());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let _closed = alpha
            .menu_path(&["menu-bar-world", "menu-bar-world-map"])
            .await?;
        objects::arrived(alpha).await
    }

    /// Everything the vehicle's script has said to its owner so far.
    async fn script_said(alpha: &Viewer) -> Result<Vec<String>, BodyError> {
        Ok(alpha
            .conversations()
            .await?
            .into_iter()
            .flat_map(|conversation| conversation.lines)
            .filter(|line| line.text.contains(SAID))
            .map(|line| line.text)
            .collect())
    }

    /// One look at the ride: the own avatar and the vehicle as `alpha` drew
    /// them in one frame, and what it says the avatar is seated on.
    #[derive(Debug)]
    struct Look {
        /// When it was taken, from the start of the ride.
        at: Duration,
        /// The region the agent was in.
        region: Option<String>,
        /// What the viewer had the avatar seated on.
        seated_on: Option<Uuid>,
        /// Where the own avatar was drawn.
        avatar: Option<[f32; 3]>,
        /// The region-local id of the seat the drawn scene has the own avatar
        /// on: the session saying it is seated is not the scene placing it so.
        drawn_seat: Option<u32>,
        /// Where each copy of the vehicle was drawn.
        vehicle: Vec<[f32; 3]>,
    }

    impl Look {
        /// The avatar's offset from the vehicle copy nearest it.
        fn offset(&self) -> Option<[f32; 3]> {
            let avatar = self.avatar?;
            self.vehicle
                .iter()
                .min_by(|a, b| distance(avatar, **a).total_cmp(&distance(avatar, **b)))
                .map(|vehicle| less(avatar, *vehicle))
        }
    }

    /// Take a [`Look`] at the ride of `alpha`'s avatar on `vehicle`.
    async fn look(alpha: &Viewer, vehicle: Uuid, at: Duration) -> Result<Look, BodyError> {
        let agent = alpha.agent().await?;
        let around: Vec<WorldNode> = alpha
            .world()
            .locator(WorldLocator::default().near(Anchor::OwnAvatar, Some(AROUND_M)))
            .nodes()
            .await?;
        let me = around
            .iter()
            .find(|node| node.kind == WorldKind::Avatar && node.own);
        Ok(Look {
            at,
            region: agent.region.and_then(|region| region.name),
            seated_on: agent.seated_on,
            avatar: me.and_then(|node| node.position),
            drawn_seat: me.and_then(|node| node.sitting_on),
            vehicle: around
                .iter()
                .filter(|node| node.full_id == vehicle)
                .filter_map(|node| node.position)
                .collect(),
        })
    }

    /// Ride the vehicle `vehicle`, on which `alpha`'s avatar sits, over the
    /// border its script heads for, looking at it all the while; returns
    /// the looks, from the first with the avatar drawn on the vehicle to
    /// [`WATCHED_AFTER`] after the region changed.
    async fn ride(alpha: &Viewer, vehicle: Uuid, from: &str) -> Result<Vec<Look>, BodyError> {
        let started = tokio::time::Instant::now();
        let mut looks = Vec::new();
        let mut crossed: Option<tokio::time::Instant> = None;
        loop {
            let seen = look(alpha, vehicle, started.elapsed()).await?;
            if crossed.is_none() && seen.region.as_deref().is_some_and(|region| region != from) {
                tracing::info!(?seen, "the ride crossed");
                crossed = Some(tokio::time::Instant::now());
            }
            looks.push(seen);
            if crossed.is_some_and(|crossed| crossed.elapsed() >= WATCHED_AFTER) {
                return Ok(looks);
            }
            if started.elapsed() >= CROSSED_WITHIN {
                return Err(format!(
                    "the vehicle did not carry the avatar out of {from} within \
                     {CROSSED_WITHIN:?}; its script said {:?}; the last look: {:?}",
                    script_said(alpha).await?,
                    looks.last()
                )
                .into());
            }
        }
    }

    /// What was wrong with a ride, look by look, against the avatar's offset
    /// from its vehicle `seated` as it sat down: the viewer had it on
    /// another seat or none, its scene placed it on no seat, it drew no avatar
    /// or no vehicle, or it drew the avatar off its seat.
    fn faults(looks: &[Look], vehicle: Uuid, seated: [f32; 3]) -> Vec<String> {
        looks
            .iter()
            .filter_map(|seen| {
                let at = seen.at;
                if seen.seated_on != Some(vehicle) {
                    return Some(format!("{at:?} in: not seated on the vehicle: {seen:?}"));
                }
                if seen.drawn_seat.is_none() {
                    return Some(format!(
                        "{at:?} in: the scene has the avatar on no seat: {seen:?}"
                    ));
                }
                let Some(offset) = seen.offset() else {
                    return Some(format!(
                        "{at:?} in: the avatar or the vehicle is not drawn: {seen:?}"
                    ));
                };
                let off = distance(offset, seated);
                (off > KEPT_WITHIN)
                    .then(|| format!("{at:?} in: the avatar drawn {off} m off its seat: {seen:?}"))
            })
            .collect()
    }

    /// **A seated crossing, live** ([[viewer-seated-region-crossing]]): the
    /// avatar sits on a scripted cube that carries it over a region border
    /// (`SL_E2E_GRID=opensim|aditi`; the fake grid runs no scripts, and its
    /// hand-over is held by `a_rider_stays_on_its_vehicle_across_a_border`).
    /// The avatar teleports to a spot by a border it may build at, rezzes the
    /// cube there, writes the vehicle's script into it and sits on it; the
    /// script takes the sit-implied permissions and rides over the nearest
    /// border with a region behind it. From the sit until ten seconds into
    /// the region entered, every look at the viewer has the avatar seated on
    /// the vehicle and drawn where it sat on it, through the hand-over that
    /// gives the vehicle and the avatar new region-local ids; and no dialog
    /// asks for permissions again. The avatar stands up and the cube is
    /// deleted, also when the ride failed.
    #[sl_e2e::stage_test]
    fn a_seated_avatar_rides_its_vehicle_over_a_border() -> Result<(), TestError> {
        StageBuilder::new("seated_crossing")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::LiveGrid(
                "a script that carries its rider over a border (the fake grid runs none)",
            ))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                objects::arrived(alpha).await?;
                teleport_to(alpha, build_spot(stage)).await?;
                let (build, _spot) = objects::rez_a_prim(stage, alpha).await?;
                let vehicle = objects::the_selected_prim(alpha).await?;
                let _name = objects::name_it(stage, alpha, &build, VEHICLE).await?;
                objects::write_a_script(alpha, &build, VEHICLE_SCRIPT).await?;
                let editor = objects::the_new_script_editor(alpha);
                let saved = editor.get(Locator::role(Role::Text).name_key("script-status-saved"));
                let _compiled = alpha
                    .expect(&saved)
                    .timeout(COMPILED_WITHIN)
                    .to_be_visible()
                    .await?;
                let _closed = editor.button_key("floater-chrome-close").click().await?;
                let _gone = alpha.expect(&editor).timeout(WAIT).to_be_hidden().await?;
                alpha.press("Escape").await?;
                alpha.press("Escape").await?;
                alpha.press("Ctrl+B").await?;
                let _hidden = alpha.expect(&build).timeout(WAIT).to_be_hidden().await?;

                let seat = alpha
                    .world()
                    .locator(WorldLocator::full_id(vehicle))
                    .timeout(WAIT);
                let rode: Result<(), BodyError> = async {
                    let from = region_of(alpha)
                        .await?
                        .ok_or("the viewer names no region to ride from")?;
                    let _sat = seat.sit().await?;
                    let _seated = alpha
                        .expect_state(Probe::Agent)
                        .at("/seated_on")
                        .timeout(WAIT)
                        .to_equal(json!(vehicle.to_string()))
                        .await?;
                    // On the seat, not on the walk to it: the script holds
                    // the vehicle still for five seconds after the sit.
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    let sat = look(alpha, vehicle, Duration::ZERO).await?;
                    let seated = sat
                        .offset()
                        .ok_or_else(|| format!("the seated avatar is not drawn: {sat:?}"))?;
                    let looks = ride(alpha, vehicle, &from).await?;
                    let said = script_said(alpha).await?;
                    let faults = faults(&looks, vehicle, seated);
                    tracing::info!(
                        looks = looks.len(),
                        faults = faults.len(),
                        ?said,
                        "the ride is over"
                    );
                    assert!(
                        faults.is_empty(),
                        "{} of {} looks at the ride out of {from} were wrong (the script \
                         said {said:?}): {:#?}",
                        faults.len(),
                        looks.len(),
                        faults
                    );
                    let asked: Vec<_> = alpha
                        .notifications()
                        .await?
                        .into_iter()
                        .filter(|notification| notification.template == QUESTION)
                        .collect();
                    assert!(
                        asked.is_empty(),
                        "the crossing asked for permissions again: {asked:?}"
                    );
                    Ok(())
                }
                .await;

                // Stood up and the vehicle deleted, however the ride went, so
                // that nothing is left standing for the next run.
                if alpha.agent().await?.seated_on.is_some() {
                    let _pie = seat.open_pie().await?;
                    let _stood = alpha
                        .pie_slice(Locator::default().name_key(STAND_UP))
                        .await?;
                    let _standing = alpha
                        .expect_state(Probe::Agent)
                        .at("/seated_on")
                        .timeout(WAIT)
                        .to_be_absent()
                        .await?;
                }
                objects::pie(alpha, &seat, &objects::DELETE).await?;
                let _deleted = alpha
                    .expect_world(&seat)
                    .timeout(WAIT)
                    .to_be_detached()
                    .await?;
                rode
            })?;
        Ok(())
    }
}
