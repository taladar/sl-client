//! Trigger the modern Second Life **server-side** appearance bake ("Sunshine")
//! for our own avatar, so the P14 body-texturing pipeline has bakes to fetch.
//!
//! The viewer is otherwise a passive renderer, but on a central-baking grid our
//! own avatar is only textured once *we* ask the grid to bake our Current Outfit
//! Folder (COF): the grid then composites the worn body parts / clothing layers
//! and broadcasts the resulting baked-texture ids over `AvatarAppearance`, which
//! `ingest_avatar_bakes` fetches and
//! `assign_avatar_bake_materials`
//! drapes over the system body. Without this our own avatar stays an untextured
//! "cloud".
//!
//! The trigger is the `UpdateAvatarAppearance` capability — a POST of
//! `{ "cof_version": <int> }`. The grid bakes a specific COF version and rejects
//! a stale one, answering with the version it `expected`. Rather than blindly
//! start from `0` and rely on that recovery, the viewer reads the current COF
//! version from the login-seeded inventory skeleton (the local
//! [`Command::QueryInventoryFolders`](sl_client_bevy::Command) snapshot — the
//! same model the [`inventory_cache`](sl_client_bevy) is built on) and requests
//! that version up front, falling back to the grid's `expected` version on a
//! mismatch. A one-shot handshake per session; central baking is Second
//! Life-only, so on OpenSim (which never offers the capability) this is inert.
//!
//! The same driver runs the reference's **appearance refresh**
//! (`LLAppearanceMgr::syncCofVersionAndRefresh`) when the grid sends our own
//! avatar an appearance with no visual params after a real one: that message
//! says the grid has lost our appearance, so the viewer tells the user it is
//! fixing it, bumps the COF version over `IncrementCOFVersion` (retrying a
//! failure with a growing delay) and requests a bake at the new version.

use bevy::prelude::*;
use sl_client_bevy::{
    CAP_INCREMENT_COF_VERSION, CAP_UPDATE_AVATAR_APPEARANCE, Command, FolderInfo, FolderType,
    InventoryFolderKey, SlCapabilities, SlCommand, SlEvent, SlIdentity, SlSessionEvent,
};
use sl_viewer_notifications::ShowNotification;

/// A bound on the COF-version mismatch recovery loop, so a grid that never
/// accepts a bake cannot make the viewer spin forever.
const MAX_BAKE_ATTEMPTS: u32 = 4;

/// How many times a failed COF version increment is retried before the refresh
/// requests a bake anyway (the reference's `BAKE_RETRY_MAX_COUNT`).
const MAX_COF_INCREMENT_RETRIES: u32 = 5;

/// The base of the growing delay between COF version increment retries: retry
/// `n` waits `BASE^n - 1` seconds (the reference's `BAKE_RETRY_TIMEOUT`).
const COF_INCREMENT_RETRY_BASE: f64 = 2.0;

/// The catalogue tip the reference raises when it starts an appearance refresh
/// ("…you may appear as a cloud and is attempting to fix this automatically").
const FORCE_UPDATE_NOTIFICATION: &str = "AvatarRezSelfBakeForceUpdateNotification";

/// An appearance refresh in flight: a COF version increment awaiting its reply,
/// or waiting out the delay before its next attempt.
#[derive(Debug, Clone, Copy, PartialEq)]
struct CofRefresh {
    /// The failed increments so far.
    retries: u32,
    /// When (app elapsed seconds) to send the next increment, or `None` while
    /// one is awaiting its reply.
    retry_at: Option<f64>,
}

/// What the refresh does next after a COF version increment reply.
#[derive(Debug, Clone, Copy, PartialEq)]
enum RefreshStep {
    /// The increment landed: request a bake at this version.
    Bake(i32),
    /// It failed: try again at this time (app elapsed seconds).
    RetryAt(f64),
    /// It failed too often: request a bake at the version already known, as
    /// the reference does ("request an update even if we fail").
    GiveUp,
}

