//! Running a command: the action half of the reference's `cmd_line_chat`,
//! and the say half of a gesture's chat step.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use sl_client_bevy::{
    AgentKey, AgentPreferences, ChatType, Command, GlobalCoordinates, Material, ObjectKey,
    PrimShape, RegionHandle, SlCommand, SlCurrentRegion, SlIdentity, SlRegionIdentity, Uuid,
    Vector, prim_flags,
};
use sl_viewer_gestures::GestureChatStep;
use sl_viewer_intents::{
    BeginTeleportFlow, ClearNearbyChat, DispatchSlurl, LocalChatNotice, NearbyChatNotice,
    PlayMusicUrl, PlayParcelMediaUrl, TeleportTarget, issue_teleport,
};
use sl_viewer_kit::coords::bevy_to_sl_vec;
use sl_viewer_settings::ViewerSettings;
use sl_viewer_social::groups::GroupsModel;
use sl_viewer_social::map_tracking::{MapTracking, TrackTarget};
use sl_viewer_ui_core::i18n::Translator;
use sl_viewer_world_api::rlv_display::RlvDisplayFilter;
use sl_viewer_world_api::rlv_gate::RlvGate;
use sl_viewer_world_api::terrain::TerrainState;
use sl_viewer_world_api::{
    AgentRegionPosition, AvatarMotion, AvatarState, CameraLook, CameraLookTarget, CameraRequest,
    CameraRig, ObjectState, SETTING_USE_AO, SetAoSitOverride, ViewerCamera,
};

use crate::calc::{evaluate, format_float, substitute_rand};
use crate::channel::{LastChatChannel, strip_channel};
use crate::parse::{AoCommand, CameraSpec, ChatCommand, MapToPosition, parse};
use crate::report::Report;
use crate::settings::{
    SETTING_ANNOUNCE_CHANNEL, SETTING_ANNOUNCE_TO_CHANNEL, SETTING_HOVER_STEP,
    SETTING_MAP_TO_KEEP_POS, SETTING_PLATFORM_SIZE, cmd_line_enabled, command_words,
};
use crate::{RunChatCommand, dice};

/// The preferences' maximum-bandwidth setting (`ThrottleBandwidthKBPS`),
/// which `bw` sets; registered by the Network & Cache preferences, whose
/// tests hold this name to theirs.
pub const SETTING_MAX_BANDWIDTH: &str = "ThrottleBandwidthKbps";

/// The draw distance (`RenderFarClip`), which `dd` sets and `pstcampos`
/// keeps the camera within; registered by the world view, whose name the
/// viewer's tests hold this one to.
pub const SETTING_DRAW_DISTANCE: &str = "RenderFarClip";

/// The lowest hover height the grid takes (`MIN_HOVER_Z`, `llvoavatar.h`).
const MIN_HOVER_Z: f32 = -2.0;

/// The highest hover height the grid takes (`MAX_HOVER_Z`).
const MAX_HOVER_Z: f32 = 2.0;

/// The smallest platform side `rezplat` asks for — the reference's
/// `getRegionMinPrimScale` default.
const MIN_PLATFORM: f32 = 0.01;

/// The largest platform side — `getRegionMaxPrimScale`'s default.
const MAX_PLATFORM: f32 = 64.0;

/// How far ahead along its velocity `rezplat` puts the platform, seconds.
const PLATFORM_LEAD: f32 = 0.333;

/// How far below the agent `rezplat` puts the platform, metres.
const PLATFORM_DROP: f32 = 2.5;

/// A platform's thickness, metres.
const PLATFORM_THICKNESS: f32 = 0.01;

/// The height above which a rezzed platform is created selected (the
/// reference's 4096 m build ceiling).
const BUILD_CEILING: f32 = 4096.0;

/// The message `offertp` sends, left in English as the reference does:
/// it is what the other avatar reads.
const OFFER_MESSAGE: &str = "Join me!";

/// The random numbers `rolld` and `calc`'s `RAND` draw from — a small
/// xorshift, seeded from the clock on its first draw (or by a test).
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CommandRng(u64);

impl CommandRng {
    /// A generator starting from `seed` (a zero seed is seeded from the
    /// clock).
    #[must_use]
    pub const fn seeded(seed: u64) -> Self {
        Self(seed)
    }

    /// A number below `n` (`0` for `n` of `0`).
    fn below(&mut self, n: u32) -> u32 {
        if self.0 == 0 {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.subsec_nanos());
            self.0 = u64::from(nanos) | 1;
        }
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        u32::try_from(self.0.checked_rem(u64::from(n)).unwrap_or(0)).unwrap_or(0)
    }
}

