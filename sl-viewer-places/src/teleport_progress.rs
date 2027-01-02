//! The **teleport progress overlay** — a centred panel that tracks a teleport
//! from request to arrival, and (the point of this module) resolves every
//! teleport to a clear success **or** failure end state instead of the
//! reference viewer's occasional silent hang.
//!
//! # What it shows
//!
//! A teleport is a multi-step protocol handshake ([`SlSessionEvent::TeleportStarted`] →
//! [`SlSessionEvent::TeleportProgress`] → [`SlSessionEvent::TeleportFinished`] →
//! [`SlSessionEvent::RegionChanged`], or the intra-region [`SlSessionEvent::TeleportLocal`], or the
//! [`SlSessionEvent::TeleportFailed`] error path). The overlay renders the live phase, the
//! elapsed time, the destination (when the initiating surface supplies one), and
//! the simulator's progress messages — more than the reference's opaque progress
//! screen surfaces.
//!
//! # Why a client watchdog
//!
//! The reference viewer can leave a teleport progress screen up forever when the
//! terminal message never arrives. The [`Session`](sl_client_bevy) already arms a
//! 30 s server-timeout that emits [`SlSessionEvent::TeleportFailed`], but a *lost* event
//! (a dropped packet on the failure path) would still hang the UI. So this module
//! adds a **client-side watchdog** on top: a soft threshold that flags a
//! slow-but-live teleport (offering Cancel), and a hard backstop that — if no
//! terminal event has arrived well past the server timeout — force-resolves the
//! overlay to a failure *and* sends [`Command::CancelTeleport`] so the session
//! returns to `Active` and the user is never stuck unable to teleport again.
//!
//! # The shared entry point
//!
//! Any teleport surface can call [`issue_teleport`] to fire the teleport **and**
//! open the overlay with a destination label and a working Retry button in one
//! call — the "one backend, many surfaces" the double-click / minimap / world-map
//! teleports share. Surfaces that write [`Command::Teleport`] directly still get
//! the overlay (the event path opens it), just without the pre-filled label.
//!
//! Reference (Firestorm, read-only): `llstartup` (the teleport progress screen),
//! `llagent` / `llviewermessage` (`TeleportStart` / `TeleportProgress` /
//! `TeleportLocal` / `TeleportFinish` / `TeleportFailed` handling).

use bevy::prelude::*;
use bevy::ui_widgets::Activate;
use bevy_flair::style::components::ClassList;
use sl_viewer_ui_core::skin::text_role;
use sl_viewer_ui_core::skin::{WARN_TEXT_CLASS, set_state_class, text_meaning};

use sl_automation_proto::{TeleportReadout, TeleportState};
use sl_client_bevy::{Command, SlCommand, SlEvent, SlSessionEvent, TeleportFlags};

use crate::i18n::Translator;

use crate::intents::{BeginTeleportFlow, TeleportTarget, issue_teleport};
use crate::maturity_refusal::{MaturityRefusalPlugin, RefusedTeleport, TeleportRefusedForMaturity};
use crate::skin_palette::SkinPalette;
use crate::ui::{UiRoot, UiScaffoldSystems, column, row};
use crate::ui_font::UiFont;
use crate::ui_spawn::{ButtonKind, ButtonSpec, UiLabel, spawn_button as spawn_ui_button};
use crate::ui_text::set_text;
use crate::world_api::MaturityRefusal;
use crate::world_api::rlv::RlvTeleportCancelLock;
use crate::world_api::rlv_gate::RlvGate;

/// Seconds a live teleport may run before the overlay flags it as slow (and
/// nudges the user that they can cancel). Below the server's 30 s timeout so the
/// warning appears *before* the automatic failure, not after.
const SOFT_WATCHDOG_SECS: f64 = 18.0;

/// Seconds a live teleport may run before the client **force-resolves** it to a
/// failure and sends [`Command::CancelTeleport`]. A backstop above the session's
/// 30 s server timeout: it only ever fires if the terminal [`SlSessionEvent::TeleportFailed`]
/// itself was lost, so a hung teleport can never outlast it.
const HARD_WATCHDOG_SECS: f64 = 38.0;

/// Seconds a successful-arrival confirmation lingers before the overlay hides
/// itself, so an arrival reads as a brief acknowledgement rather than a modal.
const SUCCESS_LINGER_SECS: f64 = 2.5;

/// The overlay panel background (a dark, slightly translucent slate).
const PANEL_BG: Color = Color::srgba(0.09, 0.10, 0.13, 0.94);

/// The overlay panel border.
const PANEL_BORDER: Color = Color::srgb(0.30, 0.34, 0.42);

/// The skin class on the progress title. Its outcome states add
/// [`TITLE_SUCCESS_CLASS`] or [`TITLE_FAILED_CLASS`].
const TITLE_CLASS: &str = "sk-teleport-title";

/// The skin class on an arrived title.
const TITLE_SUCCESS_CLASS: &str = "sk-teleport-arrived";

/// The skin class on a failed title.
const TITLE_FAILED_CLASS: &str = "sk-teleport-failed";

/// The colour of the slow-teleport warning line.
const WARN: Color = Color::srgb(0.95, 0.78, 0.40);

/// The detail line under the title — the muted role.
const DETAIL: Color = SkinPalette::FALLBACK.text_muted;

/// A cancel / dismiss button's resting background — the pre-load fallback.
const BUTTON_BG: Color = Color::srgb(0.22, 0.25, 0.31);

/// The Retry button's background — the toolbar's lit blue, so it reads as the
/// affirmative recovery action. Only the pre-load fallback: once styled, the
/// skin's `.sk-button-primary` says it.
const RETRY_BG: Color = Color::srgb(0.22, 0.40, 0.60);

/// Which phase of the handshake the teleport is currently in, for the status line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Phase {
    /// The request was sent; awaiting the first server acknowledgement.
    Requested,
    /// The simulator is reporting progress (`TeleportProgress`).
    InProgress,
    /// The destination was resolved (`TeleportFinish`); the circuit handover to
    /// the new region is underway, awaiting its handshake.
    Arriving,
}

/// How a teleport ended, once it is no longer pending.
#[derive(Debug, Clone)]
enum Outcome {
    /// Still running.
    Pending,
    /// Arrived successfully (intra-region `TeleportLocal`, or a cross-region
    /// `RegionChanged`).
    Succeeded,
    /// Failed — carries the server reason and any extra alert detail.
    Failed {
        /// The primary failure reason (server message / key, or a client message
        /// for the watchdog backstop).
        reason: String,
        /// Extra detail (an `AlertInfo` key's parameters), if any.
        detail: Option<String>,
    },
}