impl CofRefresh {
    /// The step after a reply carrying `version` (`None` for a failed
    /// increment) at `now`, advancing the retry count on a failure.
    ///
    /// The reference retries a malformed reply without counting it; here every
    /// failure counts, so a grid that keeps answering nonsense cannot hold the
    /// refresh open forever.
    fn after_reply(&mut self, version: Option<i32>, now: f64) -> RefreshStep {
        if let Some(version) = version {
            return RefreshStep::Bake(version);
        }
        self.retries = self.retries.saturating_add(1);
        if self.retries > MAX_COF_INCREMENT_RETRIES {
            return RefreshStep::GiveUp;
        }
        let delay = COF_INCREMENT_RETRY_BASE.powf(f64::from(self.retries)) - 1.0;
        let at = now + delay;
        self.retry_at = Some(at);
        RefreshStep::RetryAt(at)
    }
}

/// The stage of the one-shot server-bake handshake.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum BakeStage {
    /// Not started — no central-baking capability seen yet.
    #[default]
    Idle,
    /// The inventory-folder snapshot has been requested to read the COF version.
    FoldersRequested,
    /// A bake has been requested; awaiting the grid's accept / version mismatch.
    BakeRequested,
    /// The bake was accepted (or given up on) — nothing more to do this session.
    Done,
}

/// One-shot bookkeeping for triggering our own avatar's server-side bake.
#[derive(Debug, Resource, Default)]
pub struct ServerBakeState {
    /// The handshake stage.
    stage: BakeStage,
    /// The COF version last requested, compared against the grid's expected one.
    cof_version: i32,
    /// The number of bake requests sent, bounding the mismatch-recovery loop.
    attempts: u32,
    /// Whether the central-baking capability has been offered this session, so a
    /// later `RebakeAvatarTextures` request can re-run the handshake (P14.4). On a
    /// grid that never offers the capability (OpenSim) this stays `false` and a
    /// rebake request is inert.
    cap_available: bool,
    /// The Current Outfit Folder's id, learned from the folder snapshot. A
    /// re-fetch of *this* folder (its contents reconverged after a wear / take-off
    /// mutated its links) re-runs the bake — the reference viewer's
    /// `updateAppearanceFromCOF` after `removeCOFItemLinks` completes, so a
    /// COF-only change (a BoM layer that never touches the legacy `AgentWearables`
    /// set) still re-bakes.
    cof_folder: Option<InventoryFolderKey>,
    /// Whether the `IncrementCOFVersion` capability has been offered, without
    /// which there is no refresh to run (the reference warns and stops).
    increment_available: bool,
    /// Whether an appearance *with* visual params has arrived for our own
    /// avatar — the reference's `mLastUpdateReceivedCOFVersion != -1`. A
    /// param-less one before any real one is not a lost appearance.
    own_appearance_seen: bool,
    /// The appearance refresh in flight, if any.
    refresh: Option<CofRefresh>,
    /// Whether the outfit changed while a handshake was under way.
    outfit_during_round: OutfitDuringRound,
}

/// Whether the outfit changed while a handshake round was under way. The round
/// in flight may already have read the Current Outfit Folder version, or sent
/// its request with it, so it cannot be relied on to cover the change; another
/// round runs once it ends ([`BakeStage::Done`]).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum OutfitDuringRound {
    /// Nothing changed since the round began.
    #[default]
    Unchanged,
    /// The outfit changed: bake again when the round ends.
    Changed,
}

impl ServerBakeState {
    /// Whether a handshake round is under way: its folder snapshot or its bake
    /// request is awaiting an answer.
    const fn in_handshake(&self) -> bool {
        matches!(
            self.stage,
            BakeStage::FoldersRequested | BakeStage::BakeRequested
        )
    }

    /// Ends the round in flight and, when the outfit changed during it, starts
    /// the next one by reading the Current Outfit Folder version again.
    fn finish_round(&mut self, writer: &mut MessageWriter<SlCommand>) {
        self.stage = BakeStage::Done;
        if core::mem::take(&mut self.outfit_during_round) == OutfitDuringRound::Changed {
            self.start_round(writer);
            debug!("the outfit changed during the bake; re-running the server appearance bake");
        }
    }

    /// Starts a handshake round by snapshotting the inventory folders to read
    /// the current Current Outfit Folder version.
    fn start_round(&mut self, writer: &mut MessageWriter<SlCommand>) {
        writer.write(SlCommand(Command::QueryInventoryFolders));
        self.stage = BakeStage::FoldersRequested;
        self.attempts = 0;
    }

