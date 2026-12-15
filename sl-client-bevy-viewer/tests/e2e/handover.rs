//! Live check for [[test-handover-distant-and-vehicle-aditi]]: world-map
//! teleports to a distant region, on to another distant one, and then to that
//! region's neighbour, on a live grid (`SL_E2E_GRID=opensim|aditi`; skipped on
//! the fake grid, whose side of each is pinned by `arrival.rs` and the
//! full-stack teleport tests).
//!
//! Each hop is held to what the handover promises:
//!
//! - the session's `RegionChanged` resets the world for a distant destination
//!   (one the viewer holds no child circuit for) and keeps it for a neighbour;
//! - a neighbour is named on the first frame the viewer is there, from the
//!   handshake its child circuit drew, never "Connecting...";
//! - the avatar faces, once the destination has said everything it has to
//!   say, the way it faced on the first frame it was there;
//! - the own avatar is drawn there, wearing everything it wore before.
//!
//! The regions: on the local OpenSim `Far West Region`, which touches no other
//! region, and the 2×2 block's `Default Region` and `East Region`; on aditi
//! `Mauve`, which has no neighbours, and the block's `Ahern` and `Morris`
//! (Morris is south of Ahern).

#[cfg(test)]
pub(crate) mod test {
    use core::time::Duration;
    use std::collections::BTreeMap;

    use pretty_assertions::assert_eq;
    use serde_json::json;
    use sl_automation_proto::{
        AgentReadout, Locator, Probe, ProbeReadout, Role, StateObservation, TeleportState,
        WorldKind, WorldLocator,
    };
    use sl_e2e::{BodyError, Grid, Need, Stage, StageBuilder};
    use sl_proto::Uuid;
    use sl_viewer_driver::Viewer;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long the world map may take to list a searched region.
    const SEARCH: Duration = Duration::from_secs(60);

    /// How long one teleport may take to arrive, handover included.
    const TELEPORT: Duration = Duration::from_secs(120);

    /// How long the destination has after the arrival to say whatever it
    /// still has to say: the object burst, a restated facing.
    const SETTLE: Duration = Duration::from_secs(10);

    /// How long the own attachments may take to be streamed again.
    const REWORN: Duration = Duration::from_secs(60);

    /// How far a heading may move between the arrival and the settle, in
    /// radians.
    const HEADING_SLOP: f32 = 0.05;

    /// The three regions a grid's itinerary visits.
    #[derive(Debug, Clone, Copy)]
    struct Regions {
        /// A region with no neighbours: distant from everything.
        far: &'static str,
        /// A region of a block, distant from `far`.
        block: &'static str,
        /// A neighbour of `block`.
        beside: &'static str,
    }

    /// The local OpenSim grid's regions.
    const OPENSIM: Regions = Regions {
        far: "Far West Region",
        block: "Default Region",
        beside: "East Region",
    };

    /// Aditi's regions.
    const ADITI: Regions = Regions {
        far: "Mauve",
        block: "Ahern",
        beside: "Morris",
    };

    /// One teleport of the itinerary.
    #[derive(Debug, Clone, Copy)]
    struct Hop {
        /// The destination, by name.
        to: &'static str,
        /// Whether it is distant from where the hop leaves: no neighbour, so
        /// no child circuit.
        distant: bool,
    }

    /// The hops from `here`: a distant one, a second distant one, then one
    /// to a neighbour. A start in the far region goes to the block first, so
    /// that the first hop is not a teleport within the region.
    fn itinerary(regions: Regions, here: Option<&str>) -> Vec<Hop> {
        let distant = |to| Hop { to, distant: true };
        let mut hops = Vec::new();
        if here == Some(regions.far) {
            hops.push(distant(regions.block));
        }
        hops.extend([
            distant(regions.far),
            distant(regions.block),
            Hop {
                to: regions.beside,
                distant: false,
            },
        ]);
        hops
    }

    /// `angle` less `target`, wrapped to `-π..=π`.
    fn turned(angle: f32, target: f32) -> f32 {
        (angle - target + core::f32::consts::PI).rem_euclid(core::f32::consts::TAU)
            - core::f32::consts::PI
    }