/// The single in-flight (or just-resolved) teleport the overlay renders.
#[derive(Debug, Clone)]
struct Entry {
    /// The viewer clock time (seconds) the flow began.
    started_at: f64,
    /// The viewer clock time (seconds) of the last state change, for elapsed
    /// display and the success-linger timer.
    updated_at: f64,
    /// The current handshake phase.
    phase: Phase,
    /// The last progress message the simulator sent, if any.
    message: Option<String>,
    /// The destination label a surface supplied, if any.
    destination: Option<String>,
    /// How the teleport ended (or [`Outcome::Pending`] while running).
    outcome: Outcome,
    /// Whether the soft watchdog has flagged this teleport as slow.
    stalled: bool,
    /// Whether the simulator said this teleport may not be cancelled (the
    /// `DISABLE_CANCEL` flag of its `TeleportStart` — a forced teleport home,
    /// and every OpenSim teleport on a grid configured that way).
    uncancellable: bool,
    /// The target to re-issue on Retry, if known.
    retry: Option<TeleportTarget>,
}

/// The teleport-flow state the overlay renders: at most one teleport is tracked
/// at a time (a new one replaces the last).
#[derive(Resource, Debug, Default)]
struct TeleportFlow {
    /// The current teleport, or `None` when the overlay is idle/hidden.
    entry: Option<Entry>,
}

impl TeleportFlow {
    /// Begin (or restart) a pending teleport at `now`, carrying an optional
    /// destination label and Retry target.
    fn begin(&mut self, now: f64, destination: Option<String>, retry: Option<TeleportTarget>) {
        self.entry = Some(Entry {
            started_at: now,
            updated_at: now,
            phase: Phase::Requested,
            message: None,
            destination,
            outcome: Outcome::Pending,
            stalled: false,
            uncancellable: false,
            retry,
        });
    }

    /// Ensure a pending entry exists (opening a bare one at `now` if a teleport
    /// event arrived without a preceding [`BeginTeleportFlow`]), then return it.
    fn pending_entry(&mut self, now: f64) -> &mut Entry {
        if !matches!(
            self.entry.as_ref().map(|entry| &entry.outcome),
            Some(Outcome::Pending)
        ) {
            self.begin(now, None, None);
        }
        // Just ensured above (the fallback is never actually inserted).
        self.entry.get_or_insert(Entry {
            started_at: now,
            updated_at: now,
            phase: Phase::Requested,
            message: None,
            destination: None,
            outcome: Outcome::Pending,
            stalled: false,
            uncancellable: false,
            retry: None,
        })
    }
}

/// The teleport the overlay tracks, as automation reads it: idle when it shows
/// none, else its phase or how it ended, the destination the surface named, the
/// last progress message and whether the watchdog judged it slow.
///
/// A viewer's probe source (`sl_viewer_automation::ProbeSources`); `None` in an
/// app without the overlay.
pub fn teleport_readout(world: &mut World) -> Option<TeleportReadout> {
    let flow = world.get_resource::<TeleportFlow>()?;
    let Some(entry) = &flow.entry else {
        return Some(TeleportReadout {
            state: TeleportState::Idle,
            destination: None,
            message: None,
            stalled: false,
        });
    };
    let state = match &entry.outcome {
        Outcome::Pending => match entry.phase {
            Phase::Requested => TeleportState::Requested,
            Phase::InProgress => TeleportState::InProgress,
            Phase::Arriving => TeleportState::Arriving,
        },
        Outcome::Succeeded => TeleportState::Succeeded,
        Outcome::Failed { reason, detail } => TeleportState::Failed {
            reason: reason.clone(),
            detail: detail.clone(),
        },
    };
    Some(TeleportReadout {
        state,
        destination: entry.destination.clone(),
        message: entry.message.clone(),
        stalled: entry.stalled,
    })
}

/// A marker on the overlay's root container.
#[derive(Component)]
struct OverlayRoot;

/// A marker on the overlay's title text.
#[derive(Component)]
struct OverlayTitle;

/// A marker on the overlay's status (phase) line.
#[derive(Component)]
struct OverlayStatus;

/// A marker on the overlay's detail (destination + elapsed) line.
#[derive(Component)]
struct OverlayDetail;

/// A marker on the overlay's message / warning line.
#[derive(Component)]
struct OverlayMessage;

/// Which action an overlay button performs.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum OverlayButton {
    /// Cancel the in-progress teleport ([`Command::CancelTeleport`]).
    Cancel,
    /// Dismiss the overlay after a terminal outcome.
    Dismiss,
    /// Re-issue the last teleport after a failure.
    Retry,
}

/// The teleport progress overlay plugin: registers the flow resource and the
/// [`BeginTeleportFlow`] message, spawns the (hidden) overlay once, and keeps it
/// current from the teleport events and the watchdog.
#[derive(Debug, Clone, Copy, Default)]
pub struct TeleportProgressPlugin;

impl Plugin for TeleportProgressPlugin {
    /// Wire the resource, message, spawn, and the per-frame ingest / watchdog /
    /// render systems.
    fn build(&self, app: &mut App) {
        app.add_plugins(MaturityRefusalPlugin)
            .init_resource::<TeleportFlow>()
            .init_resource::<RlvTeleportCancelLock>()
            .add_message::<BeginTeleportFlow>()
            .add_systems(Startup, spawn_overlay.after(UiScaffoldSystems::SpawnRoot))
            .add_systems(
                Update,
                (ingest_begin, ingest_events, watchdog, render_overlay).chain(),
            );
    }
}