    /// Ask the grid to bake our appearance again, as Avatar Health ▸ *Force
    /// Appearance Update (Rebake)* does (`handle_rebake_textures`): with the
    /// `IncrementCOFVersion` capability the Current Outfit Folder version is
    /// bumped first and the bake requested at the new one
    /// (`syncCofVersionAndRefresh`), otherwise a bake is requested at the
    /// version the folders hold (`requestServerAppearanceUpdate`). A round
    /// under way bakes once more after it; a refresh under way already ends in
    /// a bake. Whether there was anything to ask: `false` on a grid that does
    /// not bake centrally.
    pub(crate) fn force_rebake(&mut self, writer: &mut MessageWriter<SlCommand>) -> bool {
        if !self.cap_available {
            return false;
        }
        if self.in_handshake() {
            self.outfit_during_round = OutfitDuringRound::Changed;
        } else if self.refresh.is_some() {
            // The refresh in flight ends in a bake request.
        } else if self.increment_available {
            writer.write(SlCommand(Command::IncrementCofVersion));
            self.refresh = Some(CofRefresh {
                retries: 0,
                retry_at: None,
            });
        } else {
            self.start_round(writer);
        }
        true
    }
}

/// The version of the agent's Current Outfit Folder in the inventory-folder
/// snapshot, or `0` if it is somehow absent (the grid then answers with the
/// version it expects, which the handshake retries with).
fn current_outfit_version(folders: &[FolderInfo]) -> i32 {
    folders
        .iter()
        .find(|folder| folder.folder_type == FolderType::CurrentOutfit)
        .map_or(0, |folder| folder.version)
}

/// The Current Outfit Folder's id in the inventory-folder snapshot, if present —
/// stored so a later re-fetch of that folder can re-trigger the bake.
fn current_outfit_folder(folders: &[FolderInfo]) -> Option<InventoryFolderKey> {
    folders
        .iter()
        .find(|folder| folder.folder_type == FolderType::CurrentOutfit)
        .map(|folder| folder.folder_id)
}