/// The keys `key2name` asked about whose names have not resolved yet.
#[derive(Resource, Debug, Default)]
pub(crate) struct PendingKeyNames(Vec<AgentKey>);

/// Where the command reports go, as one [`SystemParam`].
#[derive(SystemParam)]
pub(crate) struct Reports<'w> {
    /// The line floating over the world.
    overlay: MessageWriter<'w, LocalChatNotice>,
    /// The line in the Nearby transcript.
    nearby: MessageWriter<'w, NearbyChatNotice>,
    /// The strings.
    translator: Translator<'w>,
}

impl Reports<'_> {
    /// Report `report` — the reference's `report_cmdline_result`: a system
    /// line in nearby chat and, when `FSCmdLineAnnounceToChannel` is on, a
    /// whisper on `FSCmdLineAnnounceChannel` (never channel 0).
    fn say(
        &mut self,
        report: &Report,
        settings: Option<&ViewerSettings>,
        wire: &mut MessageWriter<SlCommand>,
    ) {
        let words = command_words(settings);
        let text = report.text(&self.translator, &words.roll_dice);
        if let Some(settings) = settings {
            let store = settings.store();
            let announce = store.get_bool(SETTING_ANNOUNCE_TO_CHANNEL).unwrap_or(false);
            let channel = store.get_i32(SETTING_ANNOUNCE_CHANNEL).unwrap_or(0);
            if announce && channel != 0 && !text.is_empty() {
                wire.write(SlCommand(Command::Chat {
                    message: text.clone(),
                    chat_type: ChatType::Whisper,
                    channel: sl_client_bevy::ChatChannel(channel),
                }));
            }
        }
        self.overlay.write(LocalChatNotice::new(text.clone()));
        self.nearby.write(NearbyChatNotice::bare(text));
    }
}

/// What the commands change, as one [`SystemParam`].
#[derive(SystemParam)]
pub(crate) struct Effects<'w> {
    /// The protocol commands.
    wire: MessageWriter<'w, SlCommand>,
    /// The teleport overlay.
    teleports: MessageWriter<'w, BeginTeleportFlow>,
    /// `mapto`'s teleport link.
    slurls: MessageWriter<'w, DispatchSlurl>,
    /// `clrchat`.
    clears: MessageWriter<'w, ClearNearbyChat>,
    /// `/media`.
    media: MessageWriter<'w, PlayParcelMediaUrl>,
    /// `/music`.
    music: MessageWriter<'w, PlayMusicUrl>,
    /// `pstcampos`.
    camera: MessageWriter<'w, CameraRequest>,
    /// `cao sit`.
    ao_sits: MessageWriter<'w, SetAoSitOverride>,
    /// `trkpos`.
    tracking: Option<ResMut<'w, MapTracking>>,
    /// `cpcampos`.
    clipboard: Option<ResMut<'w, Clipboard>>,
    /// `dd`, `bw`, and every setting the commands read.
    settings: Option<ResMut<'w, ViewerSettings>>,
    /// `rolld` and `RAND`.
    rng: ResMut<'w, CommandRng>,
    /// `key2name`'s pending keys.
    pending: ResMut<'w, PendingKeyNames>,
}

/// What the commands read about the world, as one [`SystemParam`].
#[derive(SystemParam)]
pub(crate) struct Facts<'w, 's> {
    /// Who the agent is.
    identity: Option<Res<'w, SlIdentity>>,
    /// Where the agent stands.
    position: Option<Res<'w, AgentRegionPosition>>,
    /// The ground, and which region the scene's origin is.
    terrain: Option<Res<'w, TerrainState>>,
    /// The objects in view.
    objects: Option<Res<'w, ObjectState>>,
    /// The avatars in view and the names known.
    avatars: Option<Res<'w, AvatarState>>,
    /// The active group, which a platform is set to.
    groups: Option<Res<'w, GroupsModel>>,
    /// The current region's name.
    regions: Query<'w, 's, &'static SlRegionIdentity, With<SlCurrentRegion>>,
    /// The camera.
    cameras: Query<'w, 's, &'static CameraRig, With<ViewerCamera>>,
    /// Where each avatar is drawn.
    transforms: Query<'w, 's, &'static GlobalTransform>,
    /// Each avatar's motion, for the agent's velocity.
    motions: Query<'w, 's, &'static AvatarMotion>,
}

