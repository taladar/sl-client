//! End-to-end tests for the objects a viewer ends up with out of what a grid
//! streams at it, on the fake grid and on a live one, through the automation
//! driver alone ([[gridspec-object-update-stream]]).
//!
//! The two live grids tell a viewer about a region's objects in different
//! messages and different amounts — compressed updates, cache probes or
//! neither depending on what the viewer's handshake reply said, everything
//! or what is in range — and the fake grid as the grid it imitates. Whichever
//! it is,
//! the viewer's world has to hold objects once the arrival is over, and go
//! on holding them; it has to have been sent its own appearance; and where
//! the grid takes objects away for being out of range, as Second Life does
//! by naming a linkset's root alone, they have to go whole and come back
//! whole.
//!
//! And what a viewer shows of an object's *record* — its name, its owner, its
//! permissions — it has from the answer to a select
//! ([[gridspec-object-properties]]). Both grids answer one; Second Life
//! answers a rename as well and OpenSim does not; neither answers a select of
//! something the region does not hold. The Build window has to fill from the
//! answer, keep a name it wrote whether or not the grid said so, and leave
//! the record's fields shut over an answer that never comes.
//!
//! And an object comes and goes by the resident's own hand
//! ([[gridspec-object-rez-derez]]): taken into the inventory, dragged out of
//! it again, deleted. Both grids announce the item a take makes with the
//! legacy message, but say the object is gone differently — Second Life in
//! one kill naming every prim, OpenSim in two naming the root — and stamp
//! the item with different permission masks. Whichever it is, the object has
//! to leave the viewer's world, its item has to show in the inventory window
//! under the object's name, and a rez of that item has to put an object of
//! that name back.
//!
//! And a grid does not take every edit as it was sent
//! ([[gridspec-object-edit]]): a prim's side is kept within limits that are
//! Second Life's or OpenSim's, a move under the ground or off the region's
//! edge is refused by one and not the other, and an object sent out of the
//! world comes back to its owner's inventory on Second Life. The viewer
//! shows a move and a resize the moment they are typed, so what it shows
//! afterwards has to be what the grid kept and not what was typed.
//!
//! And a link is the grid's to refuse ([[gridspec-object-link-delink]]):
//! Second Life links nothing of a selection whose prims stand more than
//! 64 m apart and says so in an alert no viewer has a template for; OpenSim
//! links at any distance. The viewer has to show the one as the grid worded
//! it and leave the prims free, and draw the other as one linkset.
//!
//! And a prim's contents are the grid's to list ([[gridspec-task-inventory]]):
//! over a capability on Second Life and over UDP on OpenSim, under names the
//! grid chooses — a second script is `New Script 1` on both — and with
//! nothing at all said of a write the grid does not take. The Content tab
//! has to show a new script under the grid's name for it, lose a row the
//! grid removed, and stop saying a change is on its way when no listing ever
//! comes back.
//!
//! And a script that faults says so on `DEBUG_CHANNEL`
//! ([[gridspec-lsl-runtime-errors]]), in each grid's own words: on a live
//! grid, a script saved from the editor that divides by zero has to open the
//! Script Errors window on them.
//!
//! And a prim is made a reflection probe from the Build window
//! ([[viewer-build-probe-animesh-controls]], [[viewer-realtime-mirrors]]): the
//! grid has to come to hold the phantom, transparent box probe the viewer
//! asked for, and a probe made a mirror has to be re-rendered by the viewer
//! frame after frame — on Second Life round a polished pane that shows the
//! avatar standing before it.

#[cfg(test)]
pub(crate) mod test {
    use core::time::Duration;

    use pretty_assertions::assert_eq;
    use serde_json::json;
    use sl_automation_proto::{
        Anchor, Locator, LogStream, NodeValue, ObjectBehaviour, Probe, Role, WorldKind,
        WorldLocator, WorldNode,
    };
    use sl_e2e::{BodyError, Grid, Need, Stage, StageBuilder};
    use sl_fake_grid::{ImitatedGrid, RegionConfig};
    use sl_proto::{RegionCoordinates, RegionLocalObjectId, ServerEvent};
    use sl_viewer_driver::UiLocator;
    use sl_viewer_driver::Viewer;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long something the grid has to answer may take.
    const WAIT: Duration = Duration::from_secs(60);

    /// How long the objects may take to stop coming or going. Second Life
    /// streamed a region of a thousand for six seconds, and its neighbours'
    /// for longer.
    const SETTLE: Duration = Duration::from_secs(120);

    /// How far apart the world is counted while it settles.
    const COUNT_EVERY: Duration = Duration::from_secs(3);

    /// How far apart the world is counted while it settles on the fake grid,
    /// which sends what it sends at once, over the loopback.
    const FAKE_COUNT_EVERY: Duration = Duration::from_millis(500);

    /// How many counts in a row have to agree for the world to have settled:
    /// nine seconds without a change on a live grid, a second and a half on
    /// the fake one.
    const STEADY_COUNTS: usize = 4;

    /// How far apart the world is counted on whichever grid `stage` is on.
    fn count_every(stage: &Stage) -> Duration {
        if stage.on_grid() == Grid::Fake {
            FAKE_COUNT_EVERY
        } else {
            COUNT_EVERY
        }
    }

    /// How long the viewer's own avatar may take to be given its baked
    /// appearance. Where the viewer bakes, that is a bake and an upload.
    const BAKED: Duration = Duration::from_secs(120);

    /// The edge of a region, metres: a position is told in the agent's
    /// region's frame, so a neighbour's object reads outside `0..256`.
    const REGION_EDGE: f32 = 256.0;

    /// The viewer's draw distance setting, in metres.
    const DRAW_DISTANCE: &str = "RenderFarClip";

    /// The draw distance the range test starts from and returns to.
    const FAR_M: f64 = 256.0;

    /// The draw distance it takes the viewer down to.
    const NEAR_M: f64 = 32.0;

    /// How long after a change of draw distance a live grid's world is left
    /// alone before it is counted. Second Life's first kills came 0.4 s after the
    /// change and its first objects back 0.4 s after the next.
    const CHANGE: Duration = Duration::from_secs(6);

    /// Wait until `alpha` stands in a region: the region is known, and so are
    /// where the avatar stands and where the camera looks from. The region
    /// comes with the handshake and the position with the avatar's own
    /// object a moment later, and a viewer quick to the next step — a rez
    /// beside the avatar — found the one without the other.
    pub(crate) async fn arrived(alpha: &Viewer) -> Result<(), BodyError> {
        for pointer in ["/region", "/position", "/camera_eye"] {
            let _known = alpha
                .expect_state(Probe::Agent)
                .at(pointer)
                .timeout(WAIT)
                .to_be_present()
                .await?;
        }
        Ok(())
    }

    /// Whether `node` is in the agent's own region. A neighbour's objects
    /// come and go with the neighbour, which a draw distance also decides.
    fn in_own_region(node: &WorldNode) -> bool {
        node.position.is_some_and(|[east, north, _up]| {
            (0.0..REGION_EDGE).contains(&east) && (0.0..REGION_EDGE).contains(&north)
        })
    }

    /// The objects of the agent's own region in `alpha`'s world once their
    /// number has held for [`STEADY_COUNTS`] counts — more than none of them.
    async fn settled_objects(stage: &Stage, alpha: &Viewer) -> Result<Vec<WorldNode>, BodyError> {
        let objects = alpha.world().locator(WorldLocator::kind(WorldKind::Object));
        let every = count_every(stage);
        let mut counts: Vec<usize> = Vec::new();
        let settled = tokio::time::timeout(SETTLE, async {
            loop {
                let mut nodes = objects.nodes().await?;
                nodes.retain(in_own_region);
                counts.push(nodes.len());
                let steady = counts.len() >= STEADY_COUNTS
                    && counts
                        .iter()
                        .rev()
                        .take(STEADY_COUNTS)
                        .all(|count| Some(count) == counts.last() && *count > 0);
                if steady {
                    return Ok::<Vec<WorldNode>, BodyError>(nodes);
                }
                tokio::time::sleep(every).await;
            }
        })
        .await;
        match settled {
            Ok(result) => result,
            Err(_elapsed) => Err(format!(
                "the viewer's world never settled on a number of objects above none: it counted \
                 {counts:?}"
            )
            .into()),
        }
    }

    /// How many of `objects` hang off something the viewer's world does not
    /// hold: a child prim whose root is gone.
    async fn rootless(alpha: &Viewer, objects: &[WorldNode]) -> Result<usize, BodyError> {
        let everything = alpha
            .world()
            .locator(WorldLocator::default())
            .nodes()
            .await?;
        let held: std::collections::BTreeSet<u32> =
            everything.iter().filter_map(|node| node.local_id).collect();
        Ok(objects
            .iter()
            .filter(|node| node.parent.is_some_and(|parent| !held.contains(&parent)))
            .count())
    }

    /// The viewer's world holds objects once the arrival is over, and the
    /// viewer was sent an appearance of its own avatar: it tells every grid
    /// it understands one, and Second Life sends none to a viewer that does
    /// not say so.
    async fn the_world_holds_objects(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        arrived(alpha).await?;
        let _objects = settled_objects(stage, alpha).await?;
        // The avatar's node holds the bakes its latest appearance named: none
        // until an appearance about it has come that names some. OpenSim's
        // names none for an avatar nobody has baked yet; there the viewer
        // bakes and says what it published.
        let me = alpha.world().me();
        let baked = tokio::time::timeout(BAKED, async {
            loop {
                // Where the grid bakes, the appearance it sends names the
                // bakes; where the viewer does, what it published does.
                if !me.node().await?.bakes.is_empty()
                    || !alpha.agent().await?.published_bakes.is_empty()
                {
                    return Ok::<(), BodyError>(());
                }
                tokio::time::sleep(count_every(stage)).await;
            }
        })
        .await;
        match baked {
            Ok(result) => result,
            Err(_elapsed) => {
                let log = alpha.read_log(0, &[LogStream::Event]).await?;
                let appearances = log
                    .entries
                    .iter()
                    .filter(|entry| entry.kind == "AvatarAppearance")
                    .count();
                Err(format!(
                    "the viewer's own avatar was given no baked appearance in {BAKED:?}; the \
                     session saw {appearances} AvatarAppearance messages in all"
                )
                .into())
            }
        }
    }