/// Spawn the hidden overlay: a full-screen, non-blocking centring container with
/// a single panel of text lines and a button row, built **once** and updated in
/// place thereafter (never despawned/respawned).
fn spawn_overlay(mut commands: Commands, root: Res<UiRoot>) {
    let overlay = commands
        .spawn((
            OverlayRoot,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(0.0),
                left: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                // A little below the top edge, so it does not fight the top bar.
                align_items: AlignItems::Center,
                padding: UiRect::top(Val::Percent(12.0)),
                ..default()
            },
            // Never blocks the world: only the panel itself takes clicks.
            Pickable::IGNORE,
            GlobalZIndex(900),
            Visibility::Hidden,
            Name::new("teleport-overlay"),
            ChildOf(root.0),
        ))
        .id();

    let panel = commands
        .spawn((
            Node {
                padding: UiRect::axes(Val::Px(18.0), Val::Px(14.0)),
                border: UiRect::all(Val::Px(1.0)),
                max_width: Val::Px(440.0),
                align_items: AlignItems::Stretch,
                // The panel sits at the top of the centring container.
                align_self: AlignSelf::FlexStart,
                border_radius: BorderRadius::all(Val::Px(6.0)),
                ..column(Val::Px(6.0))
            },
            BackgroundColor(PANEL_BG),
            BorderColor::all(PANEL_BORDER),
            Name::new("teleport-overlay-panel"),
            ChildOf(overlay),
        ))
        .id();

    commands.spawn((
        OverlayTitle,
        Text::new(""),
        UiFont::Sans.at(16.0),
        ClassList::new_with_classes([TITLE_CLASS]),
        TextLayout::no_wrap(),
        ChildOf(panel),
    ));
    commands.spawn((
        OverlayStatus,
        Text::new(""),
        UiFont::Sans.at(13.0),
        text_role(DETAIL),
        ChildOf(panel),
    ));
    commands.spawn((
        OverlayDetail,
        Text::new(""),
        UiFont::Sans.at(12.0),
        text_role(DETAIL),
        ChildOf(panel),
    ));
    commands.spawn((
        OverlayMessage,
        Text::new(""),
        UiFont::Sans.at(12.0),
        text_meaning(WARN, WARN_TEXT_CLASS),
        ChildOf(panel),
    ));

    let button_row = commands
        .spawn((
            Node {
                margin: UiRect::top(Val::Px(4.0)),
                justify_content: JustifyContent::FlexEnd,
                ..row(Val::Px(8.0))
            },
            Name::new("teleport-overlay-buttons"),
            ChildOf(panel),
        ))
        .id();

    spawn_button(&mut commands, button_row, OverlayButton::Retry, "Retry");
    spawn_button(&mut commands, button_row, OverlayButton::Cancel, "Cancel");
    spawn_button(&mut commands, button_row, OverlayButton::Dismiss, "Dismiss");
}

/// Spawn one overlay button of `kind` with `label`, hidden until its outcome
/// calls for it.
fn spawn_button(commands: &mut Commands, row: Entity, kind: OverlayButton, label: &str) {
    // Retry is the recovery the failure is asking for; Cancel and Dismiss
    // only close the overlay.
    let primary = matches!(kind, OverlayButton::Retry);
    let spec = ButtonSpec::bordered(
        UiLabel::literal(label),
        match kind {
            OverlayButton::Cancel => "teleport-button:cancel",
            OverlayButton::Dismiss => "teleport-button:dismiss",
            OverlayButton::Retry => "teleport-button:retry",
        },
    )
    .kind(ButtonKind::Headless)
    .tab_index(0)
    .padding(12.0, 5.0)
    .colors(if primary { RETRY_BG } else { BUTTON_BG }, PANEL_BORDER)
    .label_color(Color::WHITE)
    .no_wrap()
    .layout(|node| {
        node.align_items = AlignItems::Center;
        node.justify_content = JustifyContent::Center;
        // Sized to its label and never compressed below it.
        node.flex_shrink = 0.0;
    });
    let spec = if primary { spec.primary() } else { spec };
    let button = spawn_ui_button(commands, row, spec).button;
    commands
        .entity(button)
        .insert((kind, Visibility::Hidden))
        .observe(on_overlay_button);
}

/// Open the overlay from an initiating surface's [`BeginTeleportFlow`].
fn ingest_begin(
    time: Res<Time>,
    mut begins: MessageReader<BeginTeleportFlow>,
    mut flow: ResMut<TeleportFlow>,
) {
    let now = time.elapsed_secs_f64();
    for begin in begins.read() {
        flow.begin(now, begin.destination.clone(), begin.retry.clone());
    }
}

/// The Fluent key of the text for a progress line the simulator sent as a
/// **key** — the reference viewer's `teleport_strings.xml` progress set, which
/// Second Life uses (`resolving`, `sending_home`, …). `None` for anything else:
/// OpenSim sends no progress line at all, and Second Life's second line is the
/// finished sentence `Sending to destination.`, shown as it came.
fn progress_text_key(message: &str) -> Option<&'static str> {
    Some(match message {
        "sending_dest" => "teleport-progress-sending-dest",
        "redirecting" => "teleport-progress-redirecting",
        "relaying" => "teleport-progress-relaying",
        "sending_home" => "teleport-progress-sending-home",
        "sending_landmark" => "teleport-progress-sending-landmark",
        "completing" => "teleport-progress-completing",
        "resolving" => "teleport-progress-resolving",
        "contacting" => "teleport-progress-contacting",
        "arriving" => "teleport-progress-arriving",
        "requesting" => "teleport-progress-requesting",
        "pending" => "teleport-progress-pending",
        _other => return None,
    })
}