impl Facts<'_, '_> {
    /// The agent's own id.
    fn own(&self) -> Option<AgentKey> {
        self.identity
            .as_ref()
            .and_then(|identity| identity.agent_id)
    }

    /// The agent's region and region-local position.
    fn agent(&self) -> Option<(RegionHandle, Vector)> {
        self.position
            .as_deref()
            .and_then(AgentRegionPosition::current)
            .map(|(region, position)| (region, position.clone()))
    }

    /// The current region's name.
    fn region_name(&self) -> Option<String> {
        self.regions
            .iter()
            .next()
            .and_then(|region| region.0.sim_name.as_ref())
            .map(ToString::to_string)
    }

    /// A Bevy world point as global coordinates, through the scene origin.
    fn global_of_scene(&self, point: Vec3) -> Option<[f64; 3]> {
        let origin = self.terrain.as_ref()?.origin?;
        Some(global_of(origin, &bevy_to_sl_vec(point)))
    }

    /// The camera's eye and the point a metre ahead of it, global, and its
    /// roll.
    fn camera(&self) -> Option<([f64; 3], [f64; 3], f32)> {
        let rig = self.cameras.iter().next()?;
        let eye = rig.smoothed_eye;
        let ahead = plus(eye, minus(rig.smoothed_focus, eye).normalize_or(Vec3::X));
        Some((
            self.global_of_scene(eye)?,
            self.global_of_scene(ahead)?,
            rig.roll,
        ))
    }

    /// The agent's velocity, region axes.
    fn velocity(&self) -> Vector {
        self.own()
            .zip(self.avatars.as_deref())
            .and_then(|(own, avatars)| avatars.anchor_of(own))
            .and_then(|anchor| self.motions.get(anchor).ok())
            .map_or(
                Vector {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
                |motion| motion.velocity.clone(),
            )
    }

    /// The first nearby avatar (other than the agent) whose name holds
    /// `partial`, case-insensitively and with `.` read as a space — the
    /// reference's `cmdline_partial_name2key`, over the avatars in view.
    /// Candidates are tried in name order, so the answer does not depend on
    /// map order.
    fn avatar_named(&self, partial: &str) -> Option<AgentKey> {
        let avatars = self.avatars.as_deref()?;
        let wanted = partial.to_lowercase().replace('.', " ");
        let own = self.own();
        let mut candidates: Vec<(String, AgentKey)> = avatars
            .known_agents()
            .into_iter()
            .filter(|(agent, _anchor)| Some(*agent) != own)
            .filter_map(|(agent, _anchor)| {
                avatars
                    .name_of(agent)
                    .map(|name| (name.to_lowercase(), agent))
            })
            .collect();
        candidates.sort();
        candidates
            .into_iter()
            .find(|(name, _agent)| name.contains(&wanted))
            .map(|(_name, agent)| agent)
    }

    /// Where `agent` is drawn, global.
    fn avatar_global(&self, agent: AgentKey) -> Option<[f64; 3]> {
        let anchor = self.avatars.as_deref()?.root_entity_of(agent)?;
        let transform = self.transforms.get(anchor).ok()?;
        self.global_of_scene(transform.translation())
    }
}

/// `position` in `region` as global coordinates.
fn global_of(region: RegionHandle, position: &Vector) -> [f64; 3] {
    let (east, north) = region.global_coordinates();
    [
        f64::from(east) + f64::from(position.x),
        f64::from(north) + f64::from(position.y),
        f64::from(position.z),
    ]
}

/// `global` relative to `region`'s corner, region metres.
fn local_to(region: RegionHandle, global: [f64; 3]) -> [f32; 3] {
    let (east, north) = region.global_coordinates();
    let [x, y, z] = global;
    [
        to_f32(x - f64::from(east)),
        to_f32(y - f64::from(north)),
        to_f32(z),
    ]
}

/// `a + b`, component-wise (glam's operators trip `arithmetic_side_effects`).
fn plus(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x + b.x, a.y + b.y, a.z + b.z)
}

/// `a - b`, component-wise.
fn minus(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

/// `value` as the nearest `f32`.
#[expect(
    clippy::cast_possible_truncation,
    clippy::as_conversions,
    reason = "region-relative metres and settings values are far inside f32's \
              range; the rounding to f32 precision is the intent"
)]
const fn to_f32(value: f64) -> f32 {
    value as f32
}