/// Drive the one-shot server-side appearance bake for our own avatar: once the
/// `UpdateAvatarAppearance` capability appears, read the current COF version from
/// the login-seeded inventory skeleton and POST a bake request, retrying with the
/// grid's expected version on a mismatch until it is accepted (or the attempt
/// bound is reached). Inert on grids without central baking (e.g. OpenSim).
#[expect(
    clippy::too_many_lines,
    reason = "one match over the session events the handshake and the refresh both advance on"
)]
pub fn drive_server_bake(
    mut capabilities: MessageReader<SlCapabilities>,
    mut events: MessageReader<SlEvent>,
    mut state: ResMut<ServerBakeState>,
    mut writer: MessageWriter<SlCommand>,
    mut notify: MessageWriter<ShowNotification>,
    identity: Res<SlIdentity>,
    time: Res<Time>,
) {
    let now = time.elapsed_secs_f64();
    // Kick off the handshake once the central-baking capability is offered, by
    // snapshotting the inventory folders to learn the current COF version.
    for SlCapabilities(map) in capabilities.read() {
        if map.contains_key(CAP_INCREMENT_COF_VERSION) {
            state.increment_available = true;
        }
        if map.contains_key(CAP_UPDATE_AVATAR_APPEARANCE) {
            state.cap_available = true;
            if state.stage == BakeStage::Idle {
                writer.write(SlCommand(Command::QueryInventoryFolders));
                state.stage = BakeStage::FoldersRequested;
                debug!("central baking offered; reading the Current Outfit Folder version");
            }
        }
    }
    for event in events.read() {
        match &event.0 {
            // The inventory snapshot arrived: request a bake at the COF version.
            SlSessionEvent::InventoryFolders(folders)
                if state.stage == BakeStage::FoldersRequested =>
            {
                let cof_version = current_outfit_version(folders);
                if let Some(cof) = current_outfit_folder(folders) {
                    state.cof_folder = Some(cof);
                }
                state.cof_version = cof_version;
                state.attempts = 1;
                state.stage = BakeStage::BakeRequested;
                writer.write(SlCommand(Command::RequestServerAppearanceUpdate {
                    cof_version,
                }));
                debug!("requesting server appearance bake at COF version {cof_version}");
            }
            // The grid's reply: accepted, a recoverable version mismatch, or a
            // terminal rejection.
            SlSessionEvent::ServerAppearanceUpdate {
                success,
                error,
                expected_cof_version,
            } if state.stage == BakeStage::BakeRequested => {
                if *success {
                    info!(
                        "server appearance bake accepted (COF version {})",
                        state.cof_version
                    );
                    state.finish_round(&mut writer);
                } else if let Some(expected) = *expected_cof_version
                    && expected != state.cof_version
                    && state.attempts < MAX_BAKE_ATTEMPTS
                {
                    // The grid wants a different COF version — retry with it.
                    state.cof_version = expected;
                    state.attempts = state.attempts.saturating_add(1);
                    writer.write(SlCommand(Command::RequestServerAppearanceUpdate {
                        cof_version: expected,
                    }));
                    debug!("COF version mismatch; retrying the bake at version {expected}");
                } else {
                    let reason = error
                        .clone()
                        .unwrap_or_else(|| "no reason given".to_owned());
                    warn!("server appearance bake not accepted: {reason}");
                    state.finish_round(&mut writer);
                }
            }
            // The simulator lost one of our baked textures and is asking for a
            // rebake (P14.4). On a central-baking grid the response is to re-run
            // the server-side bake handshake so the grid re-composites and
            // re-publishes our appearance; a rebake mid-handshake is ignored since
            // the in-flight bake will satisfy it. Inert without the capability.
            SlSessionEvent::RebakeAvatarTextures { .. }
                if state.cap_available && state.stage == BakeStage::Done =>
            {
                state.start_round(&mut writer);
                debug!("simulator requested a rebake; re-running the server appearance bake");
            }
            // A runtime outfit change (took off / swapped a worn layer): the sim
            // re-broadcasts our wearables and bumps the Current Outfit Folder
            // version. Re-run the handshake so the grid re-composites at the new COF
            // version and re-publishes our appearance — otherwise the stale server
            // bake persists and a removed layer never reveals. This is the
            // central-baking (Second Life) counterpart of the local-composite
            // re-bake in `bake_inputs`. The re-read picks up the new COF version;
            // should the version-bump `BulkUpdateInventory` not have landed yet, the
            // grid answers with the version it `expected` and the existing mismatch
            // recovery retries with it. A change mid-handshake waits for the
            // round in flight to end and then runs another (`outfit_during_round`):
            // that round may have read the version, or sent it, before the
            // change. Inert without the capability (OpenSim, which the local
            // composite covers instead).
            SlSessionEvent::AgentWearables { .. }
                if state.cap_available && state.stage == BakeStage::Done =>
            {
                state.start_round(&mut writer);
                debug!("own outfit changed at runtime; re-running the server appearance bake");
            }
            SlSessionEvent::AgentWearables { .. }
                if state.cap_available && state.in_handshake() =>
            {
                state.outfit_during_round = OutfitDuringRound::Changed;
                debug!("own outfit changed during the bake handshake; baking again after it");
            }
            // The Current Outfit Folder's contents reconverged after a wear /
            // take-off / detach mutated its links (its re-fetch, driven by the AIS3
            // reply's `_updated_category_versions`). Re-run the bake now the COF is
            // fresh — the reference viewer's `updateAppearanceFromCOF` after the link
            // removals complete. This is what re-bakes a *COF-only* change (a BoM
            // layer take-off that never touches the legacy `AgentWearables` set, so
            // the arm above never fires), and it runs *after* the mutation so the
            // grid sees the new version (no stale-bake race). Inert without the cap.
            SlSessionEvent::InventoryDescendents {
                folder_id, version, ..
            } if state.cap_available
                && state.stage == BakeStage::Done
                && state.cof_folder == Some(*folder_id)
                && *version > state.cof_version =>
            {
                state.start_round(&mut writer);
                debug!("Current Outfit Folder reconverged; re-running the server appearance bake");
            }
            SlSessionEvent::InventoryDescendents {
                folder_id, version, ..
            } if state.cap_available
                && state.in_handshake()
                && state.cof_folder == Some(*folder_id)
                && *version > state.cof_version =>
            {
                state.outfit_during_round = OutfitDuringRound::Changed;
                debug!(
                    "Current Outfit Folder changed during the bake handshake; baking again after it"
                );
            }
            // An appearance for our own avatar. One with visual params is the
            // grid's account of us; one without, after a real one, says the grid
            // has lost it — the reference's "Empty appearance for self. Forcing
            // a refresh". The avatar layer ignores the message itself.
            SlSessionEvent::AvatarAppearance(appearance)
                if identity.agent_id == Some(appearance.avatar_id) =>
            {
                if appearance.has_visual_params() {
                    state.own_appearance_seen = true;
                } else if state.own_appearance_seen && state.refresh.is_none() {
                    notify.write(ShowNotification::new(FORCE_UPDATE_NOTIFICATION));
                    if state.increment_available {
                        info!(
                            "the grid sent our own avatar an empty appearance; refreshing it \
                             (incrementing the Current Outfit Folder version)"
                        );
                        writer.write(SlCommand(Command::IncrementCofVersion));
                        state.refresh = Some(CofRefresh {
                            retries: 0,
                            retry_at: None,
                        });
                    } else {
                        warn!(
                            "the grid sent our own avatar an empty appearance, but offers no \
                             IncrementCOFVersion capability to refresh it with"
                        );
                    }
                }
            }
            // The reply to a refresh's COF version increment.
            SlSessionEvent::CofVersionIncremented { version } => {
                let Some(mut refresh) = state.refresh else {
                    continue;
                };
                match refresh.after_reply(*version, now) {
                    RefreshStep::Bake(cof_version) => {
                        info!("incremented the Current Outfit Folder version to {cof_version}");
                        state.refresh = None;
                        request_bake(&mut state, &mut writer, cof_version);
                    }
                    RefreshStep::RetryAt(at) => {
                        warn!(
                            "the Current Outfit Folder version increment failed; retry {} in \
                             {:.0} s",
                            refresh.retries,
                            at - now
                        );
                        state.refresh = Some(refresh);
                    }
                    RefreshStep::GiveUp => {
                        warn!(
                            "the Current Outfit Folder version increment failed \
                             {MAX_COF_INCREMENT_RETRIES} times; requesting a bake anyway"
                        );
                        state.refresh = None;
                        let cof_version = state.cof_version;
                        request_bake(&mut state, &mut writer, cof_version);
                    }
                }
            }
            _other => {}
        }
    }
    // Send a refresh's next increment once its retry delay has passed.
    if let Some(refresh) = state.refresh.as_mut()
        && refresh.retry_at.is_some_and(|at| now >= at)
    {
        refresh.retry_at = None;
        writer.write(SlCommand(Command::IncrementCofVersion));
    }
}