    /// The agent of an observation of the agent probe.
    fn agent_of(observed: StateObservation) -> Result<AgentReadout, BodyError> {
        match observed {
            StateObservation::Probe {
                readout: ProbeReadout::Agent(agent),
            } => Ok(*agent),
            other => Err(format!("not an agent readout: {other:?}").into()),
        }
    }

    /// The region handle the agent is in.
    fn handle_of(agent: &AgentReadout) -> Result<u64, BodyError> {
        agent
            .region
            .as_ref()
            .map(|region| region.handle)
            .ok_or_else(|| format!("the viewer reports no region: {agent:?}").into())
    }

    /// Every prim the own avatar wears, HUDs included, by full id, each with
    /// what a failure names it by: its name, attachment point and parent.
    async fn own_attachments(alpha: &Viewer) -> Result<BTreeMap<Uuid, String>, BodyError> {
        Ok(alpha
            .world()
            .locator(WorldLocator::kind(WorldKind::Attachment).own(true))
            .nodes()
            .await?
            .into_iter()
            .map(|node| {
                let described = format!(
                    "{:?} on point {:?}, parent {:?}, owner {:?}",
                    node.name, node.attachment_point, node.parent, node.owner
                );
                (node.full_id, described)
            })
            .collect())
    }

    /// Asks for a teleport to `region` through the world map's search,
    /// leaving the map open.
    pub(crate) async fn ask_teleport(alpha: &Viewer, region: &str) -> Result<(), BodyError> {
        let _opened = alpha
            .menu_path(&["menu-bar-world", "menu-bar-world-map"])
            .await?;
        let map = alpha.ui().window("worldmap");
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
            .timeout(SEARCH)
            .click()
            .await?;
        let _asked = map
            .test_id("worldmap-button:teleport-selected")
            .click()
            .await?;
        Ok(())
    }

    /// Ask `alpha`'s world map for a teleport to the spot `at` (whole metres,
    /// region-local) in `region`: the region searched for and picked as
    /// [`ask_teleport`] picks it, then the map's X, Y and Z fields set to the
    /// spot. Picking a region writes its own spot into the fields a frame
    /// later, so each is typed only once it reads as written by that.
    pub(crate) async fn ask_teleport_to(
        alpha: &Viewer,
        region: &str,
        at: [u16; 3],
    ) -> Result<(), BodyError> {
        let _opened = alpha
            .menu_path(&["menu-bar-world", "menu-bar-world-map"])
            .await?;
        let map = alpha.ui().window("worldmap");
        let search = map.test_id("worldmap:search").role(Role::Textbox);
        let _typed = search.fill(region).await?;
        search.press("Enter").await?;
        let _picked = map
            .get(Locator::role(Role::ListItem).named(region))
            .timeout(SEARCH)
            .click()
            .await?;
        let location = map.test_id("worldmap-location");
        let _named = alpha
            .expect(&location)
            .timeout(SEARCH)
            .to_contain_text(region)
            .await?;
        for (axis, value) in ["X", "Y", "Z"].into_iter().zip(at) {
            let field = map.get(Locator::test_id("worldmap:field").named(axis));
            let value = value.to_string();
            let _typed = field.fill(&value).await?;
            let _kept = alpha
                .expect(&field)
                .timeout(SEARCH)
                .to_have_text(&value)
                .await?;
        }
        let _asked = map
            .test_id("worldmap-button:teleport-selected")
            .click()
            .await?;
        Ok(())
    }

    /// The first readout of the agent in a region other than `from`; an error
    /// when the teleport fails or does not arrive within [`TELEPORT`].
    async fn first_elsewhere(alpha: &Viewer, from: u64) -> Result<AgentReadout, BodyError> {
        let started = tokio::time::Instant::now();
        loop {
            let agent = alpha.agent().await?;
            if handle_of(&agent)? != from {
                return Ok(agent);
            }
            if let Some(teleport) = &agent.teleport
                && let TeleportState::Failed { reason, .. } = &teleport.state
            {
                return Err(format!("the teleport failed: {reason}").into());
            }
            if started.elapsed() >= TELEPORT {
                return Err(format!(
                    "no arrival within {TELEPORT:?}; the teleport: {:?}",
                    agent.teleport
                )
                .into());
            }
        }
    }