/// `value` rounded to the nearest whole number (`ll_round`).
#[expect(
    clippy::cast_possible_truncation,
    clippy::as_conversions,
    reason = "a float-to-int `as` saturates and reads NaN as 0, which is what a \
              rounded coordinate wants"
)]
const fn round_i32(value: f32) -> i32 {
    value.round() as i32
}

/// A teleport to the global point `global`, as the reference's
/// `teleportViaLocation`: refused, with RLV's notice, where RLV forbids it.
fn teleport_to(global: [f64; 3], rlv: &RlvGate, commands: &mut Commands, effects: &mut Effects) {
    let [east, north, up] = global;
    let Some((grid, local)) = GlobalCoordinates::new(east, north, up).split() else {
        return;
    };
    let region_handle = RegionHandle::from_grid(grid.x(), grid.y());
    if !rlv.check_teleport_to(region_handle, &local, commands) {
        return;
    }
    issue_teleport(
        &mut effects.wire,
        &mut effects.teleports,
        TeleportTarget {
            region_handle,
            position: local,
            look_at: Vector {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
        },
        None,
    );
}

/// A short hop to `global`, which `flr` and `gth` first ask the local-hop
/// restrictions about (`RlvActions::canTeleportToLocal`), saying nothing
/// when they refuse.
fn hop_to(global: [f64; 3], rlv: &RlvGate, commands: &mut Commands, effects: &mut Effects) {
    let [east, north, up] = global;
    let Some((grid, local)) = GlobalCoordinates::new(east, north, up).split() else {
        return;
    };
    let region_handle = RegionHandle::from_grid(grid.x(), grid.y());
    if rlv.allows_local_hop_to(region_handle, &local) {
        teleport_to(global, rlv, commands, effects);
    }
}

/// Say a gesture's chat steps: a command line runs as a command
/// (`from_gesture`), anything else is said on the channel its prefix names,
/// through RLV's chat restrictions (`sendChatFromViewer`).
pub(crate) fn say_gesture_chat(
    mut steps: MessageReader<GestureChatStep>,
    settings: Option<Res<ViewerSettings>>,
    rlv: RlvGate,
    mut last: ResMut<LastChatChannel>,
    mut run: MessageWriter<RunChatCommand>,
    mut wire: MessageWriter<SlCommand>,
) {
    for step in steps.read() {
        if cmd_line_enabled(settings.as_deref())
            && let Some(command) = parse(&step.text, &command_words(settings.as_deref()), true)
        {
            run.write(RunChatCommand { command });
            continue;
        }
        let (channel, message) = strip_channel(&step.text, &mut last);
        let message = message.trim();
        if !message.is_empty() {
            wire.write_batch(
                rlv.chat_commands(channel, ChatType::Normal, message)
                    .into_iter()
                    .map(SlCommand),
            );
        }
    }
}

/// Run the commands the chat inputs and gestures hand over.
#[expect(
    clippy::too_many_lines,
    reason = "one arm per command, each a few lines, as the reference's one \
              cmd_line_chat is"
)]
pub(crate) fn run_chat_commands(
    mut runs: MessageReader<RunChatCommand>,
    facts: Facts,
    rlv: RlvGate,
    display: RlvDisplayFilter,
    mut effects: Effects,
    mut reports: Reports,
    mut commands: Commands,
) {
    for RunChatCommand { command } in runs.read() {
        let mut said: Vec<Report> = Vec::new();
        match command {
            ChatCommand::TeleportToPosition { x, y, z } => {
                if let Some((region, position)) = facts.agent() {
                    let target = Vector {
                        x: *x,
                        y: *y,
                        z: z.unwrap_or(position.z),
                    };
                    teleport_to(
                        global_of(region, &target),
                        &rlv,
                        &mut commands,
                        &mut effects,
                    );
                }
            }
            ChatCommand::DrawDistance(amount) => {
                if let Some(settings) = effects.settings.as_mut() {
                    let current = settings
                        .store()
                        .get_f32(SETTING_DRAW_DISTANCE)
                        .unwrap_or(0.0);
                    let distance = amount.resolve(current);
                    settings.set(
                        sl_settings::Scope::Global,
                        SETTING_DRAW_DISTANCE,
                        sl_settings::SettingValue::F32(distance),
                    );
                    said.push(Report::DrawDistanceSet(format!("{distance:.0}")));
                }
            }
            ChatCommand::DrawDistanceGesture => said.push(Report::DrawDistanceGestureObsolete),
            ChatCommand::TeleportToCamera => {
                if let Some((eye, _ahead, _roll)) = facts.camera() {
                    teleport_to(eye, &rlv, &mut commands, &mut effects);
                }
            }
            ChatCommand::Media { url, media_type } => {
                effects.media.write(PlayParcelMediaUrl {
                    url: url.clone(),
                    mime: media_type.clone(),
                });
            }
            ChatCommand::Music(url) => {
                effects.music.write(PlayMusicUrl { url: url.clone() });
            }
            ChatCommand::Bandwidth(kbps) => {
                if let Some(settings) = effects.settings.as_mut() {
                    settings.set(
                        sl_settings::Scope::Global,
                        SETTING_MAX_BANDWIDTH,
                        sl_settings::SettingValue::F32(to_f32(f64::from(*kbps))),
                    );
                }
                said.push(Report::BandwidthSet(*kbps));
            }
            ChatCommand::KeyToName(key) => {
                if let Some(key) = key {
                    effects.pending.0.push(AgentKey::from(*key));
                }
            }
            ChatCommand::Touch(key) => {
                if let Some(key) = key {
                    match object_in_view(&facts, *key) {
                        None => said.push(Report::ObjectNotFound(key.to_string())),
                        Some(scoped) => {
                            let allowed = rlv.object(scoped).is_none_or(|object| {
                                rlv.allows(|rlv| rlv.can_touch(&object, [0.0; 3]))
                            });
                            if allowed {
                                effects.wire.write(SlCommand(Command::TouchObject {
                                    local_id: scoped,
                                    surface: None,
                                }));
                                said.push(Report::Touched(key.to_string()));
                            }
                        }
                    }
                }
            }
            ChatCommand::SitOn(key) => {
                if let Some(key) = key {
                    match object_in_view(&facts, *key) {
                        None => said.push(Report::ObjectNotFound(key.to_string())),
                        Some(scoped) => {
                            let allowed = rlv.object(scoped).is_none_or(|object| {
                                rlv.allows(|rlv| rlv.can_sit(&object, [0.0; 3]))
                            });
                            if allowed {
                                effects.wire.write(SlCommand(Command::Sit {
                                    target: ObjectKey::from(*key),
                                    offset: Vector {
                                        x: 0.0,
                                        y: 0.0,
                                        z: 0.0,
                                    },
                                }));
                                said.push(Report::SatOn(key.to_string()));
                            }
                        }
                    }
                }
            }
            ChatCommand::StandUp => {
                if rlv.allows(|rlv| rlv.can_stand()) {
                    effects.wire.write(SlCommand(Command::Stand));
                    said.push(Report::StandingUp);
                }
            }
            ChatCommand::HoverUp | ChatCommand::HoverDown | ChatCommand::HoverReset => {
                let current = current_hover(&facts);
                let step = effects
                    .settings
                    .as_deref()
                    .and_then(|settings| settings.store().get_f32(SETTING_HOVER_STEP).ok())
                    .unwrap_or(0.05);
                let height = match command {
                    ChatCommand::HoverUp => current + step,
                    ChatCommand::HoverDown => current - step,
                    _reset => 0.0,
                };
                set_hover(height, &mut effects);
            }
            ChatCommand::Hover(value) => match value {
                None => said.push(Report::HoverUsage),
                Some(Some(amount)) => {
                    let height = amount.resolve(current_hover(&facts));
                    set_hover(height, &mut effects);
                }
                Some(None) => {}
            },
            ChatCommand::OfferTeleport(key) => {
                if let Some(key) = key {
                    effects.wire.write(SlCommand(Command::OfferTeleport {
                        targets: vec![AgentKey::from(*key)],
                        message: OFFER_MESSAGE.to_owned(),
                    }));
                    said.push(Report::TeleportOffered(format!(
                        "secondlife:///app/agent/{key}/inspect"
                    )));
                }
            }
            ChatCommand::Ground(offset) => {
                if let Some((region, position)) = facts.agent() {
                    let terrain = facts
                        .terrain
                        .as_ref()
                        .and_then(|terrain| terrain.land_height(region, position.x, position.y));
                    if let Some(terrain) = terrain {
                        let z = offset.map_or(terrain, |offset| (terrain + offset).max(terrain));
                        let target = Vector { z, ..position };
                        hop_to(
                            global_of(region, &target),
                            &rlv,
                            &mut commands,
                            &mut effects,
                        );
                    }
                }
            }
            ChatCommand::Height(height) => {
                if let (Some(height), Some((region, position))) = (height, facts.agent()) {
                    let target = Vector {
                        z: height.resolve(position.z),
                        ..position
                    };
                    hop_to(
                        global_of(region, &target),
                        &rlv,
                        &mut commands,
                        &mut effects,
                    );
                }
            }
            ChatCommand::TeleportHome => {
                if rlv.allows(|rlv| rlv.can_teleport_via_landmark(true)) {
                    effects
                        .wire
                        .write(SlCommand(Command::TeleportViaLandmark { landmark: None }));
                }
            }
            ChatCommand::RezPlatform(width) => {
                if rlv.allows(|rlv| rlv.can_rez()) {
                    rez_platform(*width, &facts, &mut effects);
                }
            }
            ChatCommand::MapTo(target) => {
                if let Some((region, position)) = target {
                    let keep = effects
                        .settings
                        .as_deref()
                        .and_then(|settings| {
                            settings.store().get_bool(SETTING_MAP_TO_KEEP_POS).ok()
                        })
                        .unwrap_or(false);
                    let (x, y, z) = map_to_position(*position, keep, &facts);
                    effects.slurls.write(DispatchSlurl {
                        url: format!(
                            "secondlife:///app/teleport/{}/{x}/{y}/{z}",
                            escape_region(region)
                        ),
                    });
                }
            }
            ChatCommand::Calc(expression) => {
                let expression = expression.to_uppercase();
                let rng = &mut effects.rng;
                let (substituted, refused) = substitute_rand(&expression, |span| rng.below(span));
                said.extend(refused.into_iter().map(Report::CalcRandError));
                said.push(match evaluate(&substituted) {
                    Ok(value) => Report::CalcResult {
                        expression,
                        result: format_float(value),
                    },
                    Err(_error) => Report::CalcFailed,
                });
            }
            ChatCommand::TeleportToAvatar(name) => {
                if let Some(global) = name
                    .as_deref()
                    .and_then(|name| facts.avatar_named(name))
                    .and_then(|agent| facts.avatar_global(agent))
                {
                    teleport_to(global, &rlv, &mut commands, &mut effects);
                }
            }
            ChatCommand::TrackPosition(target) => {
                said.push(track(target.as_deref(), &facts, &display, &mut effects));
            }
            ChatCommand::ClearChat => {
                effects.clears.write(ClearNearbyChat);
            }
            ChatCommand::CopyCamera => said.push(copy_camera(&facts, &mut effects)),
            ChatCommand::PasteCamera(spec) => {
                said.push(match spec {
                    None => Report::CameraParseError,
                    Some(spec) => paste_camera(spec, &facts, &mut effects),
                });
            }
            ChatCommand::RollDice(words) => {
                let words: Vec<&str> = words.iter().map(String::as_str).collect();
                let rng = &mut effects.rng;
                said.extend(
                    dice::roll(&words, |faces| rng.below(faces))
                        .into_iter()
                        .map(Report::Dice),
                );
            }
            ChatCommand::AnimationOverrider(Some(AoCommand::Sits(value))) => {
                effects.ao_sits.write(SetAoSitOverride(*value));
            }
            ChatCommand::AnimationOverrider(Some(switch)) => {
                let on = *switch == AoCommand::On;
                if let Some(settings) = effects.settings.as_deref_mut() {
                    let was = settings.store().get_bool(SETTING_USE_AO).unwrap_or(false);
                    settings.set_account(SETTING_USE_AO, sl_settings::SettingValue::Bool(on));
                    // Said only when it changes (FIRE-24160).
                    if was != on {
                        said.push(if on {
                            Report::AoEnabled
                        } else {
                            Report::AoDisabled
                        });
                    }
                }
            }
            ChatCommand::AnimationOverrider(None) => {}
        }
        for report in &said {
            reports.say(report, effects.settings.as_deref(), &mut effects.wire);
        }
    }
}