/// The text a failed teleport is explained with.
///
/// The two grids say why differently. OpenSim's reason is an English sentence
/// and is shown as it came. Second Life's is usually a **key** (`no_host`,
/// `nolandmark_tport`), repeated in the alert — or, for a refusal with a text
/// of its own, an alert key (`RegionTPAccessBlocked`) beside a sentence. A key
/// the notification catalogue knows is shown as that entry's text, resolved by
/// `resolve`; where the entry wants arguments this line does not have, the
/// simulator's own sentence stands instead.
fn failure_reason(
    reason: &str,
    alert_key: Option<&str>,
    resolve: impl Fn(&'static str) -> String,
) -> String {
    let reason = reason.trim();
    let known = alert_key
        .into_iter()
        .chain(core::iter::once(reason))
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .find_map(crate::notifications::template);
    match known {
        Some(entry) => {
            let text = resolve(entry.message_key);
            let reason_is_a_sentence =
                !reason.is_empty() && crate::notifications::template(reason).is_none();
            if text.contains('[') && reason_is_a_sentence {
                reason.to_owned()
            } else {
                text
            }
        }
        None if reason.is_empty() => "The teleport could not be completed.".to_owned(),
        None => reason.to_owned(),
    }
}

/// Whether a failure's alert key says the teleport ended because the client
/// cancelled it — Second Life's answer to a `TeleportCancel` (OpenSim sends
/// none: it either completes the teleport or drops it without a word).
fn confirms_a_cancel(alert_key: Option<&str>) -> bool {
    alert_key.is_some_and(|key| key.trim() == "TPCancelled")
}

/// Fold the incoming teleport events into the flow state.
fn ingest_events(
    time: Res<Time>,
    translator: Translator,
    mut events: MessageReader<SlEvent>,
    mut flow: ResMut<TeleportFlow>,
    mut ui_sound: MessageWriter<crate::ui_sounds::PlayUiSound>,
    mut rlv_lock: ResMut<RlvTeleportCancelLock>,
    mut maturity: MessageWriter<TeleportRefusedForMaturity>,
) {
    let now = time.elapsed_secs_f64();
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::TeleportStarted { flags } => {
                let entry = flow.pending_entry(now);
                // A start handled after the finish must not move it back.
                entry.phase = entry.phase.max(Phase::Requested);
                // The grid's flag, or RLV holding the user to a teleport it
                // set going (`process_teleport_start`'s `getCanCancelTp`).
                entry.uncancellable =
                    flags.contains(TeleportFlags::DISABLE_CANCEL) || rlv_lock.is_locked();
                entry.updated_at = now;
                // The reference viewer's "teleport out" chime as the flow begins.
                ui_sound.write(crate::ui_sounds::PlayUiSound(
                    crate::ui_sounds::UiSound::TeleportOut,
                ));
            }
            SlSessionEvent::TeleportProgress { message, .. } => {
                let entry = flow.pending_entry(now);
                entry.phase = entry.phase.max(Phase::InProgress);
                entry.message = (!message.is_empty()).then(|| {
                    progress_text_key(message)
                        .map_or_else(|| message.clone(), |key| translator.get(key))
                });
                entry.updated_at = now;
            }
            SlSessionEvent::TeleportFinished { .. } => {
                let entry = flow.pending_entry(now);
                entry.phase = Phase::Arriving;
                entry.updated_at = now;
            }
            SlSessionEvent::TeleportLocal { .. } => {
                let entry = flow.pending_entry(now);
                entry.outcome = Outcome::Succeeded;
                entry.updated_at = now;
                rlv_lock.release();
            }
            SlSessionEvent::RegionChanged { .. } => {
                // `RegionChanged` also fires for a seamless vehicle crossing; only
                // treat it as an arrival when a teleport is actually pending.
                if matches!(
                    flow.entry.as_ref().map(|entry| &entry.outcome),
                    Some(Outcome::Pending)
                ) {
                    let entry = flow.pending_entry(now);
                    entry.outcome = Outcome::Succeeded;
                    entry.updated_at = now;
                    rlv_lock.release();
                }
            }
            SlSessionEvent::TeleportFailed { alert_info, .. }
                if confirms_a_cancel(alert_info.as_ref().map(|info| info.message.as_str())) =>
            {
                // The grid's answer to a cancel is the cancel having worked,
                // not a teleport having failed: the display the Cancel button
                // closed stays closed, and one still open closes.
                flow.entry = None;
                rlv_lock.release();
            }
            SlSessionEvent::TeleportFailed { reason, alert_info } => {
                rlv_lock.release();
                // A destination rated above the agent's preference is a
                // question, with a remedy the overlay's Retry is not.
                if let Some(refusal) = alert_info.as_ref().and_then(MaturityRefusal::from_alert) {
                    let entry = flow.entry.take();
                    maturity.write(TeleportRefusedForMaturity {
                        refusal,
                        teleport: entry.and_then(|entry| {
                            Some(RefusedTeleport {
                                target: entry.retry?,
                                destination: entry.destination,
                            })
                        }),
                    });
                    continue;
                }
                // The key and its parameters stay on the page under the text
                // they resolved to: when a teleport fails, what the simulator
                // actually said is the detail worth having.
                let detail = alert_info.as_ref().and_then(|info| {
                    let params = info.extra_params.trim();
                    let key = info.message.trim();
                    match (key.is_empty(), params.is_empty()) {
                        (true, true) => None,
                        (false, true) => Some(key.to_owned()),
                        (true, false) => Some(params.to_owned()),
                        (false, false) => Some(format!("{key} ({params})")),
                    }
                });
                let text = failure_reason(
                    reason,
                    alert_info.as_ref().map(|info| info.message.as_str()),
                    |key| translator.get(key),
                );
                let entry = flow.pending_entry(now);
                entry.outcome = Outcome::Failed {
                    reason: text,
                    detail,
                };
                entry.updated_at = now;
            }
            _ => {}
        }
    }
}

/// The client watchdog: flag a slow teleport, and — well past the server timeout
/// — force a hung teleport to a failure and recover the session with
/// [`Command::CancelTeleport`] so the user is never stuck.
fn watchdog(
    time: Res<Time>,
    mut flow: ResMut<TeleportFlow>,
    mut commands: MessageWriter<SlCommand>,
) {
    let now = time.elapsed_secs_f64();
    let Some(entry) = flow.entry.as_mut() else {
        return;
    };
    if !matches!(entry.outcome, Outcome::Pending) {
        return;
    }
    let elapsed = (now - entry.started_at).max(0.0);
    if elapsed >= HARD_WATCHDOG_SECS {
        entry.outcome = Outcome::Failed {
            reason: "The teleport did not complete in time.".to_owned(),
            detail: Some(
                "No response from the destination region — the request was cancelled.".to_owned(),
            ),
        };
        entry.updated_at = now;
        // Recover the session out of its `Teleporting` state so further teleports
        // are accepted again.
        commands.write(SlCommand(Command::CancelTeleport));
    } else if elapsed >= SOFT_WATCHDOG_SECS && !entry.stalled {
        entry.stalled = true;
        entry.updated_at = now;
    }
}

/// The observer for the overlay buttons: Cancel aborts a pending teleport,
/// Dismiss clears a resolved one, Retry re-issues the last teleport.
fn on_overlay_button(
    activate: On<Activate>,
    buttons: Query<&OverlayButton>,
    mut flow: ResMut<TeleportFlow>,
    mut commands: MessageWriter<SlCommand>,
    mut begin: MessageWriter<BeginTeleportFlow>,
    rlv: RlvGate,
    mut world: Commands,
) {
    let Ok(kind) = buttons.get(activate.entity) else {
        return;
    };
    match kind {
        OverlayButton::Cancel => {
            commands.write(SlCommand(Command::CancelTeleport));
            flow.entry = None;
        }
        OverlayButton::Dismiss => {
            flow.entry = None;
        }
        OverlayButton::Retry => {
            let retry = flow.entry.as_ref().and_then(|entry| entry.retry.clone());
            let destination = flow
                .entry
                .as_ref()
                .and_then(|entry| entry.destination.clone());
            // A restriction that arrived since the first attempt holds the
            // retry too.
            if let Some(target) = retry
                && rlv.check_teleport_to(target.region_handle, &target.position, &mut world)
            {
                issue_teleport(&mut commands, &mut begin, target, destination);
            }
        }
    }
}