    /// Wait until the grid has heard the viewer's draw distance of `far_m`
    /// metres and acted on it. The fake grid says what it last heard, and has
    /// sent its kills and updates for the change by the time it says so; a
    /// live grid says nothing, so it is given [`CHANGE`].
    async fn grid_heard(stage: &Stage, far_m: f64) -> Result<(), BodyError> {
        if stage.on_grid() != Grid::Fake {
            tokio::time::sleep(CHANGE).await;
            return Ok(());
        }
        let agent = stage.agent("Alpha").await?;
        let heard = tokio::time::timeout(WAIT, async {
            loop {
                if let Some(far) = agent.draw_distance().await
                    && (f64::from(far) - far_m).abs() < 0.5
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        if heard.is_err() {
            let far = agent.draw_distance().await;
            return Err(format!(
                "the grid never heard a draw distance of {far_m} m; it last heard {far:?}"
            )
            .into());
        }
        Ok(())
    }

    /// [`range_held`] on whichever grid this is: Second Life culls and OpenSim
    /// does not. The fake grid's stock scene has nothing beyond 32 m of the
    /// start, so there only the linksets are held, not the count; each fake
    /// flavour's count is held on the catalogue by
    /// [`each_fake_flavour_keeps_to_its_range`].
    async fn range_takes_linksets_whole(stage: &Stage) -> Result<(), BodyError> {
        let culls = match stage.on_grid() {
            Grid::Aditi => Some(true),
            Grid::OpenSim => Some(false),
            Grid::Fake => None,
        };
        range_held(stage, culls).await
    }

    /// [`range_held`] on a fake grid imitating Second Life: it culls.
    async fn range_culled(stage: &Stage) -> Result<(), BodyError> {
        range_held(stage, Some(true)).await
    }

    /// [`range_held`] on a fake grid imitating OpenSim: it does not cull.
    async fn range_kept(stage: &Stage) -> Result<(), BodyError> {
        range_held(stage, Some(false)).await
    }

    /// Take the draw distance down and bring it back, through the viewer's
    /// own setting, and hold the world to what the grid does about it:
    /// whether objects leave at 32 m (`culls`, [`None`] where that is not
    /// held), and on every grid that none is left hanging off a root that
    /// went and what went comes back.
    async fn range_held(stage: &Stage, culls: Option<bool>) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        arrived(alpha).await?;
        // The viewer may have arrived at another distance than this: the
        // grid has to have acted on the change before the count.
        let _far = alpha.set_setting(DRAW_DISTANCE, json!(FAR_M)).await?;
        grid_heard(stage, FAR_M).await?;
        let before = settled_objects(stage, alpha).await?;

        let set = alpha.set_setting(DRAW_DISTANCE, json!(NEAR_M)).await?;
        if set != json!(NEAR_M) {
            return Err(
                format!("the draw distance reads {set} after it was set to {NEAR_M}").into(),
            );
        }
        grid_heard(stage, NEAR_M).await?;
        let near = settled_objects(stage, alpha).await?;
        let adrift = rootless(alpha, &near).await?;
        if adrift > 0 {
            return Err(format!(
                "{adrift} of the {} objects left at {NEAR_M} m hang off a root the viewer no \
                 longer holds",
                near.len()
            )
            .into());
        }
        // Second Life takes away what is out of range; OpenSim sends a
        // region's objects whatever the draw distance.
        if culls == Some(true) && near.len() >= before.len() {
            return Err(format!(
                "the viewer held {} objects at {FAR_M} m and {} at {NEAR_M} m: nothing left",
                before.len(),
                near.len()
            )
            .into());
        }
        if culls == Some(false) && near.len() != before.len() {
            return Err(format!(
                "the viewer held {} objects at {FAR_M} m and {} at {NEAR_M} m on a grid that \
                 does not cull",
                before.len(),
                near.len()
            )
            .into());
        }

        let _far = alpha.set_setting(DRAW_DISTANCE, json!(FAR_M)).await?;
        grid_heard(stage, FAR_M).await?;
        let after = settled_objects(stage, alpha).await?;
        let adrift = rootless(alpha, &after).await?;
        // A live region's content moves a little on its own; what went has
        // to be back, to within a handful.
        let floor = before.len().saturating_sub(before.len().div_ceil(20));
        if adrift > 0 || after.len() < floor {
            return Err(format!(
                "the viewer held {} objects before, {} at {NEAR_M} m and {} back at {FAR_M} m, \
                 {adrift} of them without their root",
                before.len(),
                near.len(),
                after.len()
            )
            .into());
        }
        Ok(())
    }

    /// **Out of range and back**: on Second Life the objects beyond a 32 m
    /// draw distance leave the viewer's world and none is left hanging off a
    /// root that went; back at 256 m they are there again. On a grid that does
    /// not cull, the same moves change nothing.
    #[sl_e2e::stage_test]
    fn objects_out_of_range_leave_whole_and_come_back() -> Result<(), TestError> {
        StageBuilder::new("objects_range")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .run(range_takes_linksets_whole)?;
        Ok(())
    }

    /// **Out of range and back on each fake flavour**, on the catalogue scene,
    /// whose row of prims runs out to 72 m from the start: the Second Life
    /// flavour takes the far end of it away at 32 m and brings it back whole,
    /// the OpenSim flavour keeps every prim.
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn each_fake_flavour_keeps_to_its_range(flavour: ImitatedGrid) -> Result<(), TestError> {
        let catalogue = sl_fake_grid::fixtures::scenarios::scenario("catalogue")
            .ok_or("the catalogue scenario is not registered")?
            .dress(RegionConfig::default());
        let stage = StageBuilder::new(sl_e2e::flavoured("objects_range", flavour))
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .region(catalogue)
            .configure_grid(move |grid| grid.imitates(flavour));
        match flavour {
            ImitatedGrid::SecondLife => stage.run(range_culled)?,
            ImitatedGrid::OpenSim => stage.run(range_kept)?,
        }
        Ok(())
    }

    /// **Objects from whichever grid this is**: on a live grid
    /// (`SL_E2E_GRID=opensim|aditi`) that is the grid's own stream — compressed
    /// updates, sent at once because the viewer says its cache is empty.
    #[sl_e2e::stage_test]
    fn the_viewers_world_holds_the_regions_objects() -> Result<(), TestError> {
        StageBuilder::new("objects_arrival")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .run(the_world_holds_objects)?;
        Ok(())
    }

    /// **Objects from each fake flavour**, which differ in whether the agent
    /// is sent its own appearance for the handshake flags it gave, and pack a
    /// region's prims four or five to a message.
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn each_fake_flavours_objects_arrive(flavour: ImitatedGrid) -> Result<(), TestError> {
        StageBuilder::new(sl_e2e::flavoured("objects", flavour))
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .region(RegionConfig::default())
            .configure_grid(move |grid| grid.imitates(flavour))
            .run(the_world_holds_objects)?;
        Ok(())
    }

    /// How many spots of the ground a live placement tries.
    const GROUND_SPOTS: u64 = 12;

    /// [`GROUND_SPOTS`], as the index of a spot.
    const GROUND_SPOTS_U8: u8 = 12;

    /// How long one spot is given: the camera comes round to it in a few
    /// seconds where a click reaches it at all.
    const GROUND_SPOT_WAIT: Duration = Duration::from_secs(20);

    /// The width of a region, as the automation's ground locator bounds it.
    const REGION_WIDTH: f32 = 256.0;

    /// How far inside the region's edges a spot of the ground stays.
    const EDGE_MARGIN: f32 = 2.0;

    /// Spot `index` of a live placement's dozen, for an avatar standing at
    /// `at` and facing `ahead` (a unit vector on the ground): six across to
    /// the camera's right, in two rows ahead. An axis of the offset that
    /// would carry the spot over the region's edge points the other way, so
    /// an avatar standing by a border (where the last stage left it, and a
    /// live grid logs it in) still rezs in its own region.
    pub(crate) fn ground_spot(at: [f32; 3], ahead: (f32, f32), index: u8) -> (f32, f32) {
        let (ahead_x, ahead_y) = ahead;
        let aside = 3.0 + f32::from(index % 6);
        let forward = 3.0 + 2.0 * f32::from(index / 6);
        let offset = (
            aside * ahead_y + forward * ahead_x,
            -aside * ahead_x + forward * ahead_y,
        );
        let inside = |from: f32, by: f32| {
            let there = from + by;
            if (EDGE_MARGIN..REGION_WIDTH - EDGE_MARGIN).contains(&there) {
                there
            } else {
                from - by
            }
        };
        (inside(at[0], offset.0), inside(at[1], offset.1))
    }

    /// A spot beyond the region's south edge turns north, and the east
    /// offset stays as it was.
    #[test]
    fn a_ground_spot_by_the_border_stays_in_the_region() {
        // Facing south, 1.5 m north of the edge, as on aditi.
        let at = [20.0, 1.5, 30.0];
        for index in 0..GROUND_SPOTS_U8 {
            let (east, north) = ground_spot(at, (0.0, -1.0), index);
            let far = ground_spot([20.0, 128.0, 30.0], (0.0, -1.0), index);
            assert!(
                (EDGE_MARGIN..REGION_WIDTH - EDGE_MARGIN).contains(&north),
                "spot {index} lies at north {north}"
            );
            assert!((east - far.0).abs() < 1e-4, "spot {index} moved east");
            assert!(
                (north - at[1] + (far.1 - 128.0)).abs() < 1e-4,
                "spot {index} is not the mirror of its offset"
            );
        }
    }

    /// The name a prim nobody has named has on both grids.
    const UNNAMED: &str = "Object";

    /// What the name of every prim these tests name on a live grid ends in,
    /// so that a later run can tell what an earlier one left standing from
    /// anything else its avatar owns there.
    const MARK: &str = "5d0c1b7e9a4f4c62b8e3f1a27c94d6e0";

    /// The longest name a prim keeps, in bytes, on both grids.
    const NAME_BYTES: usize = 63;

    /// How far from the avatar a leftover is looked for, in metres: past
    /// every spot a placement tries.
    const LEFTOVER_RANGE_M: f32 = 12.0;

    /// The most prims a sweep selects to read their names.
    const LEFTOVERS_READ: usize = 16;

    /// The name a test gives its prim: `label` on the fake grid, and on a
    /// live one `label`, the time and [`MARK`] — a name of this run's own,
    /// where an inventory keeps the items of the runs before it.
    fn run_name(stage: &Stage, label: &str) -> Result<String, BodyError> {
        if stage.on_grid() == Grid::Fake {
            return Ok(label.to_owned());
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| format!("the clock: {error}"))?
            .as_secs();
        let name = format!("{label} {stamp} {MARK}");
        if name.len() > NAME_BYTES {
            return Err(format!("{name:?} is longer than a grid keeps a name").into());
        }
        Ok(name)
    }

    /// Whether `node` could be a prim one of these tests left: a root of the
    /// default half-metre size — or of the mirror test's pane or probe, or
    /// the movement test's ramp or floor — within [`LEFTOVER_RANGE_M`] of
    /// `at`.
    fn could_be_a_leftover(node: &WorldNode, at: [f32; 3]) -> bool {
        let sizes = [
            [FRESH_SIDE_M; 3],
            GLASS_SIZE,
            [PROBE_SIDE_M; 3],
            crate::movement::test::RAMP_SIZE,
            crate::movement::test::FLOOR_SIZE,
        ];
        let default_size = node.scale.is_some_and(|scale| {
            sizes.iter().any(|size| {
                scale
                    .iter()
                    .zip(size)
                    .all(|(side, wanted)| (side - wanted).abs() < 0.01)
            })
        });
        let near = node.position.is_some_and(|position| {
            (position[0] - at[0]).hypot(position[1] - at[1]) < LEFTOVER_RANGE_M
        });
        node.parent.is_none() && default_size && near
    }

    /// On a live grid, delete what earlier runs of these tests left standing
    /// round the avatar: a run that fails half-way leaves its prim where it
    /// aimed, and the next to aim there finds a cube on its ground.
    ///
    /// Only a prim whose **name** says so is deleted: one that ends in
    /// [`MARK`], or a default cube still called "Object" — what a run leaves
    /// that died between its rez and its rename. The avatar may be standing
    /// among prims it owns for other reasons, so nothing goes for being
    /// owned, near or small alone; those only decide which prims are
    /// selected to have their names read.
    async fn sweep_leftovers(stage: &Stage, alpha: &Viewer) -> Result<(), BodyError> {
        if stage.on_grid() == Grid::Fake {
            return Ok(());
        }
        let readout = alpha.agent().await?;
        let (Some(me), Some(at)) = (readout.agent_id, readout.position) else {
            return Ok(());
        };
        // Only what is near: an owner is a property the grid is asked for,
        // object by object, and asking it of every root in view (on aditi,
        // after a distant teleport, hundreds across the neighbours) outlasted
        // the query's deadline. The locator's range is a distance in three
        // dimensions, so it is wider than the ground range checked after.
        let mut candidates = alpha
            .world()
            .locator(
                WorldLocator::kind(WorldKind::Object)
                    .owned_by(me)
                    .near(Anchor::OwnAvatar, Some(2.0 * LEFTOVER_RANGE_M)),
            )
            .nodes()
            .await?;
        candidates.retain(|node| could_be_a_leftover(node, at));
        candidates.truncate(LEFTOVERS_READ);
        if candidates.is_empty() {
            return Ok(());
        }
        let build = alpha.ui().window("build-tools");
        if !build.is_visible().await? {
            alpha.press("Ctrl+B").await?;
        }
        let _open = alpha.expect(&build).timeout(WAIT).to_be_visible().await?;
        let _move = build
            .get(Locator::role(Role::Radio).name_key("build-tool-move"))
            .click()
            .await?;
        let field = build.test_id("build-name:field");
        for node in candidates {
            let prim = alpha
                .world()
                .locator(WorldLocator::full_id(node.full_id))
                .timeout(GROUND_SPOT_WAIT);
            // One no click reaches is left where it is: it is no more in a
            // placement's way than it is in this one's.
            if prim.select().await.is_err() {
                continue;
            }
            let _general = build
                .get(Locator::role(Role::Tab).name_key("build-tab-general"))
                .click()
                .await?;
            if alpha
                .expect(&field)
                .timeout(GROUND_SPOT_WAIT)
                .to_be_enabled()
                .await
                .is_err()
            {
                continue;
            }
            let Some(NodeValue::Text(name)) = field.value().await? else {
                continue;
            };
            if !(name.ends_with(MARK) || name == UNNAMED) {
                continue;
            }
            // By its pie, which asks nothing of where the keyboard is. One the
            // right-click cannot reach after all — a click on the prim beside
            // or above it takes it — is left, as an unselectable one is.
            if pie(alpha, &prim, &DELETE).await.is_err() {
                alpha.press("Escape").await?;
                continue;
            }
            let _gone = alpha
                .expect_world(&prim)
                .timeout(WAIT)
                .to_be_detached()
                .await?;
        }
        alpha.press("Escape").await?;
        if build.is_visible().await? {
            alpha.press("Ctrl+B").await?;
        }
        let _closed = alpha.expect(&build).timeout(WAIT).to_be_hidden().await?;
        Ok(())
    }

    /// The name the record test gives its prim.
    const WRITTEN: &str = "Named By The Viewer";

    /// Open the Build window, rez a prim with its Create tool and show the
    /// General tab: on the stock scene's unnamed box on the fake grid, on the
    /// ground beside the avatar on a live one. Returns the window and, on a
    /// live grid, the spot on the ground.
    pub(crate) async fn rez_a_prim(
        stage: &Stage,
        alpha: &Viewer,
    ) -> Result<(UiLocator, Option<(f32, f32)>), BodyError> {
        sweep_leftovers(stage, alpha).await?;
        alpha.press("Ctrl+B").await?;
        let build = alpha.ui().window("build-tools");
        let spot = place_a_prim(stage, alpha, &build, None).await?;
        Ok((build, spot))
    }

    /// With the Build window open, rez a prim with the Create tool — on the
    /// object `on`; with none, on the stock scene's unnamed box on the fake
    /// grid and on the ground beside the avatar on a live one — and leave
    /// the window on its General tab. Returns the spot on the ground, where
    /// it was the ground.
    pub(crate) async fn place_a_prim(
        stage: &Stage,
        alpha: &Viewer,
        build: &UiLocator,
        on: Option<sl_proto::Uuid>,
    ) -> Result<Option<(f32, f32)>, BodyError> {
        let _create = build
            .get(Locator::role(Role::Radio).name_key("build-tool-create"))
            .click()
            .await?;
        let spot = if let Some(on) = on {
            let _placed = alpha
                .world()
                .locator(WorldLocator::full_id(on))
                .timeout(SETTLE)
                .place()
                .await?;
            None
        } else if stage.on_grid() == Grid::Fake {
            let _placed = alpha.world().object_named(UNNAMED).place().await?;
            None
        } else {
            // On the ground a few metres to the camera's right of the avatar
            // and a little ahead of it: the Build window takes the left of
            // the screen. Which of a dozen spots comes first moves with the
            // run, and a spot no click reaches gives way to the next: a run
            // that failed half-way leaves its prim standing where it aimed,
            // and the run after it that aimed there too used to wait two
            // minutes for ground a cube covered.
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|error| format!("the clock: {error}"))?
                .as_secs();
            let first = u8::try_from(stamp % GROUND_SPOTS).unwrap_or(0);
            let readout = alpha.agent().await?;
            let spot = readout.position.ok_or("Alpha has no position")?;
            let eye = readout.camera_eye.ok_or("Alpha has no camera")?;
            // The ground of the region the avatar stands in now, which a
            // teleport since the login may have changed.
            let region = readout
                .region
                .as_ref()
                .and_then(|region| region.name.as_deref())
                .unwrap_or_else(|| stage.home_region());
            let (ahead_x, ahead_y) = (spot[0] - eye[0], spot[1] - eye[1]);
            let length = ahead_x.hypot(ahead_y).max(0.001);
            let (ahead_x, ahead_y) = (ahead_x / length, ahead_y / length);
            let mut placed = None;
            let mut refused = None;
            for turn in 0..GROUND_SPOTS_U8 {
                let index = first.wrapping_add(turn) % GROUND_SPOTS_U8;
                let (east, north) = ground_spot(spot, (ahead_x, ahead_y), index);
                match alpha
                    .world()
                    .ground(region, east, north)
                    .timeout(GROUND_SPOT_WAIT)
                    .place()
                    .await
                {
                    Ok(_placed) => {
                        placed = Some((east, north));
                        break;
                    }
                    Err(error) => refused = Some(error),
                }
            }
            match (placed, refused) {
                (Some(at), _) => Some(at),
                (None, Some(error)) => return Err(error.into()),
                (None, None) => return Err("no spot of the ground was tried".into()),
            }
        };
        let _general = build
            .get(Locator::role(Role::Tab).name_key("build-tab-general"))
            .click()
            .await?;
        Ok(spot)
    }

    /// Rez a prim, read its record off the Build window's General tab, rename
    /// it and read the name back from a fresh selection. On a live grid the
    /// prim is then deleted; on the fake one it is selected once more after
    /// the grid has lost it without a word.
    async fn the_build_window_follows_the_record(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        arrived(alpha).await?;
        let (build, _spot) = rez_a_prim(stage, alpha).await?;
        let fake = stage.on_grid() == Grid::Fake;

        // The rez leaves the prim selected, and the select's answer names it.
        let field = build.test_id("build-name:field");
        let _named = alpha
            .expect(&field)
            .timeout(WAIT)
            .to_have_text(UNNAMED)
            .await?;
        let _live = alpha.expect(&field).timeout(WAIT).to_be_enabled().await?;
        let selected = alpha.selection().await?;
        let [prim] = selected.as_slice() else {
            return Err(format!("the rez left {selected:?} selected").into());
        };
        let (prim_id, local_id) = (prim.full_id, prim.local_id);

        // A rename. Second Life answers it with the record and OpenSim with
        // nothing; the field reads what was written either way.
        let heard = if fake {
            Some(stage.agent("Alpha").await?.events())
        } else {
            None
        };
        let _typed = field.fill(WRITTEN).await?;
        field.press("Enter").await?;
        if let Some(mut heard) = heard {
            let renamed = tokio::time::timeout(WAIT, async {
                loop {
                    match heard.recv().await {
                        Ok(ServerEvent::ObjectNameSet { .. }) => return Ok(()),
                        Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(error) => return Err(error),
                    }
                }
            })
            .await;
            match renamed {
                Ok(Ok(())) => {}
                Ok(Err(error)) => return Err(format!("the grid's event stream: {error}").into()),
                Err(_elapsed) => return Err("the grid never heard the rename".into()),
            }
        } else {
            // No grid handle to hear it with: give the grid the time an
            // answer to it was measured to take, several times over.
            tokio::time::sleep(UNANSWERED).await;
        }
        let _kept = alpha
            .expect(&field)
            .timeout(WAIT)
            .to_have_text(WRITTEN)
            .await?;

        // A fresh selection reads the record again: Escape takes the focus
        // out of the field, a second Escape the selection.
        let this_prim = || alpha.world().locator(WorldLocator::full_id(prim_id));
        let deselect = async || -> Result<(), BodyError> {
            alpha.press("Escape").await?;
            alpha.press("Escape").await?;
            let _cleared = alpha
                .expect_state(Probe::Selection)
                .to_equal(json!([]))
                .await?;
            Ok(())
        };
        deselect().await?;
        let _blank = alpha.expect(&field).timeout(WAIT).to_be_disabled().await?;
        let _reselected = this_prim().select().await?;
        let _reread = alpha
            .expect(&field)
            .timeout(WAIT)
            .to_have_text(WRITTEN)
            .await?;
        let _live = alpha.expect(&field).timeout(WAIT).to_be_enabled().await?;

        if !fake {
            // Nothing to take the prim away behind the viewer's back with. The
            // click that selected it left the world the keyboard, and Delete
            // takes what is selected.
            alpha.press("Delete").await?;
            let _gone = alpha
                .expect_world(&this_prim())
                .timeout(SETTLE)
                .to_be_detached()
                .await?;
            return Ok(());
        }

        // The grid loses the prim and tells nobody: the viewer still holds
        // it, selects it, and is not answered. The field stays shut, with no
        // name in it that a commit could write.
        deselect().await?;
        let agent = stage.agent("Alpha").await?;
        agent
            .with_world(|world, _sim| {
                world
                    .objects
                    .retain(|object| object.local_id != RegionLocalObjectId(local_id));
            })
            .await;
        // The grid answers a select as it hears it, or not at all: once it
        // has heard this one, the answer that does not come is not on its way.
        let mut heard = agent.events();
        let _selected = this_prim().select().await?;
        let _picked = alpha
            .expect_state(Probe::Selection)
            .at("/0/local_id")
            .timeout(WAIT)
            .to_equal(json!(local_id))
            .await?;
        let asked = tokio::time::timeout(WAIT, async {
            loop {
                match heard.recv().await {
                    Ok(ServerEvent::ObjectsSelected { local_ids })
                        if local_ids.contains(&RegionLocalObjectId(local_id)) =>
                    {
                        return Ok(());
                    }
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(error) => return Err(error),
                }
            }
        })
        .await;
        match asked {
            Ok(Ok(())) => {}
            Ok(Err(error)) => return Err(format!("the grid's event stream: {error}").into()),
            Err(_elapsed) => return Err("the grid never heard the select".into()),
        }
        let _shut = alpha.expect(&field).to_be_disabled().await?;
        let _empty = alpha.expect(&field).to_have_text("").await?;
        Ok(())
    }

    /// How long a rename on a live grid, which no grid handle hears, is given
    /// to be answered before the window is read: both live grids answered
    /// within half a second.
    const UNANSWERED: Duration = Duration::from_secs(3);

    /// **The Build window and the record**, on each fake flavour: the General
    /// tab names a freshly rezzed prim from the select's answer and only then
    /// lets its name be edited; a rename shows whether the grid answers it
    /// (Second Life) or not (OpenSim), and is what a fresh selection reads
    /// back; and a select the grid does not answer leaves the name blank and
    /// shut rather than editable.
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn the_build_window_follows_the_record_on_each_fake_flavour(
        flavour: ImitatedGrid,
    ) -> Result<(), TestError> {
        StageBuilder::new(sl_e2e::flavoured("record", flavour))
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::Content("the stock scene's unnamed box, to rez on"))
            .needs(Need::GridControl)
            .configure_grid(move |grid| grid.imitates(flavour))
            .run(the_build_window_follows_the_record)?;
        Ok(())
    }