/// Request a server-side bake at `cof_version` as a fresh handshake round —
/// the end of an appearance refresh (the reference's
/// `requestServerAppearanceUpdate`). The version-mismatch recovery above
/// applies to it as to any other bake request.
fn request_bake(
    state: &mut ServerBakeState,
    writer: &mut MessageWriter<SlCommand>,
    cof_version: i32,
) {
    state.cof_version = cof_version;
    state.attempts = 1;
    state.stage = BakeStage::BakeRequested;
    writer.write(SlCommand(Command::RequestServerAppearanceUpdate {
        cof_version,
    }));
}

#[cfg(test)]
mod tests {
    use super::{
        CofRefresh, MAX_COF_INCREMENT_RETRIES, RefreshStep, ServerBakeState,
        current_outfit_version, drive_server_bake,
    };
    use bevy::ecs::message::Messages;
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::prelude::{Time, World};
    use core::time::Duration;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, AvatarAppearance, CAP_INCREMENT_COF_VERSION, CAP_UPDATE_AVATAR_APPEARANCE,
        Command, FolderInfo, FolderState, FolderType, InventoryFolderKey, SlCapabilities,
        SlCommand, SlEvent, SlIdentity, SlSessionEvent, TextureEntry, Uuid,
    };
    use sl_viewer_notifications::ShowNotification;

    /// Our own agent in the refresh tests.
    const OWN: Uuid = Uuid::from_u128(0x0a9e);

    /// A world holding everything [`drive_server_bake`] reads and writes, for
    /// our own agent [`OWN`].
    fn bake_world() -> World {
        let mut world = World::new();
        world.init_resource::<Messages<SlCapabilities>>();
        world.init_resource::<Messages<SlEvent>>();
        world.init_resource::<Messages<SlCommand>>();
        world.init_resource::<Messages<ShowNotification>>();
        world.init_resource::<ServerBakeState>();
        world.init_resource::<Time>();
        world.insert_resource(SlIdentity {
            agent_id: Some(AgentKey::from(OWN)),
            ..SlIdentity::default()
        });
        world
    }

    /// Run the driver once over `events`, and return the commands it sent and
    /// the notifications it raised (both drained, as are the events, so the
    /// next run starts clean).
    fn step(
        world: &mut World,
        events: Vec<SlSessionEvent>,
    ) -> Result<(Vec<Command>, Vec<&'static str>), String> {
        for event in events {
            let _written = world.write_message(SlEvent(event));
        }
        world
            .run_system_once(drive_server_bake)
            .map_err(|error| format!("the bake driver must run: {error}"))?;
        world.resource_mut::<Messages<SlEvent>>().clear();
        world.resource_mut::<Messages<SlCapabilities>>().clear();
        let commands = world
            .resource_mut::<Messages<SlCommand>>()
            .drain()
            .map(|SlCommand(command)| command)
            .collect();
        let notifications = world
            .resource_mut::<Messages<ShowNotification>>()
            .drain()
            .map(|notification| notification.template)
            .collect();
        Ok((commands, notifications))
    }

    /// An appearance for `agent` carrying `params` visual params.
    fn appearance(agent: Uuid, params: usize) -> SlSessionEvent {
        SlSessionEvent::AvatarAppearance(Box::new(AvatarAppearance {
            avatar_id: AgentKey::from(agent),
            is_trial: false,
            texture_entry: TextureEntry { faces: Vec::new() },
            visual_params: vec![128; params],
            appearance_version: Some(1),
            cof_version: Some(3),
            appearance_flags: Some(0),
            hover_height: None,
            attachments: Vec::new(),
        }))
    }

    /// Offer both appearance capabilities and settle the login handshake, so
    /// what follows is the refresh alone.
    fn offer_caps(world: &mut World) -> Result<(), String> {
        let map = [CAP_INCREMENT_COF_VERSION, CAP_UPDATE_AVATAR_APPEARANCE]
            .into_iter()
            .map(|name| (name.to_owned(), format!("https://caps.example/{name}")))
            .collect();
        let _written = world.write_message(SlCapabilities(map));
        let (commands, _) = step(world, Vec::new())?;
        assert!(matches!(
            commands.as_slice(),
            [Command::QueryInventoryFolders]
        ));
        let (commands, _) = step(
            world,
            vec![SlSessionEvent::InventoryFolders(Vec::new().into())],
        )?;
        assert!(matches!(
            commands.as_slice(),
            [Command::RequestServerAppearanceUpdate { .. }]
        ));
        let (commands, _) = step(
            world,
            vec![SlSessionEvent::ServerAppearanceUpdate {
                success: true,
                error: None,
                expected_cof_version: None,
            }],
        )?;
        assert!(commands.is_empty());
        Ok(())
    }

    /// **The reference's appearance refresh, end to end through the driver.**
    /// An empty appearance for our own avatar after a real one raises the tip
    /// and increments the COF version; a failed increment is retried after its
    /// delay, not before; the increment that lands requests a bake at the
    /// version it returned.
    #[test]
    fn an_empty_own_appearance_refreshes_it() -> Result<(), String> {
        let mut world = bake_world();
        offer_caps(&mut world)?;
        let (commands, notifications) = step(&mut world, vec![appearance(OWN, 218)])?;
        assert!(commands.is_empty() && notifications.is_empty());

        let (commands, notifications) = step(&mut world, vec![appearance(OWN, 0)])?;
        assert!(matches!(
            commands.as_slice(),
            [Command::IncrementCofVersion]
        ));
        assert_eq!(
            notifications,
            vec!["AvatarRezSelfBakeForceUpdateNotification"]
        );
        // A second empty appearance while the refresh runs starts nothing new.
        let (commands, notifications) = step(&mut world, vec![appearance(OWN, 0)])?;
        assert!(commands.is_empty() && notifications.is_empty());

        // The increment fails: the first retry waits `2^1 - 1` = one second.
        let (commands, _) = step(
            &mut world,
            vec![SlSessionEvent::CofVersionIncremented { version: None }],
        )?;
        assert!(commands.is_empty(), "a retry must wait out its delay");
        world
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(1100));
        let (commands, _) = step(&mut world, Vec::new())?;
        assert!(matches!(
            commands.as_slice(),
            [Command::IncrementCofVersion]
        ));

        let (commands, _) = step(
            &mut world,
            vec![SlSessionEvent::CofVersionIncremented { version: Some(9) }],
        )?;
        assert!(matches!(
            commands.as_slice(),
            [Command::RequestServerAppearanceUpdate { cof_version: 9 }]
        ));
        Ok(())
    }

    /// A forced rebake bumps the Current Outfit Folder version and bakes at the
    /// version the grid returns, as `syncCofVersionAndRefresh` does.
    #[test]
    fn a_forced_rebake_increments_the_cof_version_and_bakes() -> Result<(), String> {
        use bevy::prelude::{MessageWriter, ResMut};
        let mut world = bake_world();
        offer_caps(&mut world)?;
        let asked = world
            .run_system_once(
                |mut state: ResMut<ServerBakeState>, mut writer: MessageWriter<SlCommand>| {
                    state.force_rebake(&mut writer)
                },
            )
            .map_err(|error| error.to_string())?;
        assert!(asked);
        let (commands, _) = step(&mut world, Vec::new())?;
        assert!(matches!(
            commands.as_slice(),
            [Command::IncrementCofVersion]
        ));
        let (commands, _) = step(
            &mut world,
            vec![SlSessionEvent::CofVersionIncremented { version: Some(5) }],
        )?;
        assert!(matches!(
            commands.as_slice(),
            [Command::RequestServerAppearanceUpdate { cof_version: 5 }]
        ));
        Ok(())
    }

    /// Only a *lost* appearance of our *own* avatar is refreshed: an empty one
    /// before any real one, and one for somebody else, start nothing.
    #[test]
    fn only_a_lost_own_appearance_is_refreshed() -> Result<(), String> {
        let mut world = bake_world();
        offer_caps(&mut world)?;
        let (commands, notifications) = step(&mut world, vec![appearance(OWN, 0)])?;
        assert!(commands.is_empty() && notifications.is_empty());
        let other = Uuid::from_u128(0x07e);
        let (commands, notifications) = step(
            &mut world,
            vec![appearance(other, 218), appearance(other, 0)],
        )?;
        assert!(commands.is_empty() && notifications.is_empty());
        Ok(())
    }

    /// **Second Life's version mismatch, as measured** (`appearance-baking`,
    /// 2026-10-19): a bake of a version the grid does not hold is refused with
    /// the one it `expected`, and the driver asks again at that version once;
    /// the acceptance ends the handshake.
    #[test]
    fn a_version_mismatch_is_retried_at_the_expected_version() -> Result<(), String> {
        let mut world = bake_world();
        let map = [CAP_UPDATE_AVATAR_APPEARANCE]
            .into_iter()
            .map(|name| (name.to_owned(), format!("https://caps.example/{name}")))
            .collect();
        let _written = world.write_message(SlCapabilities(map));
        let (commands, _) = step(&mut world, Vec::new())?;
        assert!(matches!(
            commands.as_slice(),
            [Command::QueryInventoryFolders]
        ));
        let (commands, _) = step(
            &mut world,
            vec![SlSessionEvent::InventoryFolders(
                vec![folder(FolderType::CurrentOutfit, 160)].into(),
            )],
        )?;
        assert!(matches!(
            commands.as_slice(),
            [Command::RequestServerAppearanceUpdate { cof_version: 160 }]
        ));
        let (commands, _) = step(
            &mut world,
            vec![SlSessionEvent::ServerAppearanceUpdate {
                success: false,
                error: Some("Cof Version Mismatch: 160 != 161".to_owned()),
                expected_cof_version: Some(161),
            }],
        )?;
        assert!(matches!(
            commands.as_slice(),
            [Command::RequestServerAppearanceUpdate { cof_version: 161 }]
        ));
        let (commands, _) = step(
            &mut world,
            vec![SlSessionEvent::ServerAppearanceUpdate {
                success: true,
                error: None,
                expected_cof_version: None,
            }],
        )?;
        assert!(commands.is_empty());
        assert_eq!(
            world.resource::<ServerBakeState>().stage,
            super::BakeStage::Done
        );
        Ok(())
    }

    /// An outfit change that lands after the bake request went out cannot be
    /// covered by it: once that round ends, accepted or not, another reads
    /// the Current Outfit Folder again. Both triggers count, the legacy
    /// wearables and the outfit folder's own re-fetch, and two changes in one
    /// round make one more round, not two.
    #[test]
    fn an_outfit_change_during_the_bake_bakes_again_after_it() -> Result<(), String> {
        let mut world = bake_world();
        let map = [CAP_UPDATE_AVATAR_APPEARANCE]
            .into_iter()
            .map(|name| (name.to_owned(), format!("https://caps.example/{name}")))
            .collect();
        let _written = world.write_message(SlCapabilities(map));
        let _query = step(&mut world, Vec::new())?;
        let (commands, _) = step(
            &mut world,
            vec![SlSessionEvent::InventoryFolders(
                vec![folder(FolderType::CurrentOutfit, 160)].into(),
            )],
        )?;
        assert!(matches!(
            commands.as_slice(),
            [Command::RequestServerAppearanceUpdate { cof_version: 160 }]
        ));

        let cof_refetched = SlSessionEvent::InventoryDescendents {
            folder_id: InventoryFolderKey::from(Uuid::from_u128(0)),
            version: 161,
            descendents: 0,
            folders: Vec::new(),
            items: Vec::new(),
        };
        let wearables = SlSessionEvent::AgentWearables {
            serial: 2,
            wearables: Vec::new(),
        };
        let (commands, _) = step(&mut world, vec![wearables, cof_refetched])?;
        assert!(commands.is_empty(), "the round in flight must finish first");

        let accepted = SlSessionEvent::ServerAppearanceUpdate {
            success: true,
            error: None,
            expected_cof_version: None,
        };
        let (commands, _) = step(&mut world, vec![accepted.clone()])?;
        assert!(matches!(
            commands.as_slice(),
            [Command::QueryInventoryFolders]
        ));
        let (commands, _) = step(
            &mut world,
            vec![SlSessionEvent::InventoryFolders(
                vec![folder(FolderType::CurrentOutfit, 161)].into(),
            )],
        )?;
        assert!(matches!(
            commands.as_slice(),
            [Command::RequestServerAppearanceUpdate { cof_version: 161 }]
        ));
        let (commands, _) = step(&mut world, vec![accepted])?;
        assert!(commands.is_empty(), "one change, one more round");
        assert_eq!(
            world.resource::<ServerBakeState>().stage,
            super::BakeStage::Done
        );
        Ok(())
    }

    /// Retries grow as `2^n - 1` seconds, and the one past the limit gives up
    /// (which requests a bake anyway).
    #[test]
    fn cof_increment_retries_grow_and_give_up() {
        let mut refresh = CofRefresh {
            retries: 0,
            retry_at: None,
        };
        let steps: Vec<RefreshStep> = core::iter::repeat_with(|| refresh.after_reply(None, 100.0))
            .take(
                usize::try_from(MAX_COF_INCREMENT_RETRIES)
                    .unwrap_or(0)
                    .saturating_add(1),
            )
            .collect();
        assert_eq!(
            steps,
            vec![
                RefreshStep::RetryAt(101.0),
                RefreshStep::RetryAt(103.0),
                RefreshStep::RetryAt(107.0),
                RefreshStep::RetryAt(115.0),
                RefreshStep::RetryAt(131.0),
                RefreshStep::GiveUp,
            ]
        );
        assert_eq!(refresh.after_reply(Some(4), 100.0), RefreshStep::Bake(4));
    }

    /// A minimal folder snapshot entry of the given type and version.
    fn folder(folder_type: FolderType, version: i32) -> FolderInfo {
        FolderInfo {
            folder_id: InventoryFolderKey::from(Uuid::from_u128(0)),
            parent_id: None,
            name: String::new(),
            folder_type,
            version,
            state: FolderState::Unknown,
        }
    }

    /// The COF version is read from the Current Outfit Folder entry; other
    /// folders are ignored.
    #[test]
    fn current_outfit_version_reads_the_cof_folder() {
        let folders = [
            folder(FolderType::Clothing, 3),
            folder(FolderType::CurrentOutfit, 15),
            folder(FolderType::Bodypart, 7),
        ];
        assert_eq!(current_outfit_version(&folders), 15);
    }

    /// With no Current Outfit Folder present, the version defaults to `0` (the
    /// grid then supplies the expected version to retry with).
    #[test]
    fn current_outfit_version_defaults_without_a_cof() {
        let folders = [folder(FolderType::Clothing, 3)];
        assert_eq!(current_outfit_version(&folders), 0);
    }
}