    /// Makes `hop` and holds it to the handover's promises.
    async fn make(alpha: &Viewer, hop: Hop) -> Result<(), BodyError> {
        let before = alpha.agent().await?;
        let from = handle_of(&before)?;
        let worn = own_attachments(alpha).await?;
        let mut log = alpha.events().await?;
        ask_teleport(alpha, hop.to).await?;
        let (changed, first) = tokio::join!(
            log.wait_for("RegionChanged", TELEPORT),
            first_elsewhere(alpha, from)
        );
        let changed = changed?;
        let first = first?;
        let reset = changed.detail.contains("world_reset: true");
        assert_eq!(
            reset, hop.distant,
            "{hop:?}: the region change reset the world {reset}: {}",
            changed.detail
        );
        if !hop.distant {
            assert_eq!(
                first
                    .region
                    .as_ref()
                    .and_then(|region| region.name.as_deref()),
                Some(hop.to),
                "{hop:?}: a neighbour is named on the first frame there"
            );
        }
        let arrived = agent_of(
            alpha
                .expect_state(Probe::Agent)
                .at("/region/name")
                .timeout(TELEPORT)
                .to_equal(json!(hop.to))
                .await?,
        )?;
        let _closed = alpha
            .menu_path(&["menu-bar-world", "menu-bar-world-map"])
            .await?;
        tokio::time::sleep(SETTLE).await;
        let settled = alpha.agent().await?;
        let (Some(arrival_heading), Some(settled_heading)) = (arrived.heading, settled.heading)
        else {
            return Err(format!("{hop:?}: no heading: {arrived:?} / {settled:?}").into());
        };
        assert!(
            turned(settled_heading, arrival_heading).abs() <= HEADING_SLOP,
            "{hop:?}: the avatar arrived facing {arrival_heading} and was turned to \
             {settled_heading}"
        );
        let me = alpha.world().me().node().await?;
        assert!(
            me.position.is_some(),
            "{hop:?}: the own avatar is drawn: {me:?}"
        );
        let rewearing = tokio::time::Instant::now();
        loop {
            let now = own_attachments(alpha).await?;
            let missing: Vec<(&Uuid, &String)> = worn
                .iter()
                .filter(|(id, _described)| !now.contains_key(*id))
                .collect();
            if missing.is_empty() {
                break;
            }
            if rewearing.elapsed() >= REWORN {
                return Err(format!(
                    "{hop:?}: {} of {} attachments never came back: {missing:?}",
                    missing.len(),
                    worn.len()
                )
                .into());
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        tracing::info!(?hop, attachments = worn.len(), "the hop arrived whole");
        Ok(())
    }

    /// **A distant teleport resets, a neighbour keeps**: on a live grid, two
    /// distant teleports in a row and then one to a neighbour each arrive
    /// with the world reset or kept as the destination calls for, named,
    /// facing the way they arrived, and wearing what was worn.
    #[sl_e2e::stage_test]
    fn distant_teleports_reset_the_world_and_a_neighbour_keeps_it() -> Result<(), BodyError> {
        StageBuilder::new("handover")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::LiveGrid(
                "regions that touch no other, so a teleport there is distant",
            ))
            .run(async |stage: &Stage| {
                let regions = match stage.on_grid() {
                    Grid::Aditi => ADITI,
                    Grid::OpenSim | Grid::Fake => OPENSIM,
                };
                let alpha = &stage.viewer("Alpha")?;
                let here = alpha.agent().await?;
                let here = here
                    .region
                    .as_ref()
                    .and_then(|region| region.name.as_deref());
                for hop in itinerary(regions, here) {
                    make(alpha, hop).await?;
                }
                Ok(())
            })?;
        Ok(())
    }

    #[test]
    fn a_start_in_the_far_region_goes_to_the_block_first() {
        let hops = itinerary(ADITI, Some("Mauve"));
        let route: Vec<(&str, bool)> = hops.iter().map(|hop| (hop.to, hop.distant)).collect();
        assert_eq!(
            route,
            [
                ("Ahern", true),
                ("Mauve", true),
                ("Ahern", true),
                ("Morris", false)
            ]
        );
        let elsewhere: Vec<&str> = itinerary(OPENSIM, Some("Northeast Region"))
            .iter()
            .map(|hop| hop.to)
            .collect();
        assert_eq!(
            elsewhere,
            ["Far West Region", "Default Region", "East Region"]
        );
    }
}