    /// **The Build window and the record, live** (`SL_E2E_GRID=opensim|aditi`,
    /// where the avatar stands on land it may build on): the same rez, record,
    /// rename and fresh read against the grid's own answers — Second Life's,
    /// which come a third of a second after the select and after every
    /// rename, and OpenSim's, which answers the select and not the rename.
    #[sl_e2e::stage_test]
    fn the_build_window_follows_a_live_grids_record() -> Result<(), TestError> {
        StageBuilder::new("record_live")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::LiveGrid(
                "a grid's own answer to a select and to a rename",
            ))
            .run(the_build_window_follows_the_record)?;
        Ok(())
    }

    /// Whether the event-log entry `entry` is the grid sending the object
    /// `local_id` whole: a full or compressed update that names it, not a
    /// terse one about its motion.
    fn sends_whole(entry: &sl_automation_proto::LogEntry, local_id: u32) -> bool {
        entry.kind == "ObjectStreamBatch"
            && (entry.detail.contains("form: Full") || entry.detail.contains("form: Compressed"))
            && entry
                .detail
                .contains(&format!("local_id: RegionLocalObjectId({local_id})"))
    }

    /// Wait until the prim `prim` names behaves as `wanted` says in the
    /// viewer's world, and does so after the grid has answered.
    ///
    /// The window echoes a toggle into the world ahead of the grid, so a
    /// reading before the answer only says what the viewer showed; the grid
    /// answers a flag update by sending the object again, and a reading after
    /// that is what the grid kept. `answer` is a cursor on the viewer's event
    /// log taken before the toggle, so that the answer is waited for rather
    /// than given a fixed time; [`None`] where nothing was toggled and the
    /// viewer shows the grid's own record already. On the fake grid the
    /// grid's own record is read too.
    async fn behaves(
        stage: &Stage,
        prim: &sl_viewer_driver::WorldHandle,
        local_id: u32,
        wanted: ObjectBehaviour,
        what: &str,
        mut answer: Option<sl_viewer_driver::EventCursor>,
    ) -> Result<(), BodyError> {
        let mut answered = answer.is_none();
        let waited = tokio::time::timeout(WAIT, async {
            loop {
                // The log first and the prim after it, so that a reading of
                // the prim taken once the answer is logged is the answer's.
                if let Some(cursor) = answer.as_mut()
                    && !answered
                {
                    answered = cursor
                        .read(&[LogStream::Event])
                        .await?
                        .iter()
                        .any(|entry| sends_whole(entry, local_id));
                }
                if answered
                    && let Ok(node) = prim.node().await
                    && node.behaviour == wanted
                {
                    return Ok::<(), BodyError>(());
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await;
        match waited {
            Ok(result) => result?,
            Err(_elapsed) => {
                let shown = prim.node().await?.behaviour;
                return Err(if answered {
                    format!("{what}: the grid answered and the prim reads {shown:?}").into()
                } else {
                    format!("{what}: the grid never sent the prim again; it reads {shown:?}").into()
                });
            }
        }
        if stage.on_grid() == Grid::Fake {
            let flags = stage
                .agent("Alpha")
                .await?
                .with_world(|world, _sim| {
                    world
                        .objects
                        .get(RegionLocalObjectId(local_id))
                        .map(|object| object.update_flags)
                })
                .await
                .ok_or("the grid holds no such prim")?;
            let held = ObjectBehaviour {
                physical: flags & sl_proto::prim_flags::USE_PHYSICS != 0,
                phantom: flags & sl_proto::prim_flags::PHANTOM != 0,
                temporary: flags & sl_proto::prim_flags::TEMPORARY_ON_REZ != 0,
            };
            if held != wanted {
                return Err(format!("{what}: the grid holds {held:?}").into());
            }
        }
        Ok(())
    }

    /// Rez a prim and work the Object tab's Physical, Temporary and Phantom
    /// checkboxes one at a time, reading after each what the grid kept: a
    /// toggle changes its own flag and no other. The prim is owned, which
    /// both grids flag with a bit the Phantom checkbox once read as its own
    /// (`viewer-build-phantom-flag-wrong-bit`): it showed every owned prim
    /// phantom, made one phantom on a Physical or Temporary click, and could
    /// not make one phantom at all. On a live grid the prim is then deleted.
    async fn each_behaviour_checkbox_sets_its_own_flag(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        arrived(alpha).await?;
        let (build, _spot) = rez_a_prim(stage, alpha).await?;
        let field = build.test_id("build-name:field");
        let _live = alpha.expect(&field).timeout(WAIT).to_be_enabled().await?;
        let selected = alpha.selection().await?;
        let [prim] = selected.as_slice() else {
            return Err(format!("the rez left {selected:?} selected").into());
        };
        let (prim_id, local_id) = (prim.full_id, prim.local_id);
        let this_prim = alpha
            .world()
            .locator(WorldLocator::full_id(prim_id))
            .timeout(WAIT);
        let _object = build
            .get(Locator::role(Role::Tab).name_key("build-tab-object"))
            .click()
            .await?;
        let checkbox = |key: &str| build.get(Locator::role(Role::Checkbox).name_key(key));
        let (physical, temporary, phantom) = (
            checkbox("build-flag-physical"),
            checkbox("build-flag-temporary"),
            checkbox("build-flag-phantom"),
        );
        let plain = ObjectBehaviour::default();

        // A fresh prim is none of the three, and the window says so.
        behaves(stage, &this_prim, local_id, plain, "a fresh prim", None).await?;
        for (name, box_) in [
            ("Physical", &physical),
            ("Temporary", &temporary),
            ("Phantom", &phantom),
        ] {
            if box_.is_checked().await? {
                return Err(format!("a fresh prim shows {name} ticked").into());
            }
        }

        // Phantom, and Temporary on top of it: the second keeps the first.
        // Temporary comes off again before a live grid's clean-up could take
        // the prim.
        let ghost = ObjectBehaviour {
            phantom: true,
            ..plain
        };
        let fleeting = ObjectBehaviour {
            temporary: true,
            ..ghost
        };
        let moving = ObjectBehaviour {
            physical: true,
            ..plain
        };
        // Physical, last, leaves the prim solid.
        for (box_, tick, wanted, what) in [
            (&phantom, true, ghost, "Phantom ticked"),
            (&temporary, true, fleeting, "Temporary ticked"),
            (&temporary, false, ghost, "Temporary unticked"),
            (&phantom, false, plain, "Phantom unticked"),
            (&physical, true, moving, "Physical ticked"),
            (&physical, false, plain, "Physical unticked"),
        ] {
            let answer = alpha.events().await?;
            if tick {
                box_.check().await?;
            } else {
                box_.uncheck().await?;
            }
            behaves(stage, &this_prim, local_id, wanted, what, Some(answer)).await?;
        }

        if stage.on_grid() != Grid::Fake {
            pie(alpha, &this_prim, &DELETE).await?;
            let _gone = alpha
                .expect_world(&this_prim)
                .timeout(SETTLE)
                .to_be_detached()
                .await?;
        }
        Ok(())
    }

    /// **The behaviour checkboxes, on each fake flavour**: on an owned prim
    /// Physical, Temporary and Phantom each read unticked, and each sets its
    /// own flag in the grid's record and no other.
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn each_behaviour_checkbox_sets_its_own_flag_on_each_fake_flavour(
        flavour: ImitatedGrid,
    ) -> Result<(), TestError> {
        StageBuilder::new(sl_e2e::flavoured("behaviour", flavour))
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::Content("the stock scene's unnamed box, to rez on"))
            .needs(Need::GridControl)
            .configure_grid(move |grid| grid.imitates(flavour))
            .run(each_behaviour_checkbox_sets_its_own_flag)?;
        Ok(())
    }

    /// **The behaviour checkboxes, live** (`SL_E2E_GRID=opensim|aditi`, where
    /// the avatar stands on land it may build on): the same against what the
    /// grid sends back after each flag update.
    #[sl_e2e::stage_test]
    fn each_behaviour_checkbox_sets_its_own_flag_on_a_live_grid() -> Result<(), TestError> {
        StageBuilder::new("behaviour_live")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::LiveGrid("a grid's own answer to a flag update"))
            .run(each_behaviour_checkbox_sets_its_own_flag)?;
        Ok(())
    }

    /// **The Texture tab's PBR mode on each fake flavour**: the Second-Life
    /// flavour grants `ModifyMaterialParams` and the tab is live; the OpenSim
    /// flavour grants none, as a stock OpenSim grants none
    /// (`book/src/gridspec/materials.md`), and the tab is greyed rather than
    /// left to send edits nothing takes.
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn the_pbr_mode_is_offered_where_the_grid_takes_it_on_each_fake_flavour(
        flavour: ImitatedGrid,
    ) -> Result<(), TestError> {
        StageBuilder::new(sl_e2e::flavoured("pbr_mode", flavour))
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::Content("the stock scene's box, to select"))
            .configure_grid(move |grid| grid.imitates(flavour))
            .run(async move |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                arrived(alpha).await?;
                alpha.press("Ctrl+B").await?;
                let build = alpha.ui().window("build-tools");
                let _open = alpha.expect(&build).timeout(WAIT).to_be_visible().await?;
                let _moving = build
                    .get(Locator::role(Role::Radio).name_key("build-tool-move"))
                    .click()
                    .await?;
                let _selected = alpha
                    .world()
                    .object_named(UNNAMED)
                    .timeout(WAIT)
                    .select()
                    .await?;
                let _texture = build
                    .get(Locator::role(Role::Tab).name_key("build-tab-texture"))
                    .click()
                    .await?;
                let pbr = build.get(Locator::role(Role::Tab).name_key("build-tex-matmedia-pbr"));
                let offered = alpha.expect(&pbr).timeout(WAIT);
                let _seen = match flavour {
                    ImitatedGrid::SecondLife => offered.to_be_enabled().await?,
                    ImitatedGrid::OpenSim => offered.to_be_disabled().await?,
                };
                Ok(())
            })?;
        Ok(())
    }

    /// The polished-metal material the saved-material scene's box wears.
    const SAVED_MATERIAL: sl_proto::Uuid =
        sl_proto::Uuid::from_u128(0x05a7_ed00_0000_0000_0000_0000_0000_0001);

    /// The saved-material scene's box's full id.
    const SAVED_MATERIAL_BOX: sl_proto::Uuid = sl_proto::Uuid::from_u128(0x05a7_ed00_b0c5);

    /// The fake saved-material scene: the stock region with, a few metres
    /// ahead of the avatar, a box whose every face wears a polished-metal PBR
    /// material.
    fn saved_material_scene() -> RegionConfig {
        use sl_fake_grid::fixtures::prims::PrimFixture;
        use sl_fake_grid::scenario::Scenario;

        let [east, north, up] = MIRROR_SCENE_AVATAR;
        let mut prim = PrimFixture::boxed(
            RegionLocalObjectId(0x05a7_0001),
            sl_proto::ObjectKey::from(SAVED_MATERIAL_BOX),
            sl_proto::AgentKey::from(sl_proto::Uuid::from_u128(0x05a7_0a11)),
            sl_proto::Vector {
                x: east + 3.0,
                y: north,
                z: up,
            },
            sl_proto::Vector {
                x: 1.0,
                y: 1.0,
                z: 1.0,
            },
        );
        for face in 0..6 {
            prim = prim.pbr(face, SAVED_MATERIAL);
        }
        let mut scenario = Scenario::default();
        let _previous = scenario.assets.insert(
            sl_proto::AssetKey::from(SAVED_MATERIAL),
            sl_test_assets::gltf_polished_metal_asset(),
        );
        // The avatar is made its owner once logged in
        // ([`give_alpha_the_box`]): only an owner may modify a prim.
        let mut object = prim.build();
        object.properties = Some(sl_fake_grid::world::default_object_properties(&object));
        scenario.world.objects.push(object);
        RegionConfig {
            scenario: Some(scenario),
            ..RegionConfig::default()
        }
    }

    /// Make Alpha the owner of the saved-material scene's box, whose id is
    /// not known before the stage logs in, and send it again, so the
    /// avatar may modify it as it may a box of its own.
    async fn give_alpha_the_box(stage: &Stage) -> Result<(), BodyError> {
        let owner = sl_proto::OwnerKey::Agent(stage.agent_id("Alpha")?);
        let agent = stage.agent("Alpha").await?;
        let now = agent.now();
        agent
            .with_world(|world, sim| {
                let box_key = sl_proto::ObjectKey::from(SAVED_MATERIAL_BOX);
                let Some(given) = world.give_object(box_key, owner) else {
                    return Err("the scene has no box".to_owned());
                };
                sl_fake_grid::world::send_objects(sim, &[given], now)
                    .map_err(|error| error.to_string())
            })
            .await
            .map_err(|error| format!("giving Alpha the box: {error}"))?;
        Ok(())
    }

    /// The name the Build window files a saved material under.
    const SAVED_MATERIAL_NAME: &str = "New Material";

    /// The material the grid's material item named [`SAVED_MATERIAL_NAME`]
    /// holds, decoded — `None` while there is no such item, or it does not yet
    /// hold a decodable material (it is made empty, and filled afterwards).
    async fn grid_saved_material(
        stage: &Stage,
    ) -> Result<Option<sl_client_bevy::GltfMaterial>, BodyError> {
        let agent = stage.agent("Alpha").await?;
        let material_code = sl_proto::AssetType::Material.to_code();
        let assets: Vec<sl_proto::AssetKey> = agent
            .with_sim(|sim| {
                sim.agent_inventory()
                    .items()
                    .filter(|item| {
                        i32::from(item.item_type) == material_code
                            && item.name == SAVED_MATERIAL_NAME
                    })
                    .map(|item| sl_proto::AssetKey::from(item.asset_id))
                    .collect()
            })
            .await;
        for asset in assets {
            if let Some(bytes) = agent.stored_asset(asset).await
                && let Ok(material) = sl_client_bevy::parse_material_asset(&bytes)
            {
                return Ok(Some(material));
            }
        }
        Ok(None)
    }

    /// The inventory window, open and narrowed to the saved material's name.
    /// The search is what fetches a folder nobody has opened.
    async fn saved_material_search(alpha: &Viewer) -> Result<UiLocator, BodyError> {
        let inventory = alpha.ui().window("inventory");
        if !inventory.is_visible().await? {
            let _clicked = alpha
                .ui()
                .test_id("bottom-toolbar-button:toggle-inventory")
                .click()
                .await?;
            let _shown = alpha.expect(&inventory).to_be_visible().await?;
        }
        let _searched = inventory
            .test_id("inventory:search")
            .role(Role::Textbox)
            .fill(SAVED_MATERIAL_NAME)
            .await?;
        Ok(inventory)
    }

    /// The ids of the material items named [`SAVED_MATERIAL_NAME`] the viewer
    /// lists in the top-level folder `folder`, once it has the folder's
    /// contents.
    async fn saved_materials_in(
        alpha: &Viewer,
        folder: &str,
    ) -> Result<Vec<sl_proto::Uuid>, BodyError> {
        let path = [folder];
        let loaded = tokio::time::timeout(WAIT, async {
            loop {
                match alpha
                    .inventory(sl_automation_proto::InventoryRoot::Agent, &path)
                    .await
                {
                    Ok(Some(listed)) if listed.loaded => return Ok(listed),
                    Ok(_unloaded) => tokio::time::sleep(Duration::from_millis(250)).await,
                    Err(error) => return Err(error),
                }
            }
        })
        .await
        .map_err(|_elapsed| format!("the viewer never had the {folder} folder's contents"))??;
        Ok(loaded
            .items
            .iter()
            .filter(|item| item.name == SAVED_MATERIAL_NAME && item.kind == "material")
            .map(|item| item.id)
            .collect())
    }

    /// The ids of the saved material items in the Materials folder.
    async fn saved_material_items(alpha: &Viewer) -> Result<Vec<sl_proto::Uuid>, BodyError> {
        saved_materials_in(alpha, "Materials").await
    }

    /// How many saved material items the Materials folder and the Trash
    /// hold, once the viewer has both folders' contents: a Trash not yet
    /// fetched would hide a leftover there until after the sweep.
    async fn saved_material_rows(alpha: &Viewer) -> Result<(usize, usize), BodyError> {
        Ok((
            saved_material_items(alpha).await?.len(),
            saved_materials_in(alpha, "Trash").await?.len(),
        ))
    }

    /// The most saved material rows [`clear_saved_materials`] takes away.
    const SAVED_MATERIAL_SWEEP: usize = 8;

    /// Take every [`SAVED_MATERIAL_NAME`] item away for good — to the Trash,
    /// then out of it — through the inventory window `inventory`, already
    /// narrowed to that name. On a live grid these are the stage's own
    /// leftovers, from a run that stopped before its cleanup: the name is
    /// the one every save is filed under, so a second item of it would make
    /// the read-back's row ambiguous.
    async fn clear_saved_materials(alpha: &Viewer, inventory: &UiLocator) -> Result<(), BodyError> {
        let rows = inventory.get(Locator::role(Role::TreeItem).named(SAVED_MATERIAL_NAME));
        for _step in 0..SAVED_MATERIAL_SWEEP {
            let was = saved_material_rows(alpha).await?;
            if was == (0, 0) {
                return Ok(());
            }
            let _menu = rows.nth(0).timeout(WAIT).right_click().await?;
            // A row in the Trash offers Purge, any other Delete; the menu
            // holds only the entry it offers.
            let purge = alpha
                .ui()
                .locator(Locator::role(Role::MenuItem).name_key("menu-inv-purge-item"));
            let delete = alpha
                .ui()
                .locator(Locator::role(Role::MenuItem).name_key("menu-inv-delete"));
            let entry = tokio::time::timeout(WAIT, async {
                loop {
                    if purge.count().await.unwrap_or(0) > 0 {
                        return purge.clone();
                    }
                    if delete.count().await.unwrap_or(0) > 0 {
                        return delete.clone();
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            })
            .await
            .map_err(|_elapsed| "the row's menu offered neither Delete nor Purge")?;
            let _picked = entry.click().await?;
            let changed = tokio::time::timeout(WAIT, async {
                while saved_material_rows(alpha).await.is_ok_and(|now| now == was) {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            })
            .await;
            if changed.is_err() {
                return Err(format!(
                    "a {SAVED_MATERIAL_NAME:?} row stayed where it was ({was:?} in Materials and \
                     the Trash)"
                )
                .into());
            }
        }
        Err(
            format!("more than {SAVED_MATERIAL_SWEEP} {SAVED_MATERIAL_NAME:?} rows to clear")
                .into(),
        )
    }

    /// Wait until the viewer lists a saved material item that is not one of
    /// `before`, and return its id.
    async fn new_saved_material(
        alpha: &Viewer,
        before: &[sl_proto::Uuid],
    ) -> Result<sl_proto::Uuid, BodyError> {
        let found = tokio::time::timeout(WAIT, async {
            loop {
                match saved_material_items(alpha).await {
                    Ok(items) => {
                        if let Some(id) = items.into_iter().find(|id| !before.contains(id)) {
                            return Ok(id);
                        }
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                    Err(error) => return Err(error),
                }
            }
        })
        .await;
        match found {
            Ok(result) => result,
            Err(_elapsed) => Err(format!(
                "no new {SAVED_MATERIAL_NAME:?} item came to the Materials folder"
            )
            .into()),
        }
    }

    /// The faces a box has.
    const BOX_FACES: usize = 6;

    /// The faces of `prim` the materials probe lists.
    async fn material_faces(
        alpha: &Viewer,
        prim: sl_proto::Uuid,
    ) -> Result<Vec<sl_automation_proto::MaterialFaceReadout>, BodyError> {
        Ok(alpha
            .materials()
            .await?
            .faces
            .into_iter()
            .filter(|face| face.full_id == prim)
            .collect())
    }

    /// Whether `face` names a material other than any of `before`, loaded, with
    /// no override, and draws it as the saved polished metal: the asset's own
    /// metallic 1 and roughness 0, on the PBR path.
    fn draws_the_saved_material(
        face: &sl_automation_proto::MaterialFaceReadout,
        before: &[sl_proto::Uuid],
    ) -> bool {
        let close = |left: f32, right: f32| (left - right).abs() < 0.01;
        !before.contains(&face.material)
            && face.load == sl_automation_proto::MaterialLoad::Loaded
            && !face.overridden
            && face.decoded.is_some_and(|decoded| {
                close(decoded.metallic, 1.0) && close(decoded.roughness, 0.0)
            })
            && face.drawn.is_some_and(|drawn| {
                drawn.pbr
                    && close(drawn.factors.metallic, 1.0)
                    && close(drawn.factors.roughness, 0.0)
            })
    }

    /// **The saved material, drawn from its asset**: pick the item the Build
    /// window saved onto every face of `prim` through the material swatch's
    /// picker, and wait until each face names a new material, which the viewer
    /// fetched and decoded and draws with no override on it — the asset
    /// itself, on Second Life one the grid stored, rather than an override
    /// the viewer composed.
    async fn the_saved_material_is_drawn(
        alpha: &Viewer,
        build: &UiLocator,
        prim: sl_proto::Uuid,
    ) -> Result<(), BodyError> {
        let before: Vec<sl_proto::Uuid> = material_faces(alpha, prim)
            .await?
            .iter()
            .map(|face| face.material)
            .collect();
        if before.is_empty() {
            return Err("the box's faces wear no glTF material before the pick".into());
        }
        let selected = alpha.selection().await?;
        if !selected.iter().any(|object| object.full_id == prim) {
            let _selected = alpha
                .world()
                .locator(WorldLocator::full_id(prim))
                .timeout(WAIT)
                .select()
                .await?;
        }
        let _material = build
            .get(Locator::role(Role::Radio).name_key("build-tex-pbrtype-material"))
            .click()
            .await?;
        let _opened = build
            .test_id("build-tex-pbr-material:texture-swatch")
            .click()
            .await?;
        let picker = alpha
            .ui()
            .window("texture-picker#build-tools/build-tex-pbr-material");
        let _shown = alpha.expect(&picker).timeout(WAIT).to_be_visible().await?;
        let _searched = picker
            .test_id("texture-picker-search:field")
            .fill(SAVED_MATERIAL_NAME)
            .await?;
        let _row = picker
            .get(Locator::role(Role::TreeItem).named(SAVED_MATERIAL_NAME))
            .timeout(WAIT)
            .click()
            .await?;
        let cursor = alpha.read_log(0, &[LogStream::Command]).await?.next;
        let _ok = picker
            .test_id("texture-picker-button:texture-picker-ok")
            .click()
            .await?;
        let _closed = alpha.expect(&picker).to_be_hidden().await?;

        let drawn = tokio::time::timeout(SETTLE, async {
            loop {
                if let Ok(faces) = material_faces(alpha, prim).await
                    && faces.len() == BOX_FACES
                    && faces
                        .iter()
                        .all(|face| draws_the_saved_material(face, &before))
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await;
        if drawn.is_err() {
            let faces = material_faces(alpha, prim).await?;
            let sent: Vec<String> = alpha
                .read_log(cursor, &[LogStream::Command])
                .await?
                .entries
                .into_iter()
                .filter(|entry| entry.kind == "ModifyMaterialParams")
                .map(|entry| entry.detail)
                .collect();
            return Err(format!(
                "the box does not draw the saved material from its asset (it wore {before:?}; \
                 the pick sent {sent:#?}): {faces:#?}"
            )
            .into());
        }
        let faces = material_faces(alpha, prim).await?;
        tracing::info!(
            material = ?faces.first().map(|face| face.material),
            "the box draws the saved material from its asset"
        );
        Ok(())
    }

    /// Wait until the viewer's log, from `cursor`, shows a material written
    /// into an item and the grid's answer that it took it — and no refusal.
    async fn material_filled(alpha: &Viewer, cursor: u64) -> Result<(), BodyError> {
        let streams = [LogStream::Command, LogStream::Event];
        let filled = tokio::time::timeout(WAIT, async {
            loop {
                let page = alpha.read_log(cursor, &streams).await?;
                if let Some(failure) = page
                    .entries
                    .iter()
                    .find(|entry| entry.kind == "AssetUploadFailed")
                {
                    return Err::<(), BodyError>(
                        format!("the material save failed: {}", failure.detail).into(),
                    );
                }
                let written = page
                    .entries
                    .iter()
                    .position(|entry| entry.kind == "UpdateInventoryAsset");
                if let Some(at) = written
                    && page
                        .entries
                        .iter()
                        .skip(at)
                        .any(|entry| entry.kind == "AssetUploaded")
                {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await;
        match filled {
            Ok(result) => result,
            Err(_elapsed) => {
                let page = alpha.read_log(cursor, &streams).await?;
                let kinds: Vec<&str> = page
                    .entries
                    .iter()
                    .map(|entry| entry.kind.as_str())
                    .collect();
                Err(
                    format!("the material was never written into its item; logged {kinds:?}")
                        .into(),
                )
            }
        }
    }

    /// **Save a face's PBR material from the Build window** and read it back:
    /// on the fake grid the scene's polished-metal box, on a live one a box
    /// rezzed and polished for the run. Save makes a new item in the
    /// Materials folder, the viewer writes the material into it and the grid
    /// takes it, and the material editor opened on the item reads the face's
    /// metallic and roughness. The item (with any a stopped run left) and
    /// the rezzed box are deleted afterwards.
    async fn a_material_is_saved_from_the_build_window(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        arrived(alpha).await?;
        let (build, rezzed) = if stage.on_grid() == Grid::Fake {
            give_alpha_the_box(stage).await?;
            alpha.press("Ctrl+B").await?;
            let build = alpha.ui().window("build-tools");
            let _open = alpha.expect(&build).timeout(WAIT).to_be_visible().await?;
            let _moving = build
                .get(Locator::role(Role::Radio).name_key("build-tool-move"))
                .click()
                .await?;
            let _selected = alpha
                .world()
                .locator(WorldLocator::full_id(SAVED_MATERIAL_BOX))
                .timeout(WAIT)
                .select()
                .await?;
            // Polished as on a live grid, so its faces carry an override, which
            // the material picked onto them later has to clear.
            polish(alpha, &build).await?;
            (build, None)
        } else {
            let (build, _spot) = rez_a_prim(stage, alpha).await?;
            let prim = the_selected_prim(alpha).await?;
            polish(alpha, &build).await?;
            (build, Some(prim))
        };
        reads(
            &build.test_id("build-pbr-metallic-factor:field"),
            1.0,
            "the face's metallic factor",
        )
        .await?;
        reads(
            &build.test_id("build-pbr-roughness-factor:field"),
            0.0,
            "the face's roughness factor",
        )
        .await?;

        // What the folder held before, read with the inventory open (its
        // search fetches the folder) and then closed again, since it opens
        // over the Build window.
        let inventory = saved_material_search(alpha).await?;
        let _listed = saved_material_items(alpha).await?;
        clear_saved_materials(alpha, &inventory).await?;
        let before = saved_material_items(alpha).await?;
        let _closed = inventory.test_id("floater-button:close").click().await?;
        let _hidden = alpha.expect(&inventory).to_be_hidden().await?;
        let cursor = alpha.read_log(0, &[LogStream::Command]).await?.next;
        // Save sits with the material swatch, on the Material channel.
        let _material = build
            .get(Locator::role(Role::Radio).name_key("build-tex-pbrtype-material"))
            .click()
            .await?;
        let _saved = build.test_id("build-pbr:build-pbr-save").click().await?;
        let item = new_saved_material(alpha, &before).await?;
        material_filled(alpha, cursor).await?;
        let inventory = saved_material_search(alpha).await?;
        if stage.on_grid() == Grid::Fake {
            let held = grid_saved_material(stage)
                .await?
                .ok_or("the grid holds no saved material")?;
            assert_eq!(
                (
                    held.metallic_factor.to_bits(),
                    held.roughness_factor.to_bits()
                ),
                (1.0_f32.to_bits(), 0.0_f32.to_bits()),
                "the grid holds the box's polished metal"
            );
        }

        // Read back: the material editor on the new item.
        let row = inventory
            .get(Locator::role(Role::TreeItem).named(SAVED_MATERIAL_NAME))
            .timeout(WAIT);
        let _menu = row.right_click().await?;
        let _edit = alpha
            .ui()
            .locator(Locator::role(Role::MenuItem).name_key("menu-inv-edit"))
            .click()
            .await?;
        let editor = alpha.ui().window(&format!("material-editor#{item}"));
        let metallic = editor.test_id("material-metallic:field");
        let _built = alpha
            .expect(&metallic)
            .timeout(WAIT)
            .to_be_visible()
            .await?;
        reads(&metallic, 1.0, "the saved material's metallic factor").await?;
        reads(
            &editor.test_id("material-roughness:field"),
            0.0,
            "the saved material's roughness factor",
        )
        .await?;
        let _closed = editor.test_id("floater-button:close").click().await?;
        let _gone = alpha.expect(&editor).to_be_hidden().await?;

        // Drawn from its asset: the saved material picked onto the box, with
        // the inventory, which opens over the Build window, closed meanwhile.
        let _closed = inventory.test_id("floater-button:close").click().await?;
        let _hidden = alpha.expect(&inventory).to_be_hidden().await?;
        let box_id = rezzed.unwrap_or(SAVED_MATERIAL_BOX);
        the_saved_material_is_drawn(alpha, &build, box_id).await?;
        let inventory = saved_material_search(alpha).await?;

        // Taken away again: the item for good, the rezzed box deleted.
        clear_saved_materials(alpha, &inventory).await?;
        let _closed = inventory.test_id("floater-button:close").click().await?;
        let _hidden = alpha.expect(&inventory).to_be_hidden().await?;
        if let Some(prim) = rezzed {
            let box_prim = alpha
                .world()
                .locator(WorldLocator::full_id(prim))
                .timeout(WAIT);
            pie(alpha, &box_prim, &DELETE).await?;
            let _gone = alpha
                .expect_world(&box_prim)
                .timeout(SETTLE)
                .to_be_detached()
                .await?;
        }
        Ok(())
    }

    /// **The Build window's material Save, on the Second-Life-flavoured fake
    /// grid**: that grid refuses `NewFileAgentInventory` for a material, as
    /// Second Life does (`book/src/gridspec/assets.md` § Uploads), so the
    /// viewer has to make the item with `CreateInventoryItem` and save the
    /// bytes into it over `UpdateMaterialAgentInventory`, as the reference
    /// does; the grid has to come to hold the box's material under the item.
    #[sl_e2e::stage_test]
    fn a_pbr_material_is_saved_to_inventory_on_the_second_life_flavour() -> Result<(), TestError> {
        let [east, north, up] = MIRROR_SCENE_AVATAR;
        StageBuilder::new("pbr_save_second_life")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .region(saved_material_scene())
            .start_position(RegionCoordinates::new(east, north, up))
            .configure_grid(|grid| grid.imitates(ImitatedGrid::SecondLife))
            .run(a_material_is_saved_from_the_build_window)?;
        Ok(())
    }

    /// **The Build window's material Save, on Second Life**
    /// (`SL_E2E_GRID=aditi`, where the avatar stands on land it may build
    /// on): a rezzed box given a polished PBR material, saved to inventory
    /// and read back in the material editor.
    #[sl_e2e::stage_test]
    fn a_pbr_material_is_saved_to_inventory_on_second_life() -> Result<(), TestError> {
        StageBuilder::new("pbr_save_live")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::LiveGrid(
                "a grid's own rez, material and inventory answers",
            ))
            .needs(Need::SecondLife("a PBR material edit"))
            .run(a_material_is_saved_from_the_build_window)?;
        Ok(())
    }

    /// The name the take test gives its prim.
    const TAKEN: &str = "Taken By The Viewer";

    /// The slices of an object's pie that take it: the Take sub-pie, then
    /// Take.
    const TAKE: [&str; 2] = ["pie-object-take", "pie-object-take"];

    /// The slices that delete it: More, then Delete.
    pub(crate) const DELETE: [&str; 2] = ["pie-object-more", "pie-object-delete"];

    /// Open the pie of the one object `object` names and follow `slices`
    /// through it.
    pub(crate) async fn pie(
        alpha: &Viewer,
        object: &sl_viewer_driver::WorldHandle,
        slices: &[&str],
    ) -> Result<(), BodyError> {
        let _pie = object.open_pie().await?;
        for key in slices {
            let _slice = alpha
                .pie_slice(Locator::role(Role::MenuItem).name_key(*key))
                .await?;
        }
        Ok(())
    }

    /// Rez a prim and name it, take it from its pie, find its item in the
    /// inventory window, drag that back into the world and delete what
    /// appears.
    async fn a_prim_is_taken_and_rezzed_again(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        arrived(alpha).await?;
        let (build, spot) = rez_a_prim(stage, alpha).await?;
        let name = run_name(stage, TAKEN)?;
        let field = build.test_id("build-name:field");
        let _live = alpha.expect(&field).timeout(WAIT).to_be_enabled().await?;
        let selected = alpha.selection().await?;
        let [prim] = selected.as_slice() else {
            return Err(format!("the rez left {selected:?} selected").into());
        };
        let prim_id = prim.full_id;
        let _typed = field.fill(&name).await?;
        field.press("Enter").await?;
        let _kept = alpha
            .expect(&field)
            .timeout(WAIT)
            .to_have_text(&name)
            .await?;
        // Out of the field, out of the selection, out of the Build window:
        // a pie is a right click outside build mode.
        alpha.press("Escape").await?;
        alpha.press("Escape").await?;
        let _cleared = alpha
            .expect_state(Probe::Selection)
            .to_equal(json!([]))
            .await?;
        alpha.press("Ctrl+B").await?;
        let _closed = alpha.expect(&build).to_be_hidden().await?;

        // Taken: the object goes, however the grid says so, and its item
        // comes, under the object's name.
        let rezzed = alpha
            .world()
            .locator(WorldLocator::full_id(prim_id))
            .timeout(WAIT);
        pie(alpha, &rezzed, &TAKE).await?;
        let _gone = alpha
            .expect_world(&rezzed)
            .timeout(SETTLE)
            .to_be_detached()
            .await?;
        let inventory = alpha.ui().window("inventory");
        if !inventory.is_visible().await? {
            alpha.press("Ctrl+I").await?;
            let _shown = alpha.expect(&inventory).to_be_visible().await?;
        }
        // The list narrows to the search a moment after it is typed; until
        // then it is busy, and the drop finds its row again just before it
        // presses, so the row is taken where the narrowed list draws it.
        let search = inventory.test_id("inventory:search").role(Role::Textbox);
        let _searched = search.fill(&name).await?;
        let row = inventory
            .get(Locator::role(Role::TreeItem).named(&name))
            .timeout(WAIT);
        let _filed = alpha.expect(&row).timeout(WAIT).to_be_visible().await?;

        // Rezzed again: an object of that name stands in the world.
        match spot {
            Some((east, north)) => {
                let _dropped = alpha
                    .world()
                    .ground(stage.home_region(), east, north)
                    .timeout(SETTLE)
                    .drop_from(&row)
                    .await?;
            }
            None => {
                let _dropped = alpha.world().object_named(UNNAMED).drop_from(&row).await?;
            }
        }
        let again = alpha.world().object_named(&name).timeout(SETTLE);
        let _back = alpha.expect_world(&again).to_be_attached().await?;
        // The item is a copy's and stays where it was.
        let _still = alpha.expect(&row).to_be_visible().await?;

        // Deleted: gone again.
        pie(alpha, &again, &DELETE).await?;
        let _deleted = alpha
            .expect_world(&again)
            .timeout(SETTLE)
            .to_be_detached()
            .await?;
        Ok(())
    }

    /// **Take, rez and delete on each fake flavour**: the object leaves the
    /// viewer's world on Second Life's one kill and on OpenSim's two, its
    /// item shows in the inventory window with either grid's masks, a drag
    /// out of the window puts an object of the same name back, and Delete
    /// takes that away.
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn a_prim_is_taken_and_rezzed_again_on_each_fake_flavour(
        flavour: ImitatedGrid,
    ) -> Result<(), TestError> {
        let name = &sl_e2e::flavoured("take", flavour);
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::Content("the stock scene's unnamed box, to rez on"))
            .configure_grid(move |grid| grid.imitates(flavour))
            .run(a_prim_is_taken_and_rezzed_again)?;
        Ok(())
    }

    /// **Take, rez and delete, live** (`SL_E2E_GRID=opensim|aditi`, where the
    /// avatar stands on land it may build on): the same against the grid's
    /// own kills and its own item. The item stays in the avatar's Objects
    /// folder, and a copy of it in its Trash.
    #[sl_e2e::stage_test]
    fn a_prim_is_taken_and_rezzed_again_on_a_live_grid() -> Result<(), TestError> {
        StageBuilder::new("take_live")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::LiveGrid("a grid's own kill and its own item"))
            .run(a_prim_is_taken_and_rezzed_again)?;
        Ok(())
    }

    /// The name the edit test gives its prim.
    const EDITED: &str = "Edited By A Viewer";

    /// A side no grid lets a prim have, in metres, as it is typed.
    const TOO_LARGE: &str = "1000";

    /// The side a rezzed prim has, as the Build window writes it.
    const REZZED_SIDE: &str = "0.500";

    /// The text of a numeric field of the Build window's Object tab, as a
    /// number.
    async fn reading(field: &UiLocator) -> Result<f32, BodyError> {
        match field.value().await? {
            Some(NodeValue::Number(number)) => Ok(number),
            Some(NodeValue::Text(text)) => text
                .parse::<f32>()
                .map_err(|error| format!("the field reads {text:?}: {error}").into()),
            other => Err(format!("the field holds {other:?}, not a number").into()),
        }
    }

    /// Wait until the numeric field `field` reads `wanted` to the centimetre.
    async fn reads(field: &UiLocator, wanted: f32, what: &str) -> Result<(), BodyError> {
        let waited = tokio::time::timeout(WAIT, async {
            loop {
                if let Ok(read) = reading(field).await
                    && (read - wanted).abs() < 0.01
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await;
        if waited.is_err() {
            let read = field.value().await?;
            return Err(format!("{what}: the field reads {read:?}, not {wanted}").into());
        }
        Ok(())
    }

    /// Wait until the object `prim` names is drawn as `wanted` says.
    async fn drawn(
        prim: &sl_viewer_driver::WorldHandle,
        wanted: impl Fn(&WorldNode) -> bool + Send + Sync,
        what: &str,
    ) -> Result<(), BodyError> {
        let waited = tokio::time::timeout(WAIT, async {
            loop {
                if let Ok(node) = prim.node().await
                    && wanted(&node)
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await;
        if waited.is_err() {
            let node = prim.node().await?;
            return Err(format!(
                "{what}: the prim is drawn at {:?}, {:?} large",
                node.position, node.scale
            )
            .into());
        }
        Ok(())
    }

    /// Rez a prim and name it; type a side no grid takes into the Build
    /// window and read back the grid's largest; type a place the grid refuses
    /// and read back where the prim stands; move it, and step back out of the
    /// move and forward again; and, where the grid sends an object out of the
    /// world back to its owner, type such a place and find the prim gone and
    /// its item in the inventory.
    async fn an_edit_reads_what_the_grid_kept(
        stage: &Stage,
        like: ImitatedGrid,
    ) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        arrived(alpha).await?;
        let (build, _spot) = rez_a_prim(stage, alpha).await?;
        let name = run_name(stage, EDITED)?;
        let field = build.test_id("build-name:field");
        let _live = alpha.expect(&field).timeout(WAIT).to_be_enabled().await?;
        let selected = alpha.selection().await?;
        let [prim] = selected.as_slice() else {
            return Err(format!("the rez left {selected:?} selected").into());
        };
        let prim_id = prim.full_id;
        let _typed = field.fill(&name).await?;
        field.press("Enter").await?;
        let _kept = alpha
            .expect(&field)
            .timeout(WAIT)
            .to_have_text(&name)
            .await?;
        let _object = build
            .get(Locator::role(Role::Tab).name_key("build-tab-object"))
            .click()
            .await?;
        let policy = like.edit_policy();
        let this_prim = || alpha.world().locator(WorldLocator::full_id(prim_id));

        // A side of a kilometre: the grid keeps its own largest, and says so
        // in the update it answers a resize with.
        let side = build.test_id("build-size-x:field");
        reads(&side, 0.5, "the side a prim is rezzed with").await?;
        let _typed = side.fill(TOO_LARGE).await?;
        side.press("Enter").await?;
        reads(&side, policy.largest_prim_m, "a side of a kilometre").await?;
        // The window shows a resize the moment it is typed, and OpenSim's
        // largest is the viewer's own: what says the grid kept it is the prim
        // as the grid sent it again.
        drawn(
            &this_prim(),
            |node| {
                node.scale
                    .is_some_and(|scale| (scale[0] - policy.largest_prim_m).abs() < 0.01)
            },
            "a side of a kilometre",
        )
        .await?;
        let _typed = side.fill(REZZED_SIDE).await?;
        side.press("Enter").await?;
        reads(&side, 0.5, "the side it was rezzed with").await?;

        // A place the grid refuses: under the ground on Second Life, off the
        // region's edge on OpenSim. The prim stays, and the grid sends it
        // again — which has to put it back in the window and in the world.
        let (east, up) = (
            build.test_id("build-pos-x:field"),
            build.test_id("build-pos-z:field"),
        );
        let stood = [reading(&east).await?, reading(&up).await?];
        let (refused, back, what) = match like {
            ImitatedGrid::SecondLife => (&up, stood[1], "a move under the ground"),
            ImitatedGrid::OpenSim => (&east, stood[0], "a move off the region's edge"),
        };
        let _typed = refused
            .fill(match like {
                ImitatedGrid::SecondLife => "-50",
                ImitatedGrid::OpenSim => "-10",
            })
            .await?;
        refused.press("Enter").await?;
        reads(refused, back, what).await?;
        drawn(
            &this_prim(),
            |node| {
                node.position.is_some_and(|at| {
                    (at[0] - stood[0]).abs() < 0.05 && (at[2] - stood[1]).abs() < 0.05
                })
            },
            what,
        )
        .await?;

        // A move the grid takes, and a step back out of it: the undo is the
        // grid's, which sends the prim again where it stood before. A chord
        // typed into a text field is the field's, so the focus goes to a tab
        // first.
        let raised = stood[1] + 1.0;
        let _typed = up.fill(&format!("{raised:.3}")).await?;
        up.press("Enter").await?;
        reads(&up, raised, "a move a metre up").await?;
        let _tab = build
            .get(Locator::role(Role::Tab).name_key("build-tab-object"))
            .click()
            .await?;
        alpha.press("Ctrl+Z").await?;
        reads(&up, stood[1], "an undo of the move").await?;
        alpha.press("Ctrl+Y").await?;
        reads(&up, raised, "a redo of it").await?;

        if like == ImitatedGrid::OpenSim {
            // OpenSim keeps an object wherever else it is sent. The click
            // that selected the prim left the world the keyboard, and Delete
            // takes what is selected.
            alpha.press("Escape").await?;
            alpha.press("Delete").await?;
            let _gone = alpha
                .expect_world(&this_prim())
                .timeout(SETTLE)
                .to_be_detached()
                .await?;
            return Ok(());
        }

        // Off the region's edge, where no region is: Second Life sends the
        // prim back to its owner's Lost And Found.
        let _typed = east.fill("-10").await?;
        east.press("Enter").await?;
        let _gone = alpha
            .expect_world(&this_prim())
            .timeout(SETTLE)
            .to_be_detached()
            .await?;
        alpha.press("Escape").await?;
        alpha.press("Escape").await?;
        alpha.press("Ctrl+B").await?;
        let inventory = alpha.ui().window("inventory");
        if !inventory.is_visible().await? {
            alpha.press("Ctrl+I").await?;
            let _shown = alpha.expect(&inventory).to_be_visible().await?;
        }
        let search = inventory.test_id("inventory:search").role(Role::Textbox);
        let _searched = search.fill(&name).await?;
        let row = inventory
            .get(Locator::role(Role::TreeItem).named(&name))
            .timeout(WAIT);
        let _filed = alpha.expect(&row).timeout(WAIT).to_be_visible().await?;
        Ok(())
    }

    /// **An edit a grid does not take as sent, on each fake flavour**: a side
    /// of a kilometre reads Second Life's 64 m or OpenSim's 256 m once the
    /// grid has answered; a move the grid refuses — under the ground on one,
    /// off the edge on the other — is put back in the Build window and in the
    /// world by the update the grid answers it with; Ctrl+Z puts a moved
    /// prim back where it stood and Ctrl+Y where it was moved to; and on
    /// Second Life a prim sent off the region's edge leaves the world and its
    /// item shows in the inventory window.
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn an_edit_reads_what_the_grid_kept_on_each_fake_flavour(
        flavour: ImitatedGrid,
    ) -> Result<(), TestError> {
        let name = &sl_e2e::flavoured("edit", flavour);
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::Content("the stock scene's unnamed box, to rez on"))
            .configure_grid(move |grid| grid.imitates(flavour))
            .run(async move |stage: &Stage| {
                an_edit_reads_what_the_grid_kept(stage, flavour).await
            })?;
        Ok(())
    }

    /// **An edit a grid does not take as sent, live**
    /// (`SL_E2E_GRID=opensim|aditi`, where the avatar stands on land it may
    /// build on): the same against the grid's own limits and its own
    /// refusals. On Second Life the prim ends in the avatar's Lost And Found.
    #[sl_e2e::stage_test]
    fn an_edit_reads_what_the_grid_kept_on_a_live_grid() -> Result<(), TestError> {
        StageBuilder::new("edit_live")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::LiveGrid("a grid's own limits and its own refusals"))
            .run(async |stage: &Stage| {
                let like = if stage.on_grid() == Grid::Aditi {
                    ImitatedGrid::SecondLife
                } else {
                    ImitatedGrid::OpenSim
                };
                an_edit_reads_what_the_grid_kept(stage, like).await
            })?;
        Ok(())
    }
    /// The names the link test gives its two prims.
    const LINKED: [&str; 2] = ["Link Root", "Link Far"];

    /// How far above the first the second prim is moved, in metres: further
    /// than Second Life links.
    const TOO_FAR_M: f32 = 100.0;

    /// What Second Life's refusal says, in the grid's own words.
    const TOO_FAR_APART: &str = "pieces are too far apart";

    /// Rez and name a prim with the Build window open, and return its id: a
    /// grid that does not answer a rename leaves the viewer's world without
    /// the name to find it by.
    async fn rez_named(
        stage: &Stage,
        alpha: &Viewer,
        build: &UiLocator,
        on: Option<sl_proto::Uuid>,
        name: &str,
    ) -> Result<sl_proto::Uuid, BodyError> {
        let _spot = place_a_prim(stage, alpha, build, on).await?;
        let name = run_name(stage, name)?;
        let field = build.test_id("build-name:field");
        let _live = alpha.expect(&field).timeout(WAIT).to_be_enabled().await?;
        let selected = alpha.selection().await?;
        let [prim] = selected.as_slice() else {
            return Err(format!("the rez left {selected:?} selected").into());
        };
        let _typed = field.fill(&name).await?;
        field.press("Enter").await?;
        let _kept = alpha
            .expect(&field)
            .timeout(WAIT)
            .to_have_text(&name)
            .await?;
        Ok(prim.full_id)
    }

    /// Rez two prims, move the second a hundred metres up, select both and
    /// link them with the Build menu's chord. Second Life refuses and the
    /// viewer shows the grid's words with both prims still free; OpenSim
    /// links them and the viewer draws one hanging off the other.
    async fn a_link_too_far_apart(stage: &Stage, like: ImitatedGrid) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        arrived(alpha).await?;
        sweep_leftovers(stage, alpha).await?;
        alpha.press("Ctrl+B").await?;
        let build = alpha.ui().window("build-tools");
        let [near, far] = LINKED;
        // A prim a grid leaves unnamed in the viewer's world is a second
        // "Object": the stock box is found by its id from here on.
        let stock = if stage.on_grid() == Grid::Fake {
            Some(alpha.world().object_named(UNNAMED).node().await?.full_id)
        } else {
            None
        };
        let near = rez_named(stage, alpha, &build, stock, near).await?;
        // The second stands on the first on a live grid: ground that takes
        // one click is not ground that takes two, with whatever grows there.
        let far = rez_named(stage, alpha, &build, stock.or(Some(near)), far).await?;
        let prim = |id: sl_proto::Uuid| alpha.world().locator(WorldLocator::full_id(id));

        // The second prim is the one selected: up it goes.
        let object_tab = build.get(Locator::role(Role::Tab).name_key("build-tab-object"));
        let _object = object_tab.click().await?;
        let up = build.test_id("build-pos-z:field");
        let raised = reading(&up).await? + TOO_FAR_M;
        let _typed = up.fill(&format!("{raised:.3}")).await?;
        up.press("Enter").await?;
        reads(&up, raised, "a move a hundred metres up").await?;

        // The first joins the selection and leads it, so it is the root a
        // link names. A chord typed into a text field is the field's.
        // The camera has to come round to it first, which on a live grid
        // takes longer than an action's own patience.
        let _added = prim(near).timeout(SETTLE).shift_select().await?;
        let selected = alpha.selection().await?;
        if selected.len() != 2 {
            return Err(format!("both prims are to be selected: {selected:?}").into());
        }
        let _tab = object_tab.click().await?;
        alpha.press("Ctrl+L").await?;

        let linked = async || -> Result<bool, BodyError> {
            let near = prim(near).node().await?;
            let far = prim(far).node().await?;
            Ok(near.parent.is_some() || far.parent.is_some())
        };
        match like {
            ImitatedGrid::SecondLife => {
                let told = tokio::time::timeout(WAIT, async {
                    loop {
                        if let Ok(shown) = alpha.notifications().await
                            && shown
                                .iter()
                                .any(|notification| notification.text.contains(TOO_FAR_APART))
                        {
                            return;
                        }
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                })
                .await;
                if told.is_err() {
                    let shown = alpha.notifications().await?;
                    return Err(format!(
                        "the grid's refusal was never shown; the notifications are {shown:?}"
                    )
                    .into());
                }
                if linked().await? {
                    return Err("a link the grid refused is drawn as a linkset".into());
                }
            }
            ImitatedGrid::OpenSim => {
                let taken = tokio::time::timeout(WAIT, async {
                    loop {
                        if matches!(linked().await, Ok(true)) {
                            return;
                        }
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                })
                .await;
                if taken.is_err() {
                    return Err("a link a hundred metres long was never drawn".into());
                }
            }
        }

        // Each goes by its own pie — the first takes the second with it
        // where they are one linkset now. The Delete key would do for both
        // at once, but only while they are still selected, the world has
        // the keyboard and the inventory has shown the viewer a Trash — and
        // an Escape pressed first to be sure of the second undoes the
        // first.
        for id in [near, far] {
            let this = prim(id).timeout(SETTLE);
            if this.count().await? == 0 {
                continue;
            }
            pie(alpha, &this, &DELETE).await?;
            let _gone = alpha
                .expect_world(&this)
                .timeout(SETTLE)
                .to_be_detached()
                .await?;
        }
        Ok(())
    }

    /// **A link of prims a hundred metres apart, on each fake flavour**: the
    /// Second-Life flavour refuses it with `LinkFailed`, an alert the viewer
    /// has no template for and shows in the grid's own words, and the prims
    /// stay free; the OpenSim flavour links them.
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn a_link_too_far_apart_on_each_fake_flavour(flavour: ImitatedGrid) -> Result<(), TestError> {
        let name = &sl_e2e::flavoured("link", flavour);
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::Content("the stock scene's unnamed box, to rez on"))
            .configure_grid(move |grid| grid.imitates(flavour))
            .run(async move |stage: &Stage| a_link_too_far_apart(stage, flavour).await)?;
        Ok(())
    }

    /// **A link of prims a hundred metres apart, live**
    /// (`SL_E2E_GRID=opensim|aditi`, where the avatar stands on land it may
    /// build on): the same against the grid's own refusal, or its own link.
    #[sl_e2e::stage_test]
    fn a_link_too_far_apart_on_a_live_grid() -> Result<(), TestError> {
        StageBuilder::new("link_live")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::LiveGrid("a grid's own refusal of a link"))
            .run(async |stage: &Stage| {
                let like = if stage.on_grid() == Grid::Aditi {
                    ImitatedGrid::SecondLife
                } else {
                    ImitatedGrid::OpenSim
                };
                a_link_too_far_apart(stage, like).await
            })?;
        Ok(())
    }

    /// The name the contents test gives its prim.
    const HOLDER: &str = "Holds A Script";

    /// What both grids call a script made new in a prim, as the viewer asks.
    pub(crate) const NEW_SCRIPT: &str = "New Script";

    /// What both grids call the second of that name.
    const SECOND_SCRIPT: &str = "New Script 1";

    /// What a row whose item is being added says after its name
    /// (`build-content-state-adding`).
    const ADDING: &str = "adding";

    /// What a row whose item is being removed says after its name
    /// (`build-content-state-deleting`).
    const DELETING: &str = "deleting";

    /// How long the fake-grid stage's sessions wait for a prim's listing
    /// before giving it up, instead of their default minute: the fake grid
    /// answers at once, and the one listing this stage waits out is withheld
    /// on purpose. Three seconds still leaves a loaded machine room to
    /// deliver the listings that are answered.
    const LISTING_GRACE: Duration = Duration::from_secs(3);

    /// How long a listing nobody answers is waited for before the viewer is
    /// held to having given up: the session drops the request once
    /// [`LISTING_GRACE`] has passed, and the rest is room for a loaded machine.
    const UNANSWERED_LISTING: Duration = Duration::from_secs(40);

    /// Rez a prim, make two scripts in it from the Content tab and remove
    /// the second: the rows are the grid's listing, under the grid's names.
    /// On the fake grid the prim is then lost behind the viewer's back and a
    /// third script made, which nothing answers: the row that says it is
    /// being added goes, and the listing the grid last gave stays.
    async fn a_prims_contents_follow_the_grid(
        stage: &Stage,
        like: ImitatedGrid,
    ) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        arrived(alpha).await?;
        sweep_leftovers(stage, alpha).await?;
        alpha.press("Ctrl+B").await?;
        let build = alpha.ui().window("build-tools");
        let fake = stage.on_grid() == Grid::Fake;
        let stock = if fake {
            Some(alpha.world().object_named(UNNAMED).node().await?.full_id)
        } else {
            None
        };
        let prim_id = rez_named(stage, alpha, &build, stock, HOLDER).await?;
        let selected = alpha.selection().await?;
        let [prim] = selected.as_slice() else {
            return Err(format!("the rez left {selected:?} selected").into());
        };
        let local_id = prim.local_id;
        let _content = build
            .get(Locator::role(Role::Tab).name_key("build-tab-content"))
            .click()
            .await?;
        // By what a row's name has in it: a row is called what its cells
        // say, and one whose change is on its way says so after its name.
        let row = |name: &str| build.get(Locator::role(Role::ListItem).name_containing(name));
        let adding = build.get(Locator::role(Role::ListItem).name_containing(ADDING));
        let deleting = build.get(Locator::role(Role::ListItem).name_containing(DELETING));
        let new_script = build.test_id("contents-button:build-content-new-script");

        // A script: its row settles under the name the grid lists it by.
        let _made = new_script.click().await?;
        let _listed = alpha
            .expect(&row(NEW_SCRIPT))
            .timeout(WAIT)
            .to_be_visible()
            .await?;
        // A second of the same name is numbered by the grid, not by the
        // viewer, which asked for `New Script` again.
        let _made = new_script.click().await?;
        let _numbered = alpha
            .expect(&row(SECOND_SCRIPT))
            .timeout(WAIT)
            .to_be_visible()
            .await?;
        let _settled = alpha.expect(&adding).timeout(WAIT).to_be_hidden().await?;

        // Removed: the row goes when the grid's listing no longer has it.
        let _picked = row(SECOND_SCRIPT).click().await?;
        let _removed = build
            .test_id("contents-button:build-content-remove")
            .click()
            .await?;
        let _gone = alpha
            .expect(&row(SECOND_SCRIPT))
            .timeout(WAIT)
            .to_be_hidden()
            .await?;
        let _settled = alpha.expect(&deleting).timeout(WAIT).to_be_hidden().await?;
        let _kept = alpha.expect(&row(NEW_SCRIPT)).to_be_visible().await?;

        let this_prim = alpha
            .world()
            .locator(WorldLocator::full_id(prim_id))
            .timeout(SETTLE);
        if !fake {
            // Nothing to lose the prim behind the viewer's back with.
            alpha.press("Escape").await?;
            alpha.press("Escape").await?;
            alpha.press("Ctrl+B").await?;
            pie(alpha, &this_prim, &DELETE).await?;
            let _deleted = alpha
                .expect_world(&this_prim)
                .timeout(SETTLE)
                .to_be_detached()
                .await?;
            return Ok(());
        }

        if like == ImitatedGrid::SecondLife {
            a_scripts_experience_survives_a_save(stage, alpha, &build, prim_id, local_id).await?;
        }

        // The grid loses the prim and tells nobody. A script made now is
        // answered by nothing — not the write, and not the listing asked
        // for after it, over either road.
        stage
            .agent("Alpha")
            .await?
            .with_world(|world, _sim| {
                world
                    .objects
                    .retain(|object| object.local_id != RegionLocalObjectId(local_id));
            })
            .await;
        let _made = new_script.click().await?;
        let _in_flight = alpha.expect(&adding).timeout(WAIT).to_be_visible().await?;
        let _given_up = alpha
            .expect(&adding)
            .timeout(UNANSWERED_LISTING)
            .to_be_hidden()
            .await?;
        let _still = alpha.expect(&row(NEW_SCRIPT)).to_be_visible().await?;
        let _no_second = alpha.expect(&row(SECOND_SCRIPT)).to_be_hidden().await?;
        Ok(())
    }

    /// The experience the fake grid is told the script is under.
    const EXPERIENCE: u128 = 0xE4BE_71E4_CE00_0000_0000_0000_0000_0001;

    /// With one script in the prim, the grid is told it was compiled under
    /// an experience; the script is opened from the Content tab, the editor
    /// says which experience, and its save names it again — a save that named
    /// none would take the script out of it.
    async fn a_scripts_experience_survives_a_save(
        stage: &Stage,
        alpha: &Viewer,
        build: &UiLocator,
        prim_id: sl_proto::Uuid,
        local_id: u32,
    ) -> Result<(), BodyError> {
        let experience = sl_proto::ExperienceKey::from(sl_proto::Uuid::from_u128(EXPERIENCE));
        let agent = stage.agent("Alpha").await?;
        let script = agent
            .with_world(|world, _sim| {
                let contents = world.objects.contents_mut(RegionLocalObjectId(local_id))?;
                let script = contents.items.first()?.item_id;
                let _previous = contents.experiences.insert(script, experience);
                Some(script)
            })
            .await
            .ok_or("the grid holds no script in the prim")?;

        let row = build.get(Locator::role(Role::ListItem).name_containing(NEW_SCRIPT));
        let _opened = row.double_click().await?;
        let editor = alpha
            .ui()
            .window(&format!("script-editor#{prim_id}/{}", script.uuid()));
        let line = editor.get(Locator::role(Role::Text).name_containing(experience.to_string()));
        let _said = alpha.expect(&line).timeout(WAIT).to_be_visible().await?;

        let mut heard = agent.events();
        let _saved = editor
            .get(Locator::role(Role::Button).name_key("script-save"))
            .click()
            .await?;
        let named = tokio::time::timeout(WAIT, async {
            loop {
                match heard.recv().await {
                    Ok(ServerEvent::CapsAssetUploaded { metadata, .. }) => {
                        if let sl_proto::CapsUploadMetadata::UpdateScriptTask(request) = *metadata {
                            return Ok(request.experience);
                        }
                    }
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(error) => return Err(error),
                }
            }
        })
        .await;
        match named {
            Ok(Ok(Some(named))) if named == experience => {}
            Ok(Ok(named)) => {
                return Err(format!("the save named the experience {named:?}").into());
            }
            Ok(Err(error)) => return Err(format!("the grid's event stream: {error}").into()),
            Err(_elapsed) => return Err("the grid never heard the save".into()),
        }
        // The grid hearing the save is not the viewer hearing back: until the
        // upload's reply lands the source is still unsaved, and a close asks
        // whether to save it instead of closing.
        let saved = editor.get(Locator::role(Role::Text).name_key("script-status-saved"));
        let _landed = alpha.expect(&saved).timeout(WAIT).to_be_visible().await?;
        let _closed = editor.test_id("floater-button:close").click().await?;
        let _gone = alpha.expect(&editor).timeout(WAIT).to_be_hidden().await?;
        Ok(())
    }

    /// **A prim's contents on each fake flavour**: listed over the
    /// capability on the Second-Life flavour and over UDP on the OpenSim one,
    /// a new script shows under the grid's name for it and a second as
    /// `New Script 1`, a removed one goes, and a script made in a prim the
    /// grid no longer has — a write and a listing nothing answers — leaves
    /// the Content tab showing what the grid last listed. On the Second-Life
    /// flavour, which has experiences, the script editor says which one a
    /// script is under and its save names it again.
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn a_prims_contents_follow_the_grid_on_each_fake_flavour(
        flavour: ImitatedGrid,
    ) -> Result<(), TestError> {
        let name = &sl_e2e::flavoured("contents", flavour);
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::Content("the stock scene's unnamed box, to rez on"))
            .configure_grid(move |grid| grid.imitates(flavour))
            .fake_task_inventory_reply_grace(LISTING_GRACE)
            .run(async move |stage: &Stage| {
                a_prims_contents_follow_the_grid(stage, flavour).await
            })?;
        Ok(())
    }

    /// **A prim's contents, live** (`SL_E2E_GRID=opensim|aditi`, where the
    /// avatar stands on land it may build on): the same rows against the
    /// grid's own listing, without the write nothing answers.
    #[sl_e2e::stage_test]
    fn a_prims_contents_follow_the_grid_on_a_live_grid() -> Result<(), TestError> {
        StageBuilder::new("contents_live")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::LiveGrid("a grid's own listing of a prim's contents"))
            .run(async |stage: &Stage| {
                let like = if stage.on_grid() == Grid::Aditi {
                    ImitatedGrid::SecondLife
                } else {
                    ImitatedGrid::OpenSim
                };
                a_prims_contents_follow_the_grid(stage, like).await
            })?;
        Ok(())
    }

    /// With the Build window open on the selected prim, make a new script in
    /// it from the Content tab, open it, replace its text with `source` in
    /// the script editor and save it. The editor is left open on it, its
    /// window named [`NEW_SCRIPT`]; the save's outcome is not waited for.
    pub(crate) async fn write_a_script(
        alpha: &Viewer,
        build: &UiLocator,
        source: &str,
    ) -> Result<(), BodyError> {
        let row = add_a_new_script(alpha, build).await?;
        let _opened = row.double_click().await?;
        let body = alpha.ui().test_id("script-body:field");
        let _shown = alpha.expect(&body).timeout(WAIT).to_be_visible().await?;
        // Typed two frames to a character, so a long script takes a while.
        let _typed = body.timeout(TYPING).fill(source).await?;
        let _saved = alpha.ui().button_key("script-save").click().await?;
        Ok(())
    }

    /// With the Build window open on the selected prim, make a new script in
    /// it from the Content tab, and return its row once the grid has it.
    pub(crate) async fn add_a_new_script(
        alpha: &Viewer,
        build: &UiLocator,
    ) -> Result<UiLocator, BodyError> {
        let _content = build
            .get(Locator::role(Role::Tab).name_key("build-tab-content"))
            .click()
            .await?;
        let row = build.get(Locator::role(Role::ListItem).name_containing(NEW_SCRIPT));
        let _made = build
            .test_id("contents-button:build-content-new-script")
            .click()
            .await?;
        let _listed = alpha.expect(&row).timeout(WAIT).to_be_visible().await?;
        // A row whose script is still on its way opens nothing.
        let adding = build.get(Locator::role(Role::ListItem).name_containing(ADDING));
        let _settled = alpha.expect(&adding).timeout(WAIT).to_be_hidden().await?;
        Ok(row)
    }

    /// How long [`write_a_script`] gives the typing of a script.
    const TYPING: Duration = Duration::from_secs(600);

    /// The script editor [`write_a_script`] leaves open.
    pub(crate) fn the_new_script_editor(alpha: &Viewer) -> UiLocator {
        alpha
            .ui()
            .locator(Locator::role(Role::Window).named(NEW_SCRIPT))
    }

    /// The name the run-time error test gives its prim.
    const FAULTY: &str = "Divides By Zero";

    /// A script that divides by zero as it starts: the zero is the prim's
    /// empty description, so no compiler folds the division away. One line,
    /// as [`MISSING_EXPRESSION`], since the fill types it key by key into an
    /// editor that indents each new line itself, and an `Enter` with the
    /// completion list open accepts the completion.
    const DIVIDES_BY_ZERO: &str = "default { state_entry() { integer zero = \
                                   (integer)llGetObjectDesc(); llOwnerSay((string)(1 / zero)); } }";

    /// **A run-time error, live** (`SL_E2E_GRID=opensim|aditi`, where the
    /// avatar stands on land it may build on): a prim's new script is
    /// replaced in the script editor with one that divides by zero, and the
    /// grid's report of the fault opens the Script Errors window on the
    /// grid's own words (`book/src/gridspec/lsl.md` § Run-time errors) —
    /// Second Life's `Math Error`, OpenSim's division by zero.
    #[sl_e2e::stage_test]
    fn a_scripts_fault_opens_the_script_errors_window_on_a_live_grid() -> Result<(), TestError> {
        StageBuilder::new("script_fault_live")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::LiveGrid("a grid's own run-time error"))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                arrived(alpha).await?;
                sweep_leftovers(stage, alpha).await?;
                alpha.press("Ctrl+B").await?;
                let build = alpha.ui().window("build-tools");
                let prim_id = rez_named(stage, alpha, &build, None, FAULTY).await?;
                write_a_script(alpha, &build, DIVIDES_BY_ZERO).await?;

                let words = if stage.on_grid() == Grid::Aditi {
                    "Math Error"
                } else {
                    // Of OpenSim 0.9.3.1; before, "Division by Zero".
                    "divided by zero"
                };
                let window = alpha.ui().window("script-errors");
                let _opened = alpha.expect(&window).timeout(WAIT).to_be_visible().await?;
                let line =
                    window.get(Locator::test_id("script-errors-line").name_containing(words));
                let _reported = alpha.expect(&line).timeout(WAIT).to_be_visible().await?;
                let tab = window.get(Locator::role(Role::Tab).name_containing(FAULTY));
                let _tabbed = alpha.expect(&tab).timeout(WAIT).to_be_visible().await?;

                // Both windows stand between the camera and the prim.
                let _closed = window.button_key("floater-chrome-close").click().await?;
                let editor = the_new_script_editor(alpha);
                let _closed = editor.button_key("floater-chrome-close").click().await?;
                let _gone = alpha.expect(&editor).timeout(WAIT).to_be_hidden().await?;
                alpha.press("Escape").await?;
                alpha.press("Escape").await?;
                alpha.press("Ctrl+B").await?;
                let this_prim = alpha
                    .world()
                    .locator(WorldLocator::full_id(prim_id))
                    .timeout(SETTLE);
                pie(alpha, &this_prim, &DELETE).await?;
                let _deleted = alpha
                    .expect_world(&this_prim)
                    .timeout(SETTLE)
                    .to_be_detached()
                    .await?;
                Ok(())
            })?;
        Ok(())
    }

    /// The name the compile test gives its prim.
    const COMPILED: &str = "Compiles On Save";

    /// A script missing an expression: the `;` at column 39 is where both
    /// grids place the fault. One line, because the editor types what a
    /// person types — an `Enter` with the completion list open accepts the
    /// completion — and indents each new line itself.
    const MISSING_EXPRESSION: &str = "default { state_entry() { integer x = ; } }";

    /// A script that compiles.
    const COMPILES: &str = "default { state_entry() { } }";

    /// A prim's new script is saved from the editor with a missing
    /// expression: the grid's compile refuses it, the editor says the compile
    /// failed and lists the error at line 1, column 39; saved again fixed, it
    /// says saved and lists nothing (`book/src/gridspec/lsl.md` § Compiling).
    async fn a_failed_compile_is_listed_in_the_editor(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        arrived(alpha).await?;
        sweep_leftovers(stage, alpha).await?;
        alpha.press("Ctrl+B").await?;
        let build = alpha.ui().window("build-tools");
        let stock = Some(alpha.world().object_named(UNNAMED).node().await?.full_id);
        let _prim_id = rez_named(stage, alpha, &build, stock, COMPILED).await?;
        let _content = build
            .get(Locator::role(Role::Tab).name_key("build-tab-content"))
            .click()
            .await?;
        let row = build.get(Locator::role(Role::ListItem).name_containing(NEW_SCRIPT));
        let _made = build
            .test_id("contents-button:build-content-new-script")
            .click()
            .await?;
        let _listed = alpha.expect(&row).timeout(WAIT).to_be_visible().await?;
        let adding = build.get(Locator::role(Role::ListItem).name_containing(ADDING));
        let _settled = alpha.expect(&adding).timeout(WAIT).to_be_hidden().await?;
        let _opened = row.double_click().await?;
        let editor = alpha
            .ui()
            .locator(Locator::role(Role::Window).named(NEW_SCRIPT));
        let body = editor.test_id("script-body:field");
        let _shown = alpha.expect(&body).timeout(WAIT).to_be_visible().await?;

        let _typed = body.fill(MISSING_EXPRESSION).await?;
        let _saved = editor.button_key("script-save").click().await?;
        let failed = editor.get(Locator::role(Role::Text).name_key("script-status-compile-failed"));
        let _failed = alpha.expect(&failed).timeout(WAIT).to_be_visible().await?;
        // The row is the compiler's message after the position.
        let error = editor.get(Locator::role(Role::Text).name_containing("expected an expression"));
        let _listed = alpha.expect(&error).timeout(WAIT).to_be_visible().await?;
        // Without the isolation marks Fluent puts around each placeable.
        let said: String = error
            .text()
            .await?
            .unwrap_or_default()
            .chars()
            .filter(|character| !matches!(character, '\u{2068}' | '\u{2069}'))
            .collect();
        if !said.starts_with("Line 1, column 39: ") {
            return Err(format!("the error is listed as {said:?}").into());
        }

        let _typed = body.fill(COMPILES).await?;
        let _saved = editor.button_key("script-save").click().await?;
        let saved = editor.get(Locator::role(Role::Text).name_key("script-status-saved"));
        let _saved = alpha.expect(&saved).timeout(WAIT).to_be_visible().await?;
        let _cleared = alpha.expect(&error).timeout(WAIT).to_be_hidden().await?;
        let _closed = editor.button_key("floater-chrome-close").click().await?;
        let _gone = alpha.expect(&editor).timeout(WAIT).to_be_hidden().await?;
        Ok(())
    }

    /// **A failed compile, on each fake flavour**: the fake grid compiles a
    /// save as the grid it imitates — Second Life's one error at the token
    /// its parser stood on, column in bytes; YEngine's at the fault, in
    /// characters — and the editor lists it at the same line and column.
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn a_failed_compile_is_listed_in_the_editor_on_each_fake_flavour(
        flavour: ImitatedGrid,
    ) -> Result<(), TestError> {
        let name = &sl_e2e::flavoured("compile", flavour);
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::Content("the stock scene's unnamed box, to rez on"))
            .configure_grid(move |grid| grid.imitates(flavour))
            .run(async |stage: &Stage| a_failed_compile_is_listed_in_the_editor(stage).await)?;
        Ok(())
    }

    // ---- Attachments ------------------------------------------------------

    /// The name the attachment test gives its prim.
    const WORN: &str = "Worn By The Viewer";

    /// Where the attachment test goes and comes back from: a region the
    /// world map finds by name. Mauve, where the aditi avatars build, has no
    /// neighbour on the map; Ahern is where the third aditi avatar stands.
    fn elsewhere(stage: &Stage, here: &str) -> &'static str {
        match stage.on_grid() {
            Grid::Aditi => "Ahern",
            Grid::OpenSim | Grid::Fake => {
                if here == "East Region" {
                    "Default Region"
                } else {
                    "East Region"
                }
            }
        }
    }

    /// The region `alpha` stands in, by name.
    async fn region_name(alpha: &Viewer) -> Result<String, BodyError> {
        alpha
            .agent()
            .await?
            .region
            .and_then(|region| region.name)
            .ok_or_else(|| "Alpha stands in no named region".into())
    }

    /// Teleport `alpha` to `region` from the world map and wait until it
    /// stands there.
    async fn teleport_by_map(alpha: &Viewer, region: &str) -> Result<(), BodyError> {
        let map = alpha.open_floater("worldmap").await?;
        let _typed = map
            .test_id("worldmap:search")
            .role(Role::Textbox)
            .fill(region)
            .await?;
        // The map searches on Enter, never as it is typed in.
        map.test_id("worldmap:search")
            .role(Role::Textbox)
            .press("Enter")
            .await?;
        let _picked = map
            .get(Locator::role(Role::ListItem).named(region))
            .timeout(WAIT)
            .click()
            .await?;
        let _asked = map
            .test_id("worldmap-button:teleport-selected")
            .click()
            .await?;
        let _arrived = alpha
            .expect_state(Probe::Agent)
            .at("/region/name")
            .timeout(SETTLE)
            .to_equal(json!(region))
            .await?;
        Ok(())
    }

    /// The attachments `alpha`'s own avatar is drawn wearing: the root of
    /// each, by full id.
    async fn worn_roots(alpha: &Viewer, me: sl_proto::Uuid) -> Result<Vec<WorldNode>, BodyError> {
        let mut nodes = alpha
            .world()
            .locator(WorldLocator::kind(WorldKind::Attachment))
            .nodes()
            .await?;
        nodes.retain(|node| node.worn_by == Some(me) && node.attachment_point.is_some());
        Ok(nodes)
    }

    /// Wait until `alpha`'s avatar is drawn wearing one object that `pick`
    /// chooses out of what it wears, and return it.
    async fn drawn_worn(
        alpha: &Viewer,
        me: sl_proto::Uuid,
        what: &str,
        pick: impl Fn(&WorldNode) -> bool,
    ) -> Result<WorldNode, BodyError> {
        let started = std::time::Instant::now();
        loop {
            let worn = worn_roots(alpha, me).await?;
            let picked: Vec<&WorldNode> = worn.iter().filter(|node| pick(node)).collect();
            if let [only] = picked.as_slice() {
                return Ok((*only).clone());
            }
            if started.elapsed() > SETTLE {
                return Err(format!(
                    "{what}: the avatar is drawn wearing {} matching object(s) of {}",
                    picked.len(),
                    worn.len()
                )
                .into());
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// Rez a prim, name it, take it, and wear it from the inventory window
    /// with Add; teleport away and back; and take it off again. Each time
    /// the avatar arrives the prim has to be drawn on it once — under the
    /// same full id and a new local id, as both grids re-send it
    /// ([[gridspec-attachments]]) — and the inventory's Worn tab has to list
    /// it; once it is taken off, neither.
    async fn a_worn_prim_follows_the_avatar(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        arrived(alpha).await?;
        let me = alpha
            .agent()
            .await?
            .agent_id
            .ok_or("Alpha has no agent id")?;
        let (build, _spot) = rez_a_prim(stage, alpha).await?;
        let name = run_name(stage, WORN)?;
        let field = build.test_id("build-name:field");
        let _live = alpha.expect(&field).timeout(WAIT).to_be_enabled().await?;
        let selected = alpha.selection().await?;
        let [prim] = selected.as_slice() else {
            return Err(format!("the rez left {selected:?} selected").into());
        };
        let prim_id = prim.full_id;
        let _typed = field.fill(&name).await?;
        field.press("Enter").await?;
        let _kept = alpha
            .expect(&field)
            .timeout(WAIT)
            .to_have_text(&name)
            .await?;
        alpha.press("Escape").await?;
        alpha.press("Escape").await?;
        let _cleared = alpha
            .expect_state(Probe::Selection)
            .to_equal(json!([]))
            .await?;
        alpha.press("Ctrl+B").await?;
        let _closed = alpha.expect(&build).to_be_hidden().await?;
        let rezzed = alpha
            .world()
            .locator(WorldLocator::full_id(prim_id))
            .timeout(WAIT);
        pie(alpha, &rezzed, &TAKE).await?;
        let _gone = alpha
            .expect_world(&rezzed)
            .timeout(SETTLE)
            .to_be_detached()
            .await?;

        let inventory = alpha.ui().window("inventory");
        if !inventory.is_visible().await? {
            alpha.press("Ctrl+I").await?;
            let _shown = alpha.expect(&inventory).to_be_visible().await?;
        }
        // A busy list holds the click until it has narrowed to the search.
        let search = inventory.test_id("inventory:search").role(Role::Textbox);
        let _searched = search.fill(&name).await?;
        let row = inventory
            .get(Locator::role(Role::TreeItem).named(&name))
            .timeout(WAIT);
        let _filed = alpha.expect(&row).timeout(WAIT).to_be_visible().await?;

        // Worn with Add, beside whatever the avatar already wears.
        let before: Vec<sl_proto::Uuid> = worn_roots(alpha, me)
            .await?
            .iter()
            .map(|node| node.full_id)
            .collect();
        let _menu = row.right_click().await?;
        let _added = alpha
            .ui()
            .locator(Locator::role(Role::MenuItem).name_key("menu-inv-add"))
            .timeout(WAIT)
            .click()
            .await?;
        let worn = drawn_worn(alpha, me, "after the wear", |node| {
            !before.contains(&node.full_id)
        })
        .await?;
        let worn_tab = inventory.get(Locator::role(Role::Tab).name_key("inventory-tab-worn"));
        let all_tab = inventory.get(Locator::role(Role::Tab).name_key("inventory-tab-everything"));
        let _tab = worn_tab.click().await?;
        let listed = inventory
            .get(Locator::role(Role::TreeItem).named(&name))
            .timeout(WAIT);
        let _listed = alpha.expect(&listed).timeout(WAIT).to_be_visible().await?;
        let _tab = all_tab.click().await?;

        // Away and back: drawn on the avatar each time, once, the same object.
        let home = region_name(alpha).await?;
        let mut last = worn;
        for region in [elsewhere(stage, &home).to_owned(), home] {
            teleport_by_map(alpha, &region).await?;
            let full_id = last.full_id;
            let arrived_worn = drawn_worn(alpha, me, &format!("in {region}"), |node| {
                node.full_id == full_id
            })
            .await?;
            if arrived_worn.local_id == last.local_id {
                return Err(format!(
                    "in {region} the attachment kept its local id {:?}: the grid's \
                     re-send under a new one was never read",
                    last.local_id
                )
                .into());
            }
            last = arrived_worn;
        }
        let _tab = worn_tab.click().await?;
        let _still = alpha.expect(&listed).timeout(WAIT).to_be_visible().await?;

        // Taken off from its row: gone from the avatar and from the tab.
        let _menu = listed.right_click().await?;
        let _off = alpha
            .ui()
            .locator(Locator::role(Role::MenuItem).name_key("menu-inv-detach-from-yourself"))
            .timeout(WAIT)
            .click()
            .await?;
        let off = alpha
            .world()
            .locator(WorldLocator::full_id(last.full_id))
            .timeout(SETTLE);
        let _detached = alpha
            .expect_world(&off)
            .timeout(SETTLE)
            .to_be_detached()
            .await?;
        let _unlisted = alpha.expect(&listed).timeout(WAIT).to_be_hidden().await?;
        let _tab = all_tab.click().await?;
        Ok(())
    }

    /// **An attachment follows the avatar, live** (`SL_E2E_GRID=opensim|aditi`):
    /// a prim taken and worn from the inventory stays drawn on the avatar, once
    /// and listed as worn, across a teleport away and back, and goes when it is
    /// taken off. The item stays in the avatar's Objects folder.
    #[sl_e2e::stage_test]
    fn a_worn_prim_follows_the_avatar_on_a_live_grid() -> Result<(), TestError> {
        StageBuilder::new("attachment_live")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::LiveGrid(
                "a grid's own attachments, re-sent under new local ids by a teleport",
            ))
            .run(a_worn_prim_follows_the_avatar)?;
        Ok(())
    }

    // ---- Reflection probes and mirrors ------------------------------------

    /// The setting that turns realtime mirrors on, which the viewer ships off.
    const RENDER_MIRRORS: &str = "render_mirrors";

    /// Turn realtime mirrors on in `alpha`: the viewer ships them off, as the
    /// reference does, and a mirror is then an ordinary probe.
    async fn mirrors_on(alpha: &Viewer) -> Result<(), BodyError> {
        let _on = alpha.set_setting(RENDER_MIRRORS, json!(true)).await?;
        Ok(())
    }

    /// The Build window's Reflection Probe checkbox.
    fn probe_checkbox(build: &UiLocator) -> UiLocator {
        build.get(Locator::role(Role::Checkbox).name_key("build-feature-probe"))
    }

    /// Make the selected prim a realtime mirror from the Features tab: tick
    /// Reflection Probe, answer the warning it raises with OK, and pick Mirror
    /// (Everything) — after which the volume type, a mirror's to fix, greys.
    async fn make_it_a_mirror(alpha: &Viewer, build: &UiLocator) -> Result<(), BodyError> {
        let _features = build
            .get(Locator::role(Role::Tab).name_key("build-tab-features"))
            .click()
            .await?;
        let probe = probe_checkbox(build);
        let _live = alpha.expect(&probe).timeout(WAIT).to_be_enabled().await?;
        // Not `check`: the tick waits for the answer to the warning.
        let _ticked = probe.click().await?;
        let _asked = alpha
            .expect_notification()
            .timeout(WAIT)
            .to_show("ReflectionProbeApplied")
            .await?;
        let _ok = alpha.ui().test_id("toast-button:OK").click().await?;
        let _probe = alpha.expect(&probe).timeout(WAIT).to_be_checked().await?;
        let update = build.test_id("build-probe-update:combo");
        let _offered = alpha.expect(&update).timeout(WAIT).to_be_enabled().await?;
        let _mirror = update
            .select_option(
                Locator::role(Role::ListItem).name_key("build-probe-update-dynamic-mirror"),
            )
            .await?;
        let _fixed = alpha
            .expect(&build.test_id("build-probe-volume:combo"))
            .timeout(WAIT)
            .to_be_disabled()
            .await?;
        Ok(())
    }

    /// How often the viewer has re-rendered the mirror `mirror`, which must be
    /// one it captures live.
    async fn captures_of(alpha: &Viewer, mirror: sl_proto::Uuid) -> Result<u64, BodyError> {
        let readout = alpha.mirrors().await?;
        if !readout.enabled {
            return Err("realtime mirrors are off".into());
        }
        readout
            .mirrors
            .iter()
            .find(|captured| captured.full_id == mirror)
            .map(|captured| captured.captures)
            .ok_or_else(|| format!("the mirror is not captured: {readout:?}").into())
    }

    /// Wait until the viewer captures the mirror `mirror` live: bound to a
    /// capture rig, and re-rendered again after it was first seen bound.
    async fn captured_live(alpha: &Viewer, mirror: sl_proto::Uuid) -> Result<(), BodyError> {
        let _bound = alpha
            .expect_state(Probe::Mirrors)
            .at("/mirrors/0/full_id")
            .timeout(WAIT)
            .to_equal(json!(mirror))
            .await?;
        let first = captures_of(alpha, mirror).await?;
        let rendered = tokio::time::timeout(WAIT, async {
            loop {
                if let Ok(now) = captures_of(alpha, mirror).await
                    && now > first
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await;
        rendered.map_err(|_elapsed| {
            format!("the mirror was bound but never re-rendered past {first} captures").into()
        })
    }

    /// What the fake grid holds of prim `local_id`: its reflection probe, its
    /// `PrimFlags` and its texture entry's faces.
    async fn grid_holds(
        stage: &Stage,
        local_id: u32,
    ) -> Result<
        (
            Option<sl_proto::ReflectionProbe>,
            u32,
            Vec<sl_proto::TextureFace>,
        ),
        BodyError,
    > {
        stage
            .agent("Alpha")
            .await?
            .with_world(|world, _sim| {
                world
                    .objects
                    .get(RegionLocalObjectId(local_id))
                    .map(|object| {
                        (
                            object.extra.reflection_probe,
                            object.update_flags,
                            // A box has six faces.
                            sl_proto::decode_texture_entry(&object.texture_entry, 6).faces,
                        )
                    })
            })
            .await
            .ok_or_else(|| "the grid holds no such prim".into())
    }

    /// Wait until the fake grid holds what `wanted` accepts of prim
    /// `local_id`.
    async fn grid_comes_to_hold(
        stage: &Stage,
        local_id: u32,
        what: &str,
        wanted: impl Fn(
            &(
                Option<sl_proto::ReflectionProbe>,
                u32,
                Vec<sl_proto::TextureFace>,
            ),
        ) -> bool
        + Send
        + Sync,
    ) -> Result<(), BodyError> {
        let held = tokio::time::timeout(WAIT, async {
            loop {
                if let Ok(held) = grid_holds(stage, local_id).await
                    && wanted(&held)
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await;
        if held.is_err() {
            let held = grid_holds(stage, local_id).await?;
            return Err(format!("{what}: the grid holds {held:?}").into());
        }
        Ok(())
    }

    /// Rez a prim and make it a realtime mirror from the Build window, then
    /// a plain prim again: the grid comes to hold a phantom, transparent box
    /// probe flagged a dynamic mirror, and the viewer captures it live; once
    /// unticked the grid holds no probe and the viewer captures nothing.
    async fn a_prim_is_made_a_mirror_and_back(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        arrived(alpha).await?;
        mirrors_on(alpha).await?;
        let (build, _spot) = rez_a_prim(stage, alpha).await?;
        let field = build.test_id("build-name:field");
        let _live = alpha.expect(&field).timeout(WAIT).to_be_enabled().await?;
        let selected = alpha.selection().await?;
        let [prim] = selected.as_slice() else {
            return Err(format!("the rez left {selected:?} selected").into());
        };
        let (prim_id, local_id) = (prim.full_id, prim.local_id);

        make_it_a_mirror(alpha, &build).await?;
        let mirror_flags = sl_proto::ReflectionProbeFlags::BOX_VOLUME
            | sl_proto::ReflectionProbeFlags::DYNAMIC
            | sl_proto::ReflectionProbeFlags::MIRROR;
        grid_comes_to_hold(stage, local_id, "a mirror made", |(probe, flags, faces)| {
            probe.is_some_and(|probe| probe.flags == mirror_flags)
                && flags & sl_proto::prim_flags::PHANTOM != 0
                && !faces.is_empty()
                && faces.iter().all(|face| face.color.get(3) == Some(&0))
        })
        .await?;
        captured_live(alpha, prim_id).await?;

        // A plain prim again, with no question asked.
        probe_checkbox(&build).uncheck().await?;
        grid_comes_to_hold(stage, local_id, "the probe taken off", |(probe, _, _)| {
            probe.is_none()
        })
        .await?;
        let _released = alpha
            .expect_state(Probe::Mirrors)
            .at("/mirrors")
            .timeout(WAIT)
            .to_be_absent()
            .await?;
        Ok(())
    }

    /// **A prim made a mirror and back, on the fake grid** (imitating Second
    /// Life): the Features tab's Reflection Probe checkbox asks first, then
    /// makes the prim a phantom, transparent box probe; Mirror (Everything)
    /// makes it a dynamic mirror the viewer re-renders every frame; and the
    /// checkbox unticked takes the probe off again.
    #[sl_e2e::stage_test]
    fn a_prim_is_made_a_mirror_and_back_on_the_fake_grid() -> Result<(), TestError> {
        StageBuilder::new("mirror_fake")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::Content("the stock scene's unnamed box, to rez on"))
            .needs(Need::GridControl)
            .configure_grid(|grid| grid.imitates(ImitatedGrid::SecondLife))
            .run(a_prim_is_made_a_mirror_and_back)?;
        Ok(())
    }

    /// How far to the camera's right of the avatar the mirror stands, metres.
    const MIRROR_ASIDE_M: f32 = 2.5;

    /// How far ahead of the avatar it stands, metres.
    const MIRROR_AHEAD_M: f32 = 3.0;

    /// The glass's thickness, width and height, metres.
    const GLASS_SIZE: [f32; 3] = [0.05, 2.5, 2.5];

    /// How far above the ground the glass's lower edge stands, metres.
    const GLASS_LIFT_M: f32 = 0.1;

    /// The side of the probe's box round the glass, metres.
    const PROBE_SIDE_M: f32 = 3.0;

    /// The side a fresh prim is rezzed with, metres.
    const FRESH_SIDE_M: f32 = 0.5;

    /// Type `value` into the Object tab field `field` and wait for it to read
    /// back.
    async fn type_into(build: &UiLocator, field: &str, value: f32) -> Result<(), BodyError> {
        let input = build.test_id(field);
        let _typed = input.fill(&format!("{value:.3}")).await?;
        input.press("Enter").await?;
        reads(&input, value, field).await
    }

    /// Size, turn and place the selected prim from the Object tab: `size` in
    /// metres, turned by the build window's Euler angles `turn_deg` (degrees
    /// about X, Y and Z, applied in that order), centred on `at`.
    pub(crate) async fn shape_and_place(
        build: &UiLocator,
        size: [f32; 3],
        turn_deg: [f32; 3],
        at: [f32; 3],
    ) -> Result<(), BodyError> {
        let _object = build
            .get(Locator::role(Role::Tab).name_key("build-tab-object"))
            .click()
            .await?;
        for (field, value) in [
            "build-size-x:field",
            "build-size-y:field",
            "build-size-z:field",
        ]
        .into_iter()
        .zip(size)
        {
            type_into(build, field, value).await?;
        }
        // Read back as the grid states it, which may be the same turn written
        // another way: only the write is checked here, the drawn mirror by
        // the probe and the screenshot.
        for (field, value) in [
            "build-rot-x:field",
            "build-rot-y:field",
            "build-rot-z:field",
        ]
        .into_iter()
        .zip(turn_deg)
        {
            let angle = build.test_id(field);
            let _typed = angle.fill(&format!("{value:.1}")).await?;
            angle.press("Enter").await?;
        }
        for (field, value) in [
            "build-pos-x:field",
            "build-pos-y:field",
            "build-pos-z:field",
        ]
        .into_iter()
        .zip(at)
        {
            type_into(build, field, value).await?;
        }
        Ok(())
    }

    /// Give the selected prim a new PBR material made a mirror finish — fully
    /// metallic, perfectly smooth — from the Texture tab.
    async fn polish(alpha: &Viewer, build: &UiLocator) -> Result<(), BodyError> {
        let _texture = build
            .get(Locator::role(Role::Tab).name_key("build-tab-texture"))
            .click()
            .await?;
        let _pbr = build
            .get(Locator::role(Role::Tab).name_key("build-tex-matmedia-pbr"))
            .click()
            .await?;
        let _new = build.test_id("build-pbr:build-pbr-new").click().await?;
        let _channel = build
            .get(Locator::role(Role::Radio).name_key("build-tex-pbrtype-metallic"))
            .click()
            .await?;
        let metallic = build.test_id("build-pbr-metallic-factor:field");
        let roughness = build.test_id("build-pbr-roughness-factor:field");
        // Live once the grid has put the new material on the faces.
        let _material = alpha
            .expect(&metallic)
            .timeout(WAIT)
            .to_be_enabled()
            .await?;
        for (field, value) in [(&metallic, "1"), (&roughness, "0")] {
            let _typed = field.fill(value).await?;
            field.press("Enter").await?;
        }
        reads(&metallic, 1.0, "the metallic factor").await?;
        reads(&roughness, 0.0, "the roughness factor").await
    }

    /// Name the selected prim `label` (with this run's stamp) on the General
    /// tab.
    pub(crate) async fn name_it(
        stage: &Stage,
        alpha: &Viewer,
        build: &UiLocator,
        label: &str,
    ) -> Result<String, BodyError> {
        let _general = build
            .get(Locator::role(Role::Tab).name_key("build-tab-general"))
            .click()
            .await?;
        let name = run_name(stage, label)?;
        let field = build.test_id("build-name:field");
        let _live = alpha.expect(&field).timeout(WAIT).to_be_enabled().await?;
        let _typed = field.fill(&name).await?;
        field.press("Enter").await?;
        let _kept = alpha
            .expect(&field)
            .timeout(WAIT)
            .to_have_text(&name)
            .await?;
        Ok(name)
    }

    /// The selected prim's full id, the one prim selected.
    pub(crate) async fn the_selected_prim(alpha: &Viewer) -> Result<sl_proto::Uuid, BodyError> {
        let selected = alpha.selection().await?;
        let [prim] = selected.as_slice() else {
            return Err(format!("{selected:?} is selected, not one prim").into());
        };
        Ok(prim.full_id)
    }

    /// A unit vector along `(x, y)`.
    fn unit(x: f32, y: f32) -> (f32, f32) {
        let length = x.hypot(y).max(0.001);
        (x / length, y / length)
    }

    /// Build a mirror beside the avatar — a polished pane, and round it a
    /// probe made a dynamic mirror — turned so the camera behind the avatar
    /// sees the avatar in it; wait until the viewer captures it live; and save
    /// a screenshot of the view, `mirror.png` among the viewer's artifacts.
    /// Both prims are deleted afterwards.
    async fn a_mirror_reflects_the_avatar(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        arrived(alpha).await?;
        mirrors_on(alpha).await?;
        let readout = alpha.agent().await?;
        let avatar = readout.position.ok_or("Alpha has no position")?;
        let eye = readout.camera_eye.ok_or("Alpha has no camera")?;
        let (ahead_x, ahead_y) = unit(avatar[0] - eye[0], avatar[1] - eye[1]);
        let centre = [
            avatar[0] + MIRROR_ASIDE_M * ahead_y + MIRROR_AHEAD_M * ahead_x,
            avatar[1] - MIRROR_ASIDE_M * ahead_x + MIRROR_AHEAD_M * ahead_y,
        ];
        // The pane faces halfway between the eye and the avatar, so the eye
        // sees the avatar at the pane's centre.
        let to_eye = unit(eye[0] - centre[0], eye[1] - centre[1]);
        let to_avatar = unit(avatar[0] - centre[0], avatar[1] - centre[1]);
        let facing = unit(to_eye.0 + to_avatar.0, to_eye.1 + to_avatar.1);
        let yaw_deg = facing.1.atan2(facing.0).to_degrees();

        // The pane: rezzed on the ground, then stood up beside the avatar.
        let (build, _spot) = rez_a_prim(stage, alpha).await?;
        let glass = the_selected_prim(alpha).await?;
        let _glass_name = name_it(stage, alpha, &build, "Mirror Glass").await?;
        let rezzed = alpha
            .world()
            .locator(WorldLocator::full_id(glass))
            .timeout(WAIT)
            .node()
            .await?;
        let ground = rezzed
            .position
            .map(|at| at[2] - FRESH_SIDE_M / 2.0)
            .ok_or("the pane has no position")?;
        let [_thickness, _width, height] = GLASS_SIZE;
        let at = [centre[0], centre[1], ground + GLASS_LIFT_M + height / 2.0];
        shape_and_place(&build, GLASS_SIZE, [0.0, 0.0, yaw_deg], at).await?;
        polish(alpha, &build).await?;

        // The probe: rezzed on the pane, made a box round it, then a mirror.
        let _spot = place_a_prim(stage, alpha, &build, Some(glass)).await?;
        let probe = the_selected_prim(alpha).await?;
        let _probe_name = name_it(stage, alpha, &build, "Mirror Probe").await?;
        shape_and_place(&build, [PROBE_SIDE_M; 3], [0.0, 0.0, yaw_deg], at).await?;
        make_it_a_mirror(alpha, &build).await?;

        // Out of build mode, the camera behind the avatar again.
        alpha.press("Escape").await?;
        alpha.press("Escape").await?;
        let _cleared = alpha
            .expect_state(Probe::Selection)
            .timeout(WAIT)
            .to_equal(json!([]))
            .await?;
        alpha.press("Ctrl+B").await?;
        let _closed = alpha.expect(&build).timeout(WAIT).to_be_hidden().await?;
        captured_live(alpha, probe).await?;
        // A few seconds for the pane's material and the reflection to settle
        // before the picture.
        tokio::time::sleep(Duration::from_secs(5)).await;
        let artifacts = stage.artifacts("Alpha")?.to_path_buf();
        let _shot = alpha
            .screenshot(&artifacts.join("mirror.png"), None)
            .await?;

        // Taken down again: the probe first, which no pie reaches through the
        // pane it surrounds, from a selection; then the pane from its pie.
        alpha.press("Ctrl+B").await?;
        let _open = alpha.expect(&build).timeout(WAIT).to_be_visible().await?;
        // The window reopens on the Create tool it was left on, which selects
        // nothing.
        let _move = build
            .get(Locator::role(Role::Radio).name_key("build-tool-move"))
            .click()
            .await?;
        let probe_prim = alpha
            .world()
            .locator(WorldLocator::full_id(probe))
            .timeout(WAIT);
        let _selected = probe_prim.select().await?;
        alpha.press("Delete").await?;
        let _gone = alpha
            .expect_world(&probe_prim)
            .timeout(SETTLE)
            .to_be_detached()
            .await?;
        let glass_prim = alpha
            .world()
            .locator(WorldLocator::full_id(glass))
            .timeout(WAIT);
        pie(alpha, &glass_prim, &DELETE).await?;
        let _gone = alpha
            .expect_world(&glass_prim)
            .timeout(SETTLE)
            .to_be_detached()
            .await?;
        Ok(())
    }

    /// **A mirror reflects the avatar, on Second Life**
    /// (`SL_E2E_GRID=aditi`, where the avatar stands on land it may build
    /// on): a pane given a polished PBR material and, round it, a probe made a
    /// dynamic mirror from the Build window; the viewer captures the mirror
    /// live, and `mirror.png` shows what the camera sees of it.
    #[sl_e2e::stage_test]
    fn a_mirror_reflects_the_avatar_on_second_life() -> Result<(), TestError> {
        StageBuilder::new("mirror_live")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::LiveGrid(
                "a grid's own rez, material and probe answers",
            ))
            .needs(Need::SecondLife("a PBR material edit"))
            .run(a_mirror_reflects_the_avatar)?;
        Ok(())
    }

    /// Where the fake mirror scene's avatar stands: the region's centre, on the
    /// stock ground.
    const MIRROR_SCENE_AVATAR: [f32; 3] = [128.0, 128.0, 26.0];

    /// The polished-metal material the fake mirror scene's pane wears.
    const MIRROR_MATERIAL: sl_proto::Uuid =
        sl_proto::Uuid::from_u128(0x0313_7a11_0000_0000_0000_0000_0000_0001);

    /// The fake mirror scene's pane and probe, by local id.
    const MIRROR_PANE_LOCAL_ID: u32 = 0x3131_0001;

    /// See [`MIRROR_PANE_LOCAL_ID`].
    const MIRROR_PROBE_LOCAL_ID: u32 = 0x3131_0002;

    /// The fake mirror scene's probe's full id.
    const MIRROR_PROBE_KEY: sl_proto::Uuid = sl_proto::Uuid::from_u128(0x0313_9b0e);

    /// The rotation `yaw` radians about the vertical.
    fn yaw_rotation(yaw: f32) -> sl_proto::Rotation {
        let (sin, cos) = (yaw / 2.0).sin_cos();
        sl_proto::Rotation {
            x: 0.0,
            y: 0.0,
            z: sin,
            s: cos,
        }
    }

    /// The fake mirror scene: the stock region with, to the right ahead of an
    /// avatar facing east, a polished pane turned to show the camera behind
    /// the avatar the avatar, and round it a probe flagged a dynamic mirror.
    fn mirror_scene() -> RegionConfig {
        use sl_fake_grid::fixtures::prims::{FaceStyle, PrimFixture};
        use sl_fake_grid::scenario::Scenario;

        let [east, north, up] = MIRROR_SCENE_AVATAR;
        // The viewer's camera starts behind an avatar facing east (+X), a few
        // metres back.
        let eye = (east - 4.0, north);
        let centre = (east + MIRROR_AHEAD_M, north - MIRROR_ASIDE_M);
        let to_eye = unit(eye.0 - centre.0, eye.1 - centre.1);
        let to_avatar = unit(east - centre.0, north - centre.1);
        let facing = unit(to_eye.0 + to_avatar.0, to_eye.1 + to_avatar.1);
        let rotation = yaw_rotation(facing.1.atan2(facing.0));
        let [thickness, width, height] = GLASS_SIZE;
        let at = sl_proto::Vector {
            x: centre.0,
            y: centre.1,
            z: up - 1.0 + GLASS_LIFT_M + height / 2.0,
        };
        let owner = sl_proto::AgentKey::from(sl_proto::Uuid::from_u128(0x0313_0a11));
        let mut pane = PrimFixture::boxed(
            RegionLocalObjectId(MIRROR_PANE_LOCAL_ID),
            sl_proto::ObjectKey::from(sl_proto::Uuid::from_u128(0x0313_9a4e)),
            owner,
            at.clone(),
            sl_proto::Vector {
                x: thickness,
                y: width,
                z: height,
            },
        )
        .rotated(rotation.clone());
        for face in 0..6 {
            pane = pane.pbr(face, MIRROR_MATERIAL);
        }
        let probe = PrimFixture::boxed(
            RegionLocalObjectId(MIRROR_PROBE_LOCAL_ID),
            sl_proto::ObjectKey::from(MIRROR_PROBE_KEY),
            owner,
            at,
            sl_proto::Vector {
                x: PROBE_SIDE_M,
                y: PROBE_SIDE_M,
                z: PROBE_SIDE_M,
            },
        )
        .rotated(rotation)
        .faces(&FaceStyle {
            alpha: 0.0,
            ..FaceStyle::default()
        })
        .reflection_probe(sl_proto::ReflectionProbe {
            ambiance: 0.0,
            clip_distance: 0.0,
            flags: sl_proto::ReflectionProbeFlags::BOX_VOLUME
                | sl_proto::ReflectionProbeFlags::DYNAMIC
                | sl_proto::ReflectionProbeFlags::MIRROR,
        });
        let mut scenario = Scenario::default();
        let _previous = scenario.assets.insert(
            sl_proto::AssetKey::from(MIRROR_MATERIAL),
            sl_test_assets::gltf_polished_metal_asset(),
        );
        scenario.world.objects.push(pane.build());
        scenario.world.objects.push(probe.build());
        RegionConfig {
            scenario: Some(scenario),
            ..RegionConfig::default()
        }
    }

    /// **A mirror shows the avatar, on the fake grid**: a polished pane and,
    /// round it, a probe flagged a dynamic mirror stand to the right ahead of
    /// the avatar, turned so the camera behind it sees the avatar in the pane;
    /// with realtime mirrors on the viewer captures the probe live, and
    /// `mirror.png` among the viewer's artifacts shows what the camera sees.
    #[sl_e2e::stage_test]
    fn a_mirror_shows_the_avatar_on_the_fake_grid() -> Result<(), TestError> {
        let [east, north, up] = MIRROR_SCENE_AVATAR;
        StageBuilder::new("mirror_scene_fake")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .region(mirror_scene())
            .start_position(RegionCoordinates::new(east, north, up))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                arrived(alpha).await?;
                mirrors_on(alpha).await?;
                captured_live(alpha, MIRROR_PROBE_KEY).await?;
                tokio::time::sleep(Duration::from_secs(5)).await;
                let artifacts = stage.artifacts("Alpha")?.to_path_buf();
                let _shot = alpha
                    .screenshot(&artifacts.join("mirror.png"), None)
                    .await?;
                Ok(())
            })?;
        Ok(())
    }
}