/// The object with grid-wide key `key`, when it is in view.
fn object_in_view(facts: &Facts, key: Uuid) -> Option<sl_client_bevy::ScopedObjectId> {
    facts
        .objects
        .as_ref()?
        .scoped_by_full_id(key)
        .into_iter()
        .next()
}

/// The agent's hover height as the grid last stated it.
fn current_hover(facts: &Facts) -> f32 {
    facts
        .own()
        .zip(facts.avatars.as_deref())
        .map_or(0.0, |(own, avatars)| avatars.hover_offset(own))
}

/// Ask the grid for the hover height `height`, kept within the grid's range.
fn set_hover(height: f32, effects: &mut Effects) {
    let preferences = AgentPreferences {
        hover_height: Some(f64::from(height.clamp(MIN_HOVER_Z, MAX_HOVER_Z))),
        ..AgentPreferences::default()
    };
    effects
        .wire
        .write(SlCommand(Command::SetAgentPreferences(Box::new(
            preferences,
        ))));
}

/// Rez `rezplat`'s platform under the agent (`cmdline_rezplat`): a flat
/// metal box `width` (or `FSCmdLinePlatformSize`) on a side, clamped to the
/// prim size limits, a third of a second ahead along the agent's velocity
/// and 2.5 m below it, set to the active group.
fn rez_platform(width: Option<f32>, facts: &Facts, effects: &mut Effects) {
    let Some((_region, position)) = facts.agent() else {
        return;
    };
    let saved = effects
        .settings
        .as_deref()
        .and_then(|settings| settings.store().get_f32(SETTING_PLATFORM_SIZE).ok())
        .unwrap_or(30.0);
    let side = width.unwrap_or(saved).clamp(MIN_PLATFORM, MAX_PLATFORM);
    let velocity = facts.velocity();
    let ahead = Vector {
        x: velocity.x.mul_add(PLATFORM_LEAD, position.x),
        y: velocity.y.mul_add(PLATFORM_LEAD, position.y),
        z: velocity.z.mul_add(PLATFORM_LEAD, position.z),
    };
    let mut shape = PrimShape::cube(Vector {
        z: ahead.z - PLATFORM_DROP,
        ..ahead.clone()
    });
    shape.material = Material::Metal;
    if ahead.z > BUILD_CEILING {
        shape.add_flags = prim_flags::CREATE_SELECTED;
    }
    shape.scale = Vector {
        x: side,
        y: side,
        z: PLATFORM_THICKNESS,
    };
    effects.wire.write(SlCommand(Command::RezObject {
        shape,
        group_id: facts.groups.as_deref().and_then(GroupsModel::active),
    }));
}