/// The overlay's parts, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the root whose visibility is
/// the overlay itself, the title, the status and detail lines, the message /
/// warning line, and the buttons.
///
/// The `Without<>` filters are what make the per-part queries disjoint, which is
/// what Bevy's borrow rules want when several of them mention `Text`.
#[expect(
    clippy::type_complexity,
    reason = "the disjoint per-part text / visibility queries need Without<> filters to \
              satisfy Bevy's borrow rules; a type alias per part would not read clearer"
)]
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct OverlayParts<'w, 's> {
    /// The overlay root, whose visibility is the overlay's own.
    root: Query<'w, 's, &'static mut Visibility, With<OverlayRoot>>,
    /// The title line and its colour.
    titles: Query<'w, 's, (&'static mut Text, &'static mut ClassList), With<OverlayTitle>>,
    /// The status line.
    statuses: Query<'w, 's, &'static mut Text, (With<OverlayStatus>, Without<OverlayTitle>)>,
    /// The detail line.
    details: Query<
        'w,
        's,
        &'static mut Text,
        (
            With<OverlayDetail>,
            Without<OverlayTitle>,
            Without<OverlayStatus>,
        ),
    >,
    /// The message / warning line, which hides when there is nothing to say.
    messages: Query<
        'w,
        's,
        (&'static mut Text, &'static mut Visibility),
        (
            With<OverlayMessage>,
            Without<OverlayRoot>,
            Without<OverlayTitle>,
            Without<OverlayStatus>,
            Without<OverlayDetail>,
        ),
    >,
    /// The buttons, shown per flow phase.
    overlay_buttons: Query<
        'w,
        's,
        (&'static OverlayButton, &'static mut Visibility),
        (
            Without<OverlayRoot>,
            Without<OverlayMessage>,
            Without<OverlayTitle>,
        ),
    >,
}

/// Render the overlay from the flow state: title colour + text, status, detail,
/// message/warning line, button visibility, and the whole overlay's visibility;
/// auto-hide a success confirmation after it has lingered.
fn render_overlay(time: Res<Time>, mut flow: ResMut<TeleportFlow>, parts: OverlayParts) {
    let OverlayParts {
        mut root,
        mut titles,
        mut statuses,
        mut details,
        mut messages,
        mut overlay_buttons,
    } = parts;
    let now = time.elapsed_secs_f64();

    // Auto-hide a lingering success confirmation.
    if let Some(entry) = flow.entry.as_ref()
        && matches!(entry.outcome, Outcome::Succeeded)
        && now - entry.updated_at >= SUCCESS_LINGER_SECS
    {
        flow.entry = None;
    }

    // The idle case is nearly every frame of a session, so the root's
    // visibility goes through `set_shown`: an unguarded write would mark it
    // `Changed<Visibility>` on each of them and re-run visibility propagation
    // for the whole overlay for nothing.
    let Some(entry) = flow.entry.as_ref() else {
        if let Ok(visibility) = root.single_mut() {
            set_shown(visibility, false);
        }
        return;
    };

    if let Ok(visibility) = root.single_mut() {
        set_shown(visibility, true);
    }

    let elapsed = (now - entry.started_at).max(0.0);
    let title_text = match &entry.outcome {
        Outcome::Pending => "Teleporting…",
        Outcome::Succeeded => "Arrived",
        Outcome::Failed { .. } => "Teleport failed",
    };
    if let Ok((mut text, mut classes)) = titles.single_mut() {
        set_text(&mut text, title_text);
        // Arrived and failed are the skin's to retune — a colour-blind overlay
        // remapping green/red is the reason these are roles and not constants,
        // the same reason `--gain` / `--loss` are. In flight neither class is
        // on, so the title rests on `.sk-teleport-title`.
        set_state_class(
            &mut classes,
            TITLE_SUCCESS_CLASS,
            matches!(entry.outcome, Outcome::Succeeded),
        );
        set_state_class(
            &mut classes,
            TITLE_FAILED_CLASS,
            matches!(entry.outcome, Outcome::Failed { .. }),
        );
    }

    if let Ok(mut text) = statuses.single_mut() {
        set_text(&mut text, &status_line(entry));
    }
    if let Ok(mut text) = details.single_mut() {
        set_text(&mut text, &detail_line(entry, elapsed));
    }

    // The message / warning line: the failure detail, the slow warning, or the
    // simulator's latest progress message — hidden when there is nothing to say.
    if let Ok((mut text, visibility)) = messages.single_mut() {
        let line = message_line(entry);
        if let Some(line) = &line {
            set_text(&mut text, line);
        }
        set_shown(visibility, line.is_some());
    }

    // Buttons: Cancel while pending, Dismiss + (when possible) Retry on failure,
    // nothing on a fleeting success.
    for (kind, visibility) in &mut overlay_buttons {
        let wanted = match kind {
            OverlayButton::Cancel => offers_cancel(entry),
            OverlayButton::Dismiss => matches!(entry.outcome, Outcome::Failed { .. }),
            OverlayButton::Retry => {
                matches!(entry.outcome, Outcome::Failed { .. }) && entry.retry.is_some()
            }
        };
        set_shown(visibility, wanted);
    }
}

/// Show (`Inherited`) or hide `visibility`, writing only when that changes it,
/// so a frame on which nothing moved leaves the component's change tick alone.
fn set_shown(mut visibility: Mut<'_, Visibility>, shown: bool) {
    let _changed = visibility.set_if_neq(if shown {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    });
}

/// Whether the overlay offers Cancel: while pending, unless the simulator ruled
/// it out, and not once the `TeleportFinish` has arrived, because the grid has
/// then already moved the agent.
fn offers_cancel(entry: &Entry) -> bool {
    matches!(entry.outcome, Outcome::Pending)
        && !entry.uncancellable
        && entry.phase != Phase::Arriving
}