/// Where `mapto` lands: the coordinates typed, else the agent's own position
/// with `FSCmdLineMapToKeepPos` on, else the region's centre on the ground.
fn map_to_position(position: MapToPosition, keep: bool, facts: &Facts) -> (i32, i32, i32) {
    match position {
        MapToPosition::Given(x, y, z) => (x, y, z),
        MapToPosition::Default => match facts.agent().filter(|_agent| keep) {
            Some((_region, at)) => (round_i32(at.x), round_i32(at.y), round_i32(at.z)),
            None => (128, 128, 0),
        },
    }
}

/// A region name escaped for a SLURL path segment (`LLWeb::escapeURL`):
/// everything but the unreserved characters is percent-encoded.
fn escape_region(region: &str) -> String {
    let mut escaped = String::with_capacity(region.len());
    for byte in region.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            escaped.push(char::from(byte));
        } else {
            use core::fmt::Write as _;
            let _infallible = write!(escaped, "%{byte:02X}");
        }
    }
    escaped
}

/// `trkpos`: track a typed position in the current region, or an avatar in
/// view by part of its name, on the world map (`cmdline_track`).
fn track(
    target: Option<&str>,
    facts: &Facts,
    display: &RlvDisplayFilter,
    effects: &mut Effects,
) -> Report {
    let Some(target) = target.map(str::trim).filter(|target| !target.is_empty()) else {
        return Report::TrackUsage;
    };
    if target.starts_with('<') {
        let Some(spec) = CameraSpec::parse(target) else {
            return Report::TrackParseError;
        };
        let (Some((region, _position)), Some(name)) = (facts.agent(), facts.region_name()) else {
            return Report::NoValidRegion;
        };
        let [x, y, z] = spec.position.map(round_i32);
        let (east, north) = region.global_coordinates();
        if let Some(tracking) = effects.tracking.as_mut() {
            tracking.target = Some(TrackTarget::Location {
                east: f64::from(east) + f64::from(x),
                north: f64::from(north) + f64::from(y),
                up: to_f32(f64::from(z)),
            });
        }
        return Report::TrackLocation {
            region: name,
            position: format!("<{x}, {y}, {z}>"),
        };
    }
    let Some((agent, avatars)) = facts.avatar_named(target).zip(facts.avatars.as_deref()) else {
        return Report::TrackNotFound(target.to_owned());
    };
    if let Some(tracking) = effects.tracking.as_mut() {
        tracking.target = Some(TrackTarget::Avatar(agent));
    }
    Report::TrackAvatar(display.avatar_label(avatars, agent))
}

/// `cpcampos`: the camera's pose, agent-region-local, onto the clipboard.
fn copy_camera(facts: &Facts, effects: &mut Effects) -> Report {
    let (Some((region, _position)), Some((eye, ahead, roll))) = (facts.agent(), facts.camera())
    else {
        return Report::NoValidRegion;
    };
    let pose = CameraSpec::format(local_to(region, eye), local_to(region, ahead), roll);
    // A failing clipboard is logged, as `copy_to_clipboard` does; the
    // report still names the pose.
    if let Some(clipboard) = effects.clipboard.as_mut()
        && let Err(error) = clipboard.set_text(&pose)
    {
        warn!("could not copy the camera position to the clipboard: {error}");
    }
    Report::CameraCopied(pose)
}

/// `pstcampos`: move the camera to `spec` (`cmdline_apply_camera`), looking
/// at its focus or, without one, the way it looks now — unless that puts it
/// beyond the draw distance from the agent. The roll is reported but not
/// applied: the camera has no roll outside the flycam.
fn paste_camera(spec: &CameraSpec, facts: &Facts, effects: &mut Effects) -> Report {
    let (Some((region, agent)), Some((eye, ahead, roll))) = (facts.agent(), facts.camera()) else {
        return Report::NoValidRegion;
    };
    let position = Vec3::from_array(spec.position);
    let focus = spec.focus.map_or_else(
        || {
            let eye = Vec3::from_array(local_to(region, eye));
            let ahead = Vec3::from_array(local_to(region, ahead));
            plus(position, minus(ahead, eye))
        },
        Vec3::from_array,
    );
    let far_clip = effects
        .settings
        .as_deref()
        .and_then(|settings| settings.store().get_f32(SETTING_DRAW_DISTANCE).ok())
        .unwrap_or(0.0);
    if Vec3::new(agent.x, agent.y, agent.z).distance(position) > far_clip {
        return Report::CameraOutsideDrawDistance;
    }
    let offset = minus(position, focus);
    effects.camera.write(CameraRequest::Look(CameraLook {
        target: CameraLookTarget::RegionPoint(focus.to_array()),
        distance: Some(offset.length()),
        direction: offset.try_normalize().map(|direction| direction.to_array()),
    }));
    Report::CameraPasted(CameraSpec::format(
        spec.position,
        focus.to_array(),
        spec.roll.unwrap_or(roll),
    ))
}