/// The status (phase) line for `entry`.
fn status_line(entry: &Entry) -> String {
    match &entry.outcome {
        Outcome::Succeeded => "You have arrived.".to_owned(),
        Outcome::Failed { .. } => "The teleport was not completed.".to_owned(),
        Outcome::Pending => match entry.phase {
            Phase::Requested => "Requesting teleport…".to_owned(),
            Phase::InProgress => "Teleport in progress…".to_owned(),
            Phase::Arriving => "Arriving at the destination region…".to_owned(),
        },
    }
}

/// The detail line (destination + elapsed) for `entry`.
fn detail_line(entry: &Entry, elapsed: f64) -> String {
    let seconds = elapsed.round().max(0.0);
    match &entry.destination {
        Some(destination) if matches!(entry.outcome, Outcome::Pending) => {
            format!("To {destination} · {seconds:.0}s")
        }
        Some(destination) => format!("To {destination}"),
        None if matches!(entry.outcome, Outcome::Pending) => format!("{seconds:.0}s elapsed"),
        None => String::new(),
    }
}

/// The message / warning line for `entry`, or `None` when there is nothing to
/// show. Failure detail wins, then the slow-teleport warning, then the
/// simulator's latest progress message.
fn message_line(entry: &Entry) -> Option<String> {
    match &entry.outcome {
        Outcome::Failed { reason, detail } => Some(match detail {
            Some(detail) => format!("{reason}\n{detail}"),
            None => reason.clone(),
        }),
        Outcome::Succeeded => None,
        Outcome::Pending => {
            if entry.stalled {
                Some("This is taking longer than usual — you can cancel and try again.".to_owned())
            } else {
                entry.message.clone()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Entry, Outcome, OverlayButton, OverlayMessage, OverlayRoot, Phase, TeleportFlow,
        confirms_a_cancel, detail_line, failure_reason, message_line, offers_cancel,
        progress_text_key, render_overlay, status_line, teleport_readout, watchdog,
    };
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::prelude::{
        App, Changed, Entity, Last, Messages, Query, ResMut, Resource, Text, Time, Update,
        Visibility, World,
    };
    use core::time::Duration;
    use pretty_assertions::assert_eq;
    use sl_automation_proto::{TeleportReadout, TeleportState};
    use sl_client_bevy::SlCommand;

    /// A teleport RLV holds the user to offers no Cancel from its start, and
    /// the hold ends with the teleport, so the next one may be cancelled.
    #[test]
    fn an_rlv_held_teleport_offers_no_cancel_until_it_ends() -> Result<(), String> {
        use super::{RlvTeleportCancelLock, ingest_events};
        use crate::ui_sounds::PlayUiSound;
        use sl_client_bevy::{SlEvent, SlSessionEvent, TeleportFlags};

        let mut app = App::new();
        crate::i18n::install_untranslated(&mut app);
        app.init_resource::<Time>()
            .init_resource::<TeleportFlow>()
            .init_resource::<RlvTeleportCancelLock>()
            .add_message::<SlEvent>()
            .add_message::<PlayUiSound>()
            .add_message::<crate::maturity_refusal::TeleportRefusedForMaturity>()
            .add_systems(Update, ingest_events);
        let start = || {
            SlEvent(SlSessionEvent::TeleportStarted {
                flags: TeleportFlags(0),
            })
        };
        app.world_mut()
            .resource_mut::<RlvTeleportCancelLock>()
            .lock();
        app.world_mut().write_message(start());
        app.update();
        let held = app
            .world()
            .resource::<TeleportFlow>()
            .entry
            .as_ref()
            .map(offers_cancel);
        assert_eq!(held, Some(false), "the held teleport offers no Cancel");

        app.world_mut()
            .write_message(SlEvent(SlSessionEvent::TeleportFailed {
                reason: "no".to_owned(),
                alert_info: None,
            }));
        app.update();
        assert!(
            !app.world().resource::<RlvTeleportCancelLock>().is_locked(),
            "a failure ends the hold"
        );
        app.world_mut().resource_mut::<TeleportFlow>().entry = None;
        app.world_mut().write_message(start());
        app.update();
        let free = app
            .world()
            .resource::<TeleportFlow>()
            .entry
            .as_ref()
            .map(offers_cancel);
        assert_eq!(free, Some(true), "the next teleport may be cancelled");
        Ok(())
    }

    /// A teleport refused for its destination's rating closes the display and
    /// is handed over with where it went, to be asked about.
    #[test]
    fn a_teleport_refused_for_its_rating_is_handed_over() {
        use super::{RlvTeleportCancelLock, TeleportTarget, ingest_events};
        use crate::maturity_refusal::TeleportRefusedForMaturity;
        use sl_client_bevy::{
            AlertInfo, Maturity, RegionCoordinates, RegionHandle, SlEvent, SlSessionEvent, Vector,
        };

        let mut app = App::new();
        crate::i18n::install_untranslated(&mut app);
        app.init_resource::<Time>()
            .init_resource::<TeleportFlow>()
            .init_resource::<RlvTeleportCancelLock>()
            .add_message::<SlEvent>()
            .add_message::<crate::ui_sounds::PlayUiSound>()
            .add_message::<TeleportRefusedForMaturity>()
            .add_systems(Update, ingest_events);
        let region_handle = RegionHandle::from_grid(1000, 1000);
        app.world_mut().resource_mut::<TeleportFlow>().begin(
            0.0,
            Some("Rated".to_owned()),
            Some(TeleportTarget {
                region_handle,
                position: RegionCoordinates::new(128.0, 128.0, 25.0),
                look_at: Vector {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                },
            }),
        );
        app.world_mut()
            .write_message(SlEvent(SlSessionEvent::TeleportFailed {
                reason: "no".to_owned(),
                alert_info: Some(AlertInfo {
                    message: "RegionTPAccessBlocked".to_owned(),
                    extra_params: "<? LLSD/XML ?>\n<llsd><map><key>_region_access</key>\
                                   <integer>21</integer></map></llsd>\n"
                        .to_owned(),
                }),
            }));
        app.update();
        assert!(app.world().resource::<TeleportFlow>().entry.is_none());
        let handed: Vec<_> = app
            .world_mut()
            .resource_mut::<Messages<TeleportRefusedForMaturity>>()
            .drain()
            .map(|refused| {
                (
                    refused.refusal.rating,
                    refused.teleport.map(|again| again.target.region_handle),
                )
            })
            .collect();
        assert_eq!(handed, [(Maturity::Mature, Some(region_handle))]);
    }

    /// A pending entry begun at time 0, for the state-transition assertions.
    fn pending() -> Entry {
        Entry {
            started_at: 0.0,
            updated_at: 0.0,
            phase: Phase::Requested,
            message: None,
            destination: Some("Region (128, 128)".to_owned()),
            outcome: Outcome::Pending,
            stalled: false,
            uncancellable: false,
            retry: None,
        }
    }

    /// The automation readout follows the overlay: idle with no entry, the
    /// phase while pending, the outcome once resolved, and nothing without the
    /// overlay at all.
    #[test]
    fn the_automation_readout_follows_the_flow() {
        let mut world = World::new();
        assert_eq!(teleport_readout(&mut world), None, "no overlay, no readout");
        world.init_resource::<TeleportFlow>();
        assert_eq!(
            teleport_readout(&mut world),
            Some(TeleportReadout {
                state: TeleportState::Idle,
                destination: None,
                message: None,
                stalled: false,
            })
        );
        let mut entry = pending();
        entry.phase = Phase::InProgress;
        entry.message = Some("Contacting region".to_owned());
        entry.stalled = true;
        world.resource_mut::<TeleportFlow>().entry = Some(entry);
        assert_eq!(
            teleport_readout(&mut world),
            Some(TeleportReadout {
                state: TeleportState::InProgress,
                destination: Some("Region (128, 128)".to_owned()),
                message: Some("Contacting region".to_owned()),
                stalled: true,
            })
        );
        if let Some(entry) = world.resource_mut::<TeleportFlow>().entry.as_mut() {
            entry.outcome = Outcome::Failed {
                reason: "no route".to_owned(),
                detail: Some("blocked".to_owned()),
            };
        }
        assert_eq!(
            teleport_readout(&mut world).map(|readout| readout.state),
            Some(TeleportState::Failed {
                reason: "no route".to_owned(),
                detail: Some("blocked".to_owned()),
            })
        );
        if let Some(entry) = world.resource_mut::<TeleportFlow>().entry.as_mut() {
            entry.phase = Phase::Arriving;
            entry.outcome = Outcome::Pending;
        }
        assert_eq!(
            teleport_readout(&mut world).map(|readout| readout.state),
            Some(TeleportState::Arriving)
        );
        if let Some(entry) = world.resource_mut::<TeleportFlow>().entry.as_mut() {
            entry.outcome = Outcome::Succeeded;
        }
        assert_eq!(
            teleport_readout(&mut world).map(|readout| readout.state),
            Some(TeleportState::Succeeded)
        );
    }

    /// `begin` opens a pending, requested entry; `pending_entry` reuses it while
    /// pending and opens a fresh one once it has resolved.
    #[test]
    fn pending_entry_reuses_then_replaces() {
        let mut flow = TeleportFlow::default();
        flow.begin(1.0, None, None);
        // Reused while pending: same start time.
        let started = flow.pending_entry(5.0).started_at;
        assert!(
            (started - 1.0).abs() < 1.0e-9,
            "a pending entry is reused, not restarted",
        );

        // Once resolved, the next event opens a fresh entry.
        if let Some(entry) = flow.entry.as_mut() {
            entry.outcome = Outcome::Succeeded;
        }
        let restarted = flow.pending_entry(9.0).started_at;
        assert!(
            (restarted - 9.0).abs() < 1.0e-9,
            "a resolved entry is replaced by a fresh one",
        );
    }

    /// A teleport is timed from its own start, not from the one before it: a
    /// long-finished teleport neither flags the next as slow nor gives up on
    /// it, and the next still gets its full time.
    #[test]
    fn the_watchdog_times_each_teleport_from_its_own_start()
    -> Result<(), Box<dyn core::error::Error>> {
        let mut world = World::new();
        world.insert_resource(Time::<()>::default());
        world.init_resource::<Messages<SlCommand>>();
        let mut flow = TeleportFlow::default();
        flow.begin(0.0, None, None);
        if let Some(entry) = flow.entry.as_mut() {
            entry.outcome = Outcome::Failed {
                reason: "refused".to_owned(),
                detail: None,
            };
        }
        // The next teleport's first event, long after the last one ended.
        flow.pending_entry(100.0);
        world.insert_resource(flow);

        world
            .resource_mut::<Time>()
            .advance_to(Duration::from_secs(101));
        world
            .run_system_once(watchdog)
            .map_err(|error| format!("{error:?}"))?;
        let entry = world.resource::<TeleportFlow>().entry.as_ref();
        assert!(
            entry.is_some_and(|entry| matches!(entry.outcome, Outcome::Pending) && !entry.stalled),
            "one second in, the teleport is neither slow nor given up on",
        );
        assert_eq!(world.resource::<Messages<SlCommand>>().len(), 0);

        world
            .resource_mut::<Time>()
            .advance_to(Duration::from_secs(138));
        world
            .run_system_once(watchdog)
            .map_err(|error| format!("{error:?}"))?;
        let entry = world.resource::<TeleportFlow>().entry.as_ref();
        assert!(
            entry.is_some_and(|entry| matches!(entry.outcome, Outcome::Failed { .. })),
            "the hard limit still applies, from the teleport's own start",
        );
        assert_eq!(world.resource::<Messages<SlCommand>>().len(), 1);
        Ok(())
    }

    /// Cancel is offered until the grid has answered with the finish, and not
    /// for a teleport the simulator ruled it out on.
    #[test]
    fn cancel_is_offered_only_before_the_finish() {
        let mut entry = pending();
        assert!(offers_cancel(&entry));
        entry.phase = Phase::InProgress;
        assert!(offers_cancel(&entry));
        entry.phase = Phase::Arriving;
        assert!(
            !offers_cancel(&entry),
            "the grid has already moved the agent"
        );
        entry.phase = Phase::Requested;
        entry.uncancellable = true;
        assert!(!offers_cancel(&entry));
    }

    /// A start or progress line handled after the finish leaves the teleport
    /// arriving, so Cancel does not come back.
    #[test]
    fn a_late_phase_does_not_move_the_teleport_back() {
        assert_eq!(Phase::Arriving.max(Phase::Requested), Phase::Arriving);
        assert_eq!(Phase::Arriving.max(Phase::InProgress), Phase::Arriving);
        assert_eq!(Phase::Requested.max(Phase::InProgress), Phase::InProgress);
    }

    /// The status line follows the phase while pending and the outcome once
    /// resolved.
    #[test]
    fn status_line_tracks_phase_and_outcome() {
        let mut entry = pending();
        assert_eq!(status_line(&entry), "Requesting teleport…");
        entry.phase = Phase::Arriving;
        assert_eq!(status_line(&entry), "Arriving at the destination region…");
        entry.outcome = Outcome::Succeeded;
        assert_eq!(status_line(&entry), "You have arrived.");
    }

    /// A failure the grid names by key reads as the catalogue's text for it,
    /// whichever field carries the key; a sentence is shown as it came; and an
    /// entry that wants arguments yields to the simulator's own sentence.
    #[test]
    fn a_keyed_failure_reads_as_its_catalogue_text() {
        let key_of = |key: &'static str| key.to_owned();
        // Second Life: the key as the reason and again as the alert.
        assert_eq!(
            failure_reason("no_host", Some("no_host"), key_of),
            "notification-no-host"
        );
        // Second Life: a sentence, and the key in the alert alone.
        assert_eq!(
            failure_reason(
                "You aren't allowed in that Region due to your maturity Rating.",
                Some("RegionTPAccessBlocked"),
                key_of
            ),
            "notification-region-tp-access-blocked"
        );
        // OpenSim: a sentence and no alert.
        assert_eq!(
            failure_reason("The region is full", None, key_of),
            "The region is full"
        );
        // An entry whose text wants arguments this line cannot supply.
        assert_eq!(
            failure_reason("Home set not", Some("no_host"), |_key| {
                "Could not reach [REGION]".to_owned()
            }),
            "Home set not"
        );
        assert_eq!(
            failure_reason(" ", None, key_of),
            "The teleport could not be completed."
        );
    }

    /// Only the grid's own answer to a cancel is taken for one.
    #[test]
    fn only_the_cancel_alert_confirms_a_cancel() {
        assert!(confirms_a_cancel(Some("TPCancelled")));
        assert!(!confirms_a_cancel(Some("no_host")));
        assert!(!confirms_a_cancel(None));
    }

    /// Every progress key the reference viewer knows has a text; a finished
    /// sentence has none and is shown as it came.
    #[test]
    fn a_progress_key_has_a_text_and_a_sentence_does_not() {
        assert_eq!(
            progress_text_key("resolving"),
            Some("teleport-progress-resolving")
        );
        assert_eq!(
            progress_text_key("sending_landmark"),
            Some("teleport-progress-sending-landmark")
        );
        assert_eq!(progress_text_key("Sending to destination."), None);
    }

    /// The detail line shows the destination and a live elapsed count while
    /// pending, and drops the elapsed once resolved.
    #[test]
    fn detail_line_shows_destination_and_elapsed() {
        let entry = pending();
        assert_eq!(detail_line(&entry, 3.4), "To Region (128, 128) · 3s");
        let mut arrived = entry;
        arrived.outcome = Outcome::Succeeded;
        assert_eq!(detail_line(&arrived, 3.4), "To Region (128, 128)");
    }

    /// The message line prefers the failure detail, then the slow warning, then
    /// the progress message, and is otherwise empty.
    #[test]
    fn message_line_prioritises_failure_then_warning_then_progress() {
        let mut entry = pending();
        assert_eq!(
            message_line(&entry),
            None,
            "nothing to say while quietly pending"
        );

        entry.message = Some("Establishing connection".to_owned());
        assert_eq!(
            message_line(&entry).as_deref(),
            Some("Establishing connection"),
            "a progress message shows when present",
        );

        entry.stalled = true;
        assert!(
            message_line(&entry).is_some_and(|line| line.contains("taking longer")),
            "the slow warning outranks the progress message",
        );

        entry.outcome = Outcome::Failed {
            reason: "Region full".to_owned(),
            detail: Some("Try again shortly".to_owned()),
        };
        assert_eq!(
            message_line(&entry).as_deref(),
            Some("Region full\nTry again shortly"),
            "the failure reason + detail outrank everything",
        );
    }

    /// How many overlay entities a frame marked `Changed<Visibility>`.
    #[derive(Resource, Default)]
    struct VisibilityChanges(usize);

    /// Count this frame's visibility changes into [`VisibilityChanges`].
    fn count_visibility_changes(
        changed: Query<(), Changed<Visibility>>,
        mut changes: ResMut<VisibilityChanges>,
    ) {
        changes.0 = changed.iter().count();
    }

    /// The overlay writes its visibilities only when they change: an idle
    /// session's frames, nearly all of them, leave every one untouched, and a
    /// teleport starting or ending changes exactly the entities it shows or
    /// hides, once.
    #[test]
    fn an_idle_overlay_leaves_its_visibility_unchanged() {
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<TeleportFlow>()
            .init_resource::<VisibilityChanges>()
            .add_systems(Update, render_overlay)
            .add_systems(Last, count_visibility_changes);
        let world = app.world_mut();
        let root = world.spawn((OverlayRoot, Visibility::Hidden)).id();
        let _message = world
            .spawn((OverlayMessage, Text::default(), Visibility::Hidden))
            .id();
        let cancel = world
            .spawn((OverlayButton::Cancel, Visibility::Hidden))
            .id();
        let shown = |app: &App, entity: Entity| {
            app.world().get::<Visibility>(entity) == Some(&Visibility::Inherited)
        };
        let changes = |app: &App| app.world().resource::<VisibilityChanges>().0;

        // The spawn frame reports the new components; the idle ones after it
        // must report nothing.
        app.update();
        for frame in 0..3 {
            app.update();
            assert_eq!(changes(&app), 0, "idle frame {frame} rewrote a visibility");
        }
        assert!(!shown(&app, root));

        // A teleport shows the overlay and its Cancel button, and nothing else.
        app.world_mut().resource_mut::<TeleportFlow>().entry = Some(pending());
        app.update();
        assert!(shown(&app, root) && shown(&app, cancel));
        assert_eq!(changes(&app), 2, "a teleport shows the overlay and Cancel");
        app.update();
        assert_eq!(
            changes(&app),
            0,
            "a quiet in-flight frame rewrote a visibility"
        );

        // Ending it hides the root once; the button keeps its own state under a
        // hidden parent.
        app.world_mut().resource_mut::<TeleportFlow>().entry = None;
        app.update();
        assert!(!shown(&app, root));
        assert_eq!(changes(&app), 1, "ending the teleport hides the overlay");
        app.update();
        assert_eq!(
            changes(&app),
            0,
            "an idle frame after a teleport rewrote a visibility"
        );
    }
}