/// Report each `key2name` whose name has resolved — at once when the name
/// cache holds it, else once the lookup answers (`LLAvatarNameCache::get`'s
/// callback) — under its anonym while `@shownames` hides it.
pub(crate) fn report_key_names(
    mut pending: ResMut<PendingKeyNames>,
    mut avatars: Option<ResMut<AvatarState>>,
    display: RlvDisplayFilter,
    settings: Option<Res<ViewerSettings>>,
    mut reports: Reports,
    mut wire: MessageWriter<SlCommand>,
) {
    if pending.0.is_empty() {
        return;
    }
    let Some(avatars) = avatars.as_mut() else {
        return;
    };
    let mut waiting = Vec::new();
    for agent in core::mem::take(&mut pending.0) {
        let Some(name) = avatars
            .name_record(agent)
            .and_then(sl_viewer_world_api::NameRecord::complete_name)
        else {
            avatars.request_name(agent);
            waiting.push(agent);
            continue;
        };
        let name = if display.can_show_name(agent.uuid()) {
            name
        } else {
            RlvDisplayFilter::anonym_of(avatars, agent, &name).to_owned()
        };
        reports.say(
            &Report::KeyToName {
                key: agent.uuid().to_string(),
                name,
            },
            settings.as_deref(),
            &mut wire,
        );
    }
    pending.0 = waiting;
}

#[cfg(test)]
mod tests {
    use super::{escape_region, local_to};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::RegionHandle;

    /// A region name is escaped for a SLURL path.
    #[test]
    fn region_names_are_escaped() {
        assert_eq!(escape_region("Da Boom"), "Da%20Boom");
        assert_eq!(escape_region("Ahern"), "Ahern");
        assert_eq!(escape_region("a/b"), "a%2Fb");
    }

    /// A global point reads back relative to a region's corner.
    #[test]
    fn global_points_are_made_local() {
        let region = RegionHandle::from_grid(1000, 1000);
        let local = local_to(region, [256_000.0 + 12.5, 256_000.0 + 3.0, 40.0]);
        assert_eq!(local.map(super::round_i32), [13, 3, 40]);
        let [east, ..] = local;
        assert!((east - 12.5).abs() < 1e-3, "{local:?}");
    }
}
