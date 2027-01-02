//! The **toast / notification host** (`viewer-ui-notification-host`): the screen
//! surface that stacks, times out, fades and dismisses the notifications the
//! catalogue ([`crate::notifications`]) declares — the shared substrate the
//! specific dialogs ([[viewer-permission-request-dialog]],
//! [[viewer-dialog-offers-invites]], [[viewer-dialog-lldialog]]) sit in.
//!
//! # What it renders
//!
//! A **channel** — an absolute container pinned to the trailing-top corner
//! (mirroring under RTL), stacking toasts with the highest-priority / newest at
//! the top. A [`NotificationKind::Tip`] or [`Notify`](NotificationKind::Notify)
//! toast **fades** on its timer ([`NotificationKind::lifetime_secs`] +
//! [`crate::notifications::TOAST_FADE_SECS`]); an
//! [`Alert`](NotificationKind::Alert) **sticks** until a button is clicked; an
//! [`AlertModal`](NotificationKind::AlertModal) is a **centred dialog over a
//! scrim** that blocks the world until answered. Each corner toast carries a
//! **close ×** for early dismissal, and only `MAX_VISIBLE_TOASTS` show at once
//! — the rest queue (paused) behind a **"N more ▸"** control that cycles them
//! into view, so a flood never fills the whole edge of the screen (the reference
//! notification well).
//!
//! # How it is driven
//!
//! Read a [`ShowNotification`] to raise one, write a [`NotificationResponse`]
//! when it is answered / expires, and read a [`DismissNotification`] to tear one
//! down early — the viewer's "emit a message, someone else acts" convention
//! ([`crate::ui_element`]). The single [`crate::notifications::NotificationManager`]
//! resource holds the id source, the `unique` dedup index and the history ring.
//!
//! The **live source** wiring ([`ingest_alert_messages`]) — the simulator's
//! `AlertMessage` / `AgentAlertMessage` stream, which nothing consumed before —
//! is added by the viewer binary, not this plugin, so the login-free gallery /
//! test harness can host the plugin without the session's `SlEvent` stream. The
//! **gallery specimen** ([`spawn_notification_specimen`]) is a static toast card
//! registered in `crate::ui_element::ELEMENTS`, so the host inherits the whole
//! layout matrix.
//!
//! # Timing is frame-time, not wall-clock
//!
//! A toast ages by [`Time::delta_secs`], never wall-clock, matching the chat
//! overlay (`crate::chat`) so a headless / manual-clock run is deterministic.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use bevy::input_focus::tab_navigation::TabIndex;
use bevy::prelude::*;
use bevy::ui::Checked;

use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use bevy::text::EditableText;
use bevy::ui_widgets::{Activate, Button};
use bevy_flair::style::components::{ClassList, PseudoElementsSupport};
use sl_client_bevy::{
    Command, Diagnostic, SlCommand, SlCommandFailed, SlDiagnostic, SlEvent, SlSessionEvent,
};
use sl_settings::SettingValue;
use tracing::{debug, warn};

use crate::i18n::Translator;
use crate::intents::LocalChatNotice;
use crate::notification_persist::{PersistNotification, PersistedKind};
use crate::notifications::{
    ButtonName, DismissNotification, FormAnswer, NOTIFICATIONS, NOTIFICATIONS_SECTION,
    NotificationIgnore, NotificationKind, NotificationManager, NotificationPriority,
    NotificationRecord, NotificationResponse, NotificationTemplate, ShowNotification, TOAST_GAP,
    ToastButton, ToastButtons, last_response_setting_name, substitute, template,
};
use crate::settings::ViewerSettings;
use crate::skin_palette::SkinPalette;
use crate::ui::{LogicalInset, LogicalRect, UiRoot, UiScaffoldSystems, column, row};
use crate::ui_element::{ElementCx, UiAction};
use crate::ui_font::UiFont;
use crate::ui_text_input::{TextInputKind, TextInputSpec, spawn_text_input};
use crate::world_api::{MaturityRefusal, RefusedForMaturity};
use sl_viewer_ui_core::glyph;
use sl_viewer_ui_core::semantic::{Role, Semantic};
use sl_viewer_ui_core::skin::{BUTTON_CLASS, TEXT_CLASS as SK_TEXT_CLASS, role_class};

/// The element id the gallery specimen and its inert actions report under.
const NOTIFICATION_ELEMENT: &str = "notification-toast";

/// The z-order the toast channel renders at — above the floaters **and** the
/// top menu / status bar ([`crate::ui::BOTTOM_BAR_Z`]) so a toast is
/// never hidden by a window or a bar; the channel's own top inset keeps it clear
/// of the bar rather than overlapping it.
const TOAST_CHANNEL_Z: i32 = 9_500;

/// The z-order a modal alert's scrim renders at — above the toast channel, so a
/// blocking dialog sits over everything (including the corner toasts).
const MODAL_SCRIM_Z: i32 = 9_800;

/// The channel's inset from the trailing edge, in logical pixels.
const CHANNEL_INLINE_INSET: f32 = 12.0;

/// The channel's inset from the top edge, in logical pixels — enough to clear
/// the top menu / status bar so a toast stacks below it rather than under it.
const CHANNEL_BLOCK_INSET: f32 = 40.0;

/// A toast card's widest allowed width, in logical pixels — a bound, not a size,
/// so a short toast is narrow and a long one wraps here.
const TOAST_MAX_WIDTH: f32 = 360.0;

/// A toast card's inner padding, in logical pixels.
const TOAST_PADDING: f32 = 10.0;

/// A toast card's border width, in logical pixels — the kind
/// accent is painted on it in Rust.
const TOAST_BORDER: f32 = 2.0;

/// The body text's width bound inside a card: the card's content width less its
/// padding and border, so the paragraph is the **sole** inline occupant of a
/// decoration-free box (the `viewer-text-node-padding-measure` constraint — see
/// [`crate::ui_element::spawn_label`]).
const TEXT_MAX_WIDTH: f32 = TOAST_MAX_WIDTH - 2.0 * TOAST_PADDING - 2.0 * TOAST_BORDER;

/// The gap between a card's stacked rows (header / buttons / ignore), in logical
/// pixels.
const CARD_ROW_GAP: f32 = 8.0;

/// The gap between a card's buttons, in logical pixels.
const BUTTON_GAP: f32 = 8.0;

/// The width the ignore checkbox + its gap claim, subtracted from the body width
/// to bound the ignore label so it wraps within the card.
const IGNORE_CHECKBOX_ALLOWANCE: f32 = 32.0;

/// The toast text size, in logical pixels.
const TOAST_FONT_SIZE: f32 = 14.0;

/// A toast card's fallback background, used when no skin is loaded — the skin's
/// `.sk-toast` (`var(--surface-bg)`) overrides it. Mostly opaque so the toast
/// reads against the world behind it.
const CARD_BACKGROUND: Color = Color::srgba(0.10, 0.12, 0.16, 0.96);

/// A toast card's fallback body text colour — the skin's `.sk-toast-text`
/// overrides it.
const TEXT_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// A toast button's fallback background — the skin's `.sk-button` overrides it.
const BUTTON_BACKGROUND: Color = Color::srgb(0.16, 0.19, 0.25);

/// A toast button's fallback border — the skin's `.sk-button` overrides it.
const BUTTON_BORDER: Color = Color::srgb(0.40, 0.50, 0.62);

/// The modal scrim's translucent black, dimming the world behind a blocking
/// dialog.
const SCRIM_COLOR: Color = Color::srgba(0.0, 0.0, 0.0, 0.55);

/// The CSS class on a toast card, so a skin recolours its surface. The kind
/// accent rides beside it as a second class ([`kind_class`]), so the border is
/// the skin's too.
const CARD_CLASS: &str = "sk-toast";

/// The CSS class on a toast's body text.
const TEXT_CLASS: &str = "sk-toast-text";

/// The CSS class on a toast's title header, so a skin can weight it against
/// the body (falls back to the plain text colour unstyled).
const TITLE_CLASS: &str = "sk-toast-title";

/// The most toasts shown at once; the rest queue (hidden and paused) and are
/// reached by dismissing a visible one or cycling the overflow control — so a
/// flood does not fill the whole edge of the screen (the reference notification
/// well). One at a time: the richer cards (a group-notice card with its image,
/// subject, body and item) are tall enough that even a few would claim the whole
/// screen edge, so the rest wait behind the "N more ▸" control.
const MAX_VISIBLE_TOASTS: usize = 1;

/// How long a queued toast waits, in seconds, before its rank in the stack is
/// raised one priority step ([`aged_rank`]). Classic scheduler aging, and the
/// reason a low-priority toast cannot be held behind a stream of higher-priority
/// arrivals for ever: after four of these it has reached the top rank with the
/// longest wait of anything there, so it is next by construction.
///
/// The reference has no equivalent because it has no queue — a toast it has no
/// room for is `hide()`n straight into the notification well
/// (`llscreenchannel.cpp:736`, STORM-391), and the well is a list the user reads
/// at leisure. Our "N more ▸" control *is* that well, but it holds live toasts,
/// so their turn has to come round on its own.
const QUEUE_AGING_SECS: f32 = 20.0;

/// The most toasts queued behind the visible cap. Past this a **fading** queued
/// toast is dropped (resolved with no button, so it is answered exactly as a
/// close × answers it, and its history entry survives) rather than letting an
/// in-world notification flood grow the entity count without limit.
///
/// A toast that never expires on its own — an alert waiting for its answer — is
/// never dropped, whatever the depth: it is the class of notification the user
/// still owes a decision, and discarding one silently is the failure this cap
/// exists to avoid, not a licence for it.
///
/// Larger than [`MAX_HELD_NOTIFICATIONS`] so the Do Not Disturb drain, which
/// raises everything it held in one frame, cannot immediately overflow the queue
/// it drains into.
const MAX_QUEUED_TOASTS: usize = 64;

/// The most raises [`DoNotDisturbQueue`] holds. Past this the **oldest** held
/// raise is dropped (with a warning naming it) so a long Do Not Disturb session
/// under a notification flood is bounded; the newest are kept, being the ones
/// whose context is most likely still live when the mode ends.
const MAX_HELD_NOTIFICATIONS: usize = 32;

/// The env var that, when set, raises a staggered sequence of sample
/// notifications shortly after startup, so the live stacking / timeout / fade /
/// modal behaviour can be watched without a server alert. A source-level debug
/// affordance (see the memory note on CLI vs env), off by default.
pub const DEMO_ENV: &str = "SL_VIEWER_NOTIFICATION_DEMO";

/// How long the demo waits before raising the corner toasts, in seconds — enough
/// for the async Fluent bundle to load so their text resolves through i18n.
const DEMO_START_DELAY_SECS: f32 = 2.5;

/// How long after the corner toasts the demo pops the modal, in seconds — so the
/// corner stack is seen before the modal's scrim covers it.
const DEMO_MODAL_DELAY_SECS: f32 = 4.0;

/// The skin class carrying a card's kind accent — a cue to the notification's
/// class where the reference viewer uses a per-notification icon texture
/// (which we do not yet carry as data).
///
/// A class per kind, not a colour resolved here. "Meaning-bearing" was once
/// the argument for painting these from Rust, and it is the argument for the
/// opposite: the four kinds must stay *distinguishable*, which is exactly what
/// a colour-blind or culture overlay needs to retune — the same reason
/// `--gain` / `--loss` are tokens rather than constants. Hard-coding them
/// guarantees an overlay cannot.
const fn kind_class(kind: NotificationKind) -> &'static str {
    match kind {
        NotificationKind::Tip => "sk-toast-tip",
        NotificationKind::Notify => "sk-toast-notify",
        NotificationKind::Alert => "sk-toast-alert",
        NotificationKind::AlertModal => "sk-toast-modal",
    }
}

/// The skin class on the **default** button of a toast (the one Enter or expiry
/// takes), which wears its card's kind accent on its border — the reference's
/// emphasis on the default action.
const DEFAULT_BUTTON_CLASS: &str = "sk-toast-default";

/// The plugin: the channel, the raise / age / resolve / dismiss / fade systems,
/// and the ignorable-notification settings. Does **not** wire the live
/// `AlertMessage` source ([`ingest_alert_messages`]) — the viewer binary adds
/// that, so the gallery can host the plugin without the session event stream.
#[derive(Debug)]
pub struct NotificationHostPlugin;

impl Plugin for NotificationHostPlugin {
    /// Register the messages, the manager resource, the channel spawn and the
    /// per-frame systems (ordered so a raise, an expiry and a dismiss all resolve
    /// in the same frame they occur).
    fn build(&self, app: &mut App) {
        app.add_message::<LocalChatNotice>()
            .add_message::<ShowNotification>()
            .add_message::<NotificationResponse>()
            .add_message::<DismissNotification>()
            .add_message::<ResolveNotification>()
            .add_message::<CycleToasts>()
            .add_message::<RestackToasts>()
            .init_resource::<NotificationManager>()
            .init_resource::<DoNotDisturbQueue>()
            .add_systems(
                Startup,
                (
                    register_notification_settings,
                    spawn_notification_channel.after(UiScaffoldSystems::SpawnRoot),
                ),
            )
            .add_systems(
                Update,
                (
                    raise_notifications,
                    age_and_fade_toasts,
                    handle_dismiss,
                    resolve_notifications,
                    log_notification_responses,
                    apply_toast_opacity,
                )
                    .chain(),
            )
            // Reorders the stack when a toast lands or a queued one's wait has
            // earned it a promotion, caps the visible count each frame, bounds the
            // queue behind it, and cycles the queue on request — ordered so a fresh
            // sort, then the cap, then a click-cycle compose.
            .add_systems(
                Update,
                (
                    order_channel_by_priority,
                    cycle_toasts,
                    apply_toast_overflow,
                    cap_queued_toasts,
                    update_overflow_control,
                )
                    .chain(),
            );
    }
}

/// The live sources that raise notifications from the session, kept apart from
/// [`NotificationHostPlugin`] on purpose.
///
/// The host draws, stacks, ages and dismisses; it must be addable by an app with
/// no grid at all — the login-free gallery hosts it to render toast specimens.
/// Everything here reads the session (`SlEvent`, `SlCommandFailed`,
/// `SlDiagnostic`), so in such an app each of these systems would fail its
/// param validation on the first frame.
///
/// So the split is not tidiness: it is which apps can take which half.
#[derive(Debug, Default, Clone, Copy)]
pub struct NotificationSourcesPlugin;

impl Plugin for NotificationSourcesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<sl_viewer_social::AgentGodLevel>()
            .init_resource::<crate::payment_notices::PaymentNotices>();
        app.add_systems(
            Update,
            (
                // Surface the simulator's `AlertMessage` / `AgentAlertMessage`
                // (a stream nothing consumed before) as notifications.
                ingest_alert_messages,
                // Keep the agent's god level and raise the reference's tip on
                // every grant (`GrantGodlikePowers`).
                crate::god_mode::ingest_god_level,
                // Show a message box from the grid (`IM_MESSAGEBOX`, OpenSim's
                // "blue box" refusals) as the reference's system tip.
                crate::system_messages::ingest_message_boxes,
                // Tell the agent what a balance reply says it paid or was paid
                // (`PaymentSent` / `PaymentReceived` / `PaymentFailure`), once
                // the other side's name is known.
                (
                    crate::payment_notices::ingest_payments,
                    crate::payment_notices::show_payments,
                )
                    .chain(),
                // Surface a queued command whose send failed (no circuit, a
                // stale scoped id, an encode error), so an action that never
                // reached the simulator says so instead of looking as if it
                // worked.
                announce_command_failures,
                // Drain the protocol diagnostics the session collects — decode
                // failures, unhandled messages, unknown capability events,
                // missing replies — into the log, and push the developer switch
                // that turns their collection on or off.
                ingest_protocol_diagnostics,
                apply_diagnostics_setting,
            ),
        );
        // A sample spread on startup, so the live stacking / fade / modal
        // behaviour can be watched without a server alert. Registered only when
        // the switch is set (read once, here, for this App), so a normal
        // session pays no scheduler dispatch for it.
        if std::env::var_os(DEMO_ENV).is_some() {
            app.add_systems(Update, spawn_notification_demo);
        }
    }
}

/// Notifications held back while **Do Not Disturb** is on
/// ([`crate::presence`]) — the reference's muted notification channels plus its
/// `LLDoNotDisturbNotificationStorage`: a corner toast raised while the mode is
/// on is not shown, it is *kept*, and every held toast is raised for real the
/// moment the mode is switched off, so nothing is silently lost.
///
/// **Modals are never queued.** A modal is a blocking confirm in front of
/// something the user is doing right now (a quit confirm, a discard-changes
/// prompt); holding one back would deadlock the flow it belongs to. Do Not
/// Disturb suppresses the *unsolicited* interruptions, which is what the corner
/// channel carries.
#[derive(Resource, Debug, Default)]
struct DoNotDisturbQueue {
    /// The raises held back, oldest first, bounded at
    /// [`MAX_HELD_NOTIFICATIONS`].
    held: Vec<ShowNotification>,
    /// Whether Do Not Disturb was on last frame, so the drain runs on the
    /// falling edge only.
    was_busy: bool,
    /// How many raises the bound has discarded this Do Not Disturb session, so
    /// the drain can say so rather than letting them vanish quietly. Reset on
    /// the drain.
    dropped: usize,
}

impl DoNotDisturbQueue {
    /// Hold one raise for the end of Do Not Disturb, discarding the oldest held
    /// raise if that would take the queue past [`MAX_HELD_NOTIFICATIONS`].
    ///
    /// Something has to give once a flood outlasts the mode — an unbounded list
    /// is what this task was filed for — and the oldest is the one whose context
    /// (the object that asked, the session it belonged to) is least likely to
    /// still exist when the user comes back.
    fn hold(&mut self, request: ShowNotification) {
        if self.held.len() >= MAX_HELD_NOTIFICATIONS {
            let discarded = self.held.remove(0);
            self.dropped = self.dropped.saturating_add(1);
            warn!(
                template = discarded.template,
                held = self.held.len(),
                "notification: the do-not-disturb hold list is full, dropping the oldest"
            );
        }
        self.held.push(request);
    }
}

/// The channel container and its overflow control, so `raise_notifications`
/// can parent a corner toast to the channel and the overflow systems can drive
/// the "N more" control.
#[derive(Resource, Debug, Clone, Copy)]
pub struct NotificationChannelRoot {
    /// The stacking channel container the toasts are children of. Exposed so a
    /// bespoke-content toast (the group-notice card, `crate::group_notice`) can
    /// join the same stack — and thus the same ordering / overflow-cycling — as
    /// the catalogue toasts, via [`adopt_toast`].
    pub(crate) channel: Entity,
    /// The overflow control (a "N more ▸" cycle button), the last channel child,
    /// hidden until the stack exceeds `MAX_VISIBLE_TOASTS`.
    overflow: Entity,
}

/// Marks the overflow control node ([`NotificationChannelRoot::overflow`]).
#[derive(Component, Debug)]
struct OverflowControl;

/// A live toast's per-frame state, on the entity torn down when it resolves — the
/// corner card, or the modal scrim (whose child is the dialog).
#[derive(Component, Debug)]
struct Toast {
    /// The raised notification's id, echoed on its [`NotificationResponse`].
    id: crate::notifications::NotificationId,
    /// The catalogue template name.
    template: &'static str,
    /// The priority, driving the stack order ([`order_channel_by_priority`]).
    priority: NotificationPriority,
    /// The button chosen on auto-expiry (the reference `expire_option`), or
    /// `None` for a form with no default.
    default_button: Option<&'static str>,
    /// Seconds this toast has been on screen, advanced by [`Time::delta_secs`].
    age: f32,
    /// Seconds before the fade begins, or `0.0` for a kind that never
    /// auto-expires (alerts / modals wait for a click).
    lifetime: f32,
    /// The current opacity `[0, 1]`, `1.0` until the fade, driving
    /// [`apply_toast_opacity`].
    opacity: f32,
    /// Whether the pointer is over the toast, which pauses its timer (the
    /// reference `stopToastTimer`).
    hovered: bool,
    /// Whether the toast is queued off-screen past `MAX_VISIBLE_TOASTS`
    /// ([`apply_toast_overflow`]) — hidden and its timer paused until a visible
    /// toast is dismissed or the overflow control cycles it into view.
    overflowed: bool,
    /// Seconds this toast has spent queued off-screen, advanced by
    /// [`age_and_fade_toasts`] exactly when [`age`](Self::age) is not. It never
    /// resets: it is the toast's claim on the stack, raising its rank one step
    /// per [`QUEUE_AGING_SECS`] ([`aged_rank`]) and breaking ties within a rank,
    /// so a toast that has waited keeps the slot it finally won until it expires
    /// rather than being displaced by the next arrival.
    queued: f32,
    /// Whether a resolve has already been written for this toast, so
    /// [`age_and_fade_toasts`] does not write a second on the frame before the
    /// despawn is applied.
    resolved: bool,
    /// The text-input field ([`EditableText`] node) for a template with a
    /// [`NotificationTemplate::input`](crate::notifications::NotificationTemplate::input),
    /// read on resolve into [`NotificationResponse::input`].
    input_field: Option<Entity>,
}

/// Marks a node whose colours fade with its toast: the fade system scales the
/// alpha of the node's `BackgroundColor` / `TextColor` by the toast's opacity,
/// capturing each base colour the first frame the fade begins — so a
/// full-opacity toast stays under the skin's control and only the disappearing
/// tail is Rust-driven.
#[derive(Component, Debug)]
struct FadeColor {
    /// The `Toast`-bearing entity whose opacity drives this node.
    toast: Entity,
    /// The captured base background colour, once the fade has begun.
    base_bg: Option<Color>,
    /// The captured base text colour, once the fade has begun.
    base_text: Option<Color>,
}

/// Marks a toast's "don't show me this again" checkbox.
///
/// A marker alone: whether it is ticked is the widget's own `Checked`, which is
/// also what `.sk-checkbox:checked` draws the mark from, so the state is in one
/// place rather than mirrored into a field of this.
#[derive(Component, Debug)]
struct IgnoreCheckbox;

/// Internal: the overflow control was clicked — rotate the queued toasts so the
/// next hidden one comes into view (the reference "cycle through the open ones").
#[derive(Message, Debug, Clone, Copy)]
struct CycleToasts;

/// A resolved teardown for one toast, from a button click, an auto-expiry or a
/// [`DismissNotification`]. Centralises teardown so one system despawns the toast,
/// clears the dedup index, persists the ignore flag and emits the public
/// [`NotificationResponse`]. Exposed so a bespoke-content toast (the group-notice
/// card, `crate::group_notice`) tears down through the same path as the
/// catalogue toasts — the reference "close counts as acknowledged".
///
/// A bespoke card resolves a click with [`chose`](Self::chose) (or
/// [`named`](Self::named) for a button whose name is only known at run time),
/// so the history and the response say which button it was; only a close ×,
/// an expiry or a dismissal is [`dismissed`](Self::dismissed).
#[derive(Message, Debug, Clone)]
pub struct ResolveNotification {
    /// The `Toast`-bearing entity to tear down.
    pub toast: Entity,
    /// The chosen button's name, or `None` for a close, an expiry or an
    /// external dismiss.
    pub button: Option<ButtonName>,
}

impl ResolveNotification {
    /// `toast` answered with `answer` — a click on one of a card's buttons.
    #[must_use]
    pub fn chose<A: FormAnswer>(toast: Entity, answer: A) -> Self {
        Self::named(toast, answer.name())
    }

    /// `toast` answered with `answer`, or closed without a choice for `None` —
    /// for one observer wired to a button and the close × alike.
    #[must_use]
    pub fn answered<A: FormAnswer>(toast: Entity, answer: Option<A>) -> Self {
        answer.map_or_else(
            || Self::dismissed(toast),
            |answer| Self::chose(toast, answer),
        )
    }

    /// `toast` answered with the button named `name` — for a card whose
    /// buttons are named at run time (a script dialog's own buttons).
    #[must_use]
    pub fn named(toast: Entity, name: impl Into<ButtonName>) -> Self {
        Self {
            toast,
            button: Some(name.into()),
        }
    }

    /// `toast` closed without a choice: its close ×, an expiry, a dismissal.
    #[must_use]
    pub const fn dismissed(toast: Entity) -> Self {
        Self {
            toast,
            button: None,
        }
    }
}

/// Startup: declare each suppressible notification's "show again" flag
/// (default on), so a stored suppression coerces against it and the
/// Preferences alerts tab ([[viewer-preferences-alerts-tab]]) has a
/// registered setting to bind. The storage follows the template's
/// [`NotificationIgnore`] kind: a session-only suppression registers as a
/// transient (never-persisted) setting so it resets every run, and a
/// [`NotificationIgnore::LastResponse`] template additionally gets the
/// [`last_response_setting_name`] `String` holding the button to replay
/// (the reference's `"Default" + name` ignores entry). A
/// [`NotificationIgnore::CheckboxOnly`] template registers nothing — its
/// checkbox state rides the [`NotificationResponse`] for the owner alone.
fn register_notification_settings(settings: Option<ResMut<ViewerSettings>>) {
    let Some(mut settings) = settings else {
        return;
    };
    for entry in NOTIFICATIONS {
        match entry.ignore {
            NotificationIgnore::None | NotificationIgnore::CheckboxOnly => {}
            NotificationIgnore::DefaultResponse
            | NotificationIgnore::ShowAgain
            | NotificationIgnore::LastResponse => {
                settings.register_in(
                    &[NOTIFICATIONS_SECTION],
                    entry.name,
                    SettingValue::Bool(true),
                    "setting-desc-notification-show",
                );
                if entry.ignore == NotificationIgnore::LastResponse {
                    settings.register_in(
                        &[NOTIFICATIONS_SECTION],
                        &last_response_setting_name(entry.name),
                        SettingValue::String(String::new()),
                        "setting-desc-notification-last-response",
                    );
                }
            }
            NotificationIgnore::DefaultResponseSessionOnly => {
                settings.register_transient(
                    entry.name,
                    SettingValue::Bool(true),
                    "setting-desc-notification-show-session",
                );
            }
        }
    }
}

/// Startup: spawn the toast channel under the UI root and publish its entity.
///
/// An **absolute**, content-sized column pinned to the trailing-**top** corner
/// via a [`LogicalInset`] (so it mirrors to the top-left under RTL). New toasts
/// append below the older ones and [`order_channel_by_priority`] then floats the
/// highest-priority / newest to the top. Transparent and non-blocking; the toast
/// cards themselves take the clicks.
///
/// The channel is [`Pickable::IGNORE`] rather than merely non-blocking: its own
/// box covers the toasts *and the gaps between them*, `GlobalZIndex` lifts it in
/// front of every panel, and nothing observes the container itself — the hover
/// observers are on the toast cards, which are its children and pick for
/// themselves. A container that is `is_hoverable` without wanting a single hover
/// event only puts itself in the hover map, where it becomes a second hit for
/// every press aimed at whatever lies under one of those gaps
/// ([[viewer-nonblocking-overlay-steals-focus]]). The minimap's mouselook
/// transparency is the pattern.
fn spawn_notification_channel(mut commands: Commands, root: Res<UiRoot>) {
    let channel = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                ..column(Val::Px(TOAST_GAP))
            },
            LogicalInset(LogicalRect {
                inline_end: Val::Px(CHANNEL_INLINE_INSET),
                block_start: Val::Px(CHANNEL_BLOCK_INSET),
                ..LogicalRect::AUTO
            }),
            GlobalZIndex(TOAST_CHANNEL_Z),
            Pickable::IGNORE,
            Name::new("notification-channel"),
            ChildOf(root.0),
        ))
        .id();
    let overflow = spawn_overflow_control(&mut commands, channel, TOAST_FONT_SIZE, Display::None);
    commands.entity(overflow).observe(
        move |_activate: On<Activate>, mut cycle: MessageWriter<CycleToasts>| {
            cycle.write(CycleToasts);
        },
    );
    commands.insert_resource(NotificationChannelRoot { channel, overflow });
}

/// Spawn the channel's overflow control under `channel` at `font_size`,
/// initially at `display`: a "N more ▸" cycle button that hugs the trailing
/// edge below the visible stack. Live, it starts hidden and its `Text` and
/// display are driven by [`update_overflow_control`]. Shared by the live
/// channel and [`spawn_notification_overflow_specimen`], each of which wires
/// its own press: the live one cycles the queue, the specimen's reports an
/// inert [`UiAction`].
///
/// The `▸` is not in that text: it is the skin's `glyph::CYCLE` mark, drawn as
/// the control's `::after` so it trails the count. The text class is what
/// colours the label, and so the mark that inherits from it.
fn spawn_overflow_control(
    commands: &mut Commands,
    channel: Entity,
    font_size: f32,
    display: Display,
) -> Entity {
    commands
        .spawn((
            Button,
            OverflowControl,
            TabIndex(0),
            Node {
                display,
                align_self: AlignSelf::End,
                padding: UiRect::axes(Val::Px(8.0), Val::Px(3.0)),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            Text::default(),
            PseudoElementsSupport,
            UiFont::Sans.at(font_size),
            TextColor(TEXT_COLOR),
            BackgroundColor(CARD_BACKGROUND),
            BorderColor::all(BUTTON_BORDER),
            ClassList::new_with_classes([BUTTON_CLASS, SK_TEXT_CLASS, glyph::CYCLE]),
            Name::new("notification-overflow"),
            ChildOf(channel),
        ))
        .id()
}

/// The already-resolved content of one toast, ready to render: the live path
/// resolves the catalogue template + i18n into this; the gallery specimen builds
/// it from literals, so both render through the one `build_toast_card`.
struct ToastContent {
    /// The behaviour class (drives the accent and whether it fades).
    kind: NotificationKind,
    /// The resolved dialog title (the reference `label`), rendered as a
    /// header line above the body, or `None` for a card with no title.
    title: Option<String>,
    /// The display-ready body text.
    body: String,
    /// The buttons, with resolved labels.
    buttons: Vec<ToastButtonSpec>,
    /// Whether to show the "don't show me this again" checkbox.
    ignorable: bool,
    /// The resolved ignore-checkbox label (used only when
    /// [`ignorable`](Self::ignorable)).
    ignore_label: String,
    /// Whether to show a close (×) button that dismisses the toast early — for a
    /// corner toast (a fading tip / notify has no other affordance), not for a
    /// modal (which is dismissed by choosing one of its buttons).
    closable: bool,
    /// The text size, in logical pixels.
    font_size: f32,
    /// The resolved, `[KEY]`-substituted initial text for the single-line
    /// input field (the reference `<input>`), or `None` for a form without
    /// one.
    input: Option<String>,
    /// Whether the input field takes a secret (bullets shown, the typed text
    /// answered).
    input_masked: bool,
}

/// One button's resolved spec for `build_toast_card`.
struct ToastButtonSpec {
    /// The stable button name (response id).
    name: &'static str,
    /// The resolved, display-ready label.
    label: String,
    /// Whether this is the default button.
    is_default: bool,
}

/// The entities `build_toast_card` produced that a caller wires: the card root
/// and the button boxes (paired with their name).
///
/// The ignore checkbox is not among them: it keeps its own `Checked`, and the
/// resolve pass finds it by walking the toast's descendants for
/// [`IgnoreCheckbox`], so nobody has to hold on to it.
struct ToastCard {
    /// The card root node (or, for a modal, the panel reparented under the
    /// scrim).
    root: Entity,
    /// Each button box paired with its [`ToastButtonSpec::name`].
    buttons: Vec<(Entity, &'static str)>,
    /// The close (×) button box, when the toast is [`closable`](ToastContent::closable).
    close: Option<Entity>,
    /// The text-input field ([`EditableText`] node), when the content carries
    /// an [`input`](ToastContent::input).
    input: Option<Entity>,
}

/// Build a toast card's node tree (not yet parented) from resolved [`ToastContent`],
/// returning the entities a caller wires. Shared by the live host and the
/// gallery specimen so the two render identically — the registry rule
/// ([`crate::ui_element`]).
fn build_toast_card(commands: &mut Commands, content: &ToastContent) -> ToastCard {
    let fades = content.kind.fades();
    // Reserve the root so children can reference it (the fade target) before its
    // own bundle is inserted.
    let root = commands.spawn_empty().id();
    commands.entity(root).insert((
        Node {
            max_width: Val::Px(TOAST_MAX_WIDTH),
            padding: UiRect::all(Val::Px(TOAST_PADDING)),
            border: UiRect::all(Val::Px(TOAST_BORDER)),
            row_gap: Val::Px(CARD_ROW_GAP),
            ..column(Val::Px(CARD_ROW_GAP))
        },
        BackgroundColor(CARD_BACKGROUND),
        ClassList::new_with_classes([CARD_CLASS, kind_class(content.kind)]),
        Pickable {
            should_block_lower: true,
            is_hoverable: true,
        },
        Name::new("toast"),
    ));
    if fades {
        commands.entity(root).insert(FadeColor {
            toast: root,
            base_bg: None,
            base_text: None,
        });
    }

    // A close (×) button, top-trailing — the early-dismiss affordance every corner
    // toast carries (a fading tip / notify has no other), matching the reference
    // `LLToast` close button. Spawned first, so it sits above the body.
    let close = if content.closable {
        let close_row = commands
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    justify_content: JustifyContent::End,
                    ..row(Val::ZERO)
                },
                Name::new("toast-close-row"),
                ChildOf(root),
            ))
            .id();
        let close_button = commands
            .spawn((
                Node {
                    padding: UiRect::axes(Val::Px(6.0), Val::Px(1.0)),
                    ..default()
                },
                ClassList::new_with_classes([BUTTON_CLASS]),
                // The × says nothing in words, so the button is named.
                Semantic::new(Role::Button).name_key("notification-button-close"),
                Name::new("toast-close"),
                ChildOf(close_row),
            ))
            .with_child((
                // The skin's `glyph::DISMISS` mark.
                glyph::glyph_host(
                    glyph::DISMISS,
                    UiFont::Sans.at(content.font_size),
                    role_class(TEXT_COLOR),
                ),
                TextColor(TEXT_COLOR),
            ))
            .id();
        Some(close_button)
    } else {
        None
    };

    // The title header, when the content carries one (the reference `label`):
    // its own width-bounded box above the body, same measure-safe shape.
    if let Some(title) = &content.title {
        let title_box = commands
            .spawn((
                Node {
                    max_width: Val::Px(TEXT_MAX_WIDTH),
                    ..default()
                },
                Name::new("toast-title"),
                ChildOf(root),
            ))
            .id();
        let title_text = commands
            .spawn((
                Text::new(title.clone()),
                UiFont::Sans.at(content.font_size),
                TextColor(TEXT_COLOR),
                ClassList::new_with_classes([TITLE_CLASS]),
                Name::new("toast-title-text"),
                ChildOf(title_box),
            ))
            .id();
        if fades {
            commands.entity(title_text).insert(FadeColor {
                toast: root,
                base_bg: None,
                base_text: None,
            });
        }
    }

    // The body: a decoration-free, width-bounded box holding the paragraph as its
    // sole child (the measure-bug constraint).
    let body_box = commands
        .spawn((
            Node {
                max_width: Val::Px(TEXT_MAX_WIDTH),
                ..default()
            },
            Name::new("toast-body"),
            ChildOf(root),
        ))
        .id();
    let text = commands
        .spawn((
            Text::new(content.body.clone()),
            UiFont::Sans.at(content.font_size),
            TextColor(TEXT_COLOR),
            ClassList::new_with_classes([TEXT_CLASS]),
            Name::new("toast-text"),
            ChildOf(body_box),
        ))
        .id();
    if fades {
        commands.entity(text).insert(FadeColor {
            toast: root,
            base_bg: None,
            base_text: None,
        });
    }

    // The text-input row, if the form carries one (the reference `<input>`):
    // a single-line field between the body and the buttons, filling the card
    // width so the container — not the pre-filled text — decides its size.
    let input = content.input.as_ref().map(|initial| {
        let input_row = commands
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    ..row(Val::ZERO)
                },
                Name::new("toast-input-row"),
                ChildOf(root),
            ))
            .id();
        let spec = TextInputSpec {
            initial: initial.clone(),
            tab_index: 1,
            font_size: content.font_size,
            fill: true,
            // No caption sits beside the field, so it is named outright.
            name_key: Some("toast-input-name"),
            ..TextInputSpec::new(
                "toast-input",
                if content.input_masked {
                    TextInputKind::Password
                } else {
                    TextInputKind::Line
                },
            )
        };
        spawn_text_input(commands, input_row, &spec)
    });

    // The button row, if any.
    let mut buttons = Vec::new();
    if !content.buttons.is_empty() {
        let button_row = commands
            .spawn((
                Node {
                    flex_wrap: FlexWrap::Wrap,
                    row_gap: Val::Px(BUTTON_GAP),
                    justify_content: JustifyContent::End,
                    ..row(Val::Px(BUTTON_GAP))
                },
                Name::new("toast-buttons"),
                ChildOf(root),
            ))
            .id();
        for spec in &content.buttons {
            // The default button (Enter / expiry) wears its card's kind accent
            // on its border — an ancestor rule, since the card is what knows
            // which kind it is.
            let button = commands
                .spawn((
                    Node {
                        padding: UiRect::axes(Val::Px(10.0), Val::Px(5.0)),
                        border: UiRect::all(Val::Px(2.0)),
                        ..default()
                    },
                    BackgroundColor(BUTTON_BACKGROUND),
                    BorderColor::all(BUTTON_BORDER),
                    ClassList::new_with_classes(
                        core::iter::once(BUTTON_CLASS)
                            .chain(spec.is_default.then_some(DEFAULT_BUTTON_CLASS)),
                    ),
                    Name::new(format!("toast-button:{}", spec.name)),
                    ChildOf(button_row),
                ))
                .with_child((
                    Text::new(spec.label.clone()),
                    UiFont::Sans.at(content.font_size),
                    TextColor(TEXT_COLOR),
                ))
                .id();
            buttons.push((button, spec.name));
        }
    }

    // The ignore checkbox row, if the notification is ignorable.
    if content.ignorable {
        let ignore_row = commands
            .spawn((
                Node {
                    align_items: AlignItems::Center,
                    // Wrap the label under the box when a long / large-font
                    // translation outgrows the row.
                    flex_wrap: FlexWrap::Wrap,
                    row_gap: Val::Px(4.0),
                    ..row(Val::Px(6.0))
                },
                Name::new("toast-ignore"),
                ChildOf(root),
            ))
            .id();
        // The shared widget, caption and all: a click on the words ticks it too,
        // which for a "don't show me this again" line is what the user reaches
        // for. Its caption wraps inside the card the way the body does.
        let spawned = spawn_checkbox(
            commands,
            ignore_row,
            &CheckboxSpec {
                element: "toast-ignore",
                label: content.ignore_label.clone(),
                tab_index: 0,
                font_size: content.font_size,
                translate_label: false,
            },
        );
        commands.entity(spawned.checkbox).insert(IgnoreCheckbox);
        // The caption is bounded so a long / large-font translation wraps
        // inside the card instead of overflowing it — the same measure-safe
        // pattern as the body (see `build_toast_card`).
        commands.entity(spawned.label).insert(Node {
            max_width: Val::Px(TEXT_MAX_WIDTH - IGNORE_CHECKBOX_ALLOWANCE),
            ..default()
        });
    }

    ToastCard {
        root,
        buttons,
        close,
        input,
    }
}

/// One toast's identity, as [`adopt_toast`] is handed it: what kind it is, how
/// it is prioritised, the template it renders from, the button `Enter` answers
/// with, and the line it leaves in the notification history.
#[derive(Debug, Clone)]
pub struct ToastSpec {
    /// What kind of notification this is — which decides its lifetime.
    pub kind: NotificationKind,
    /// Where it sits in the channel's ordering.
    pub priority: NotificationPriority,
    /// The template it renders from.
    pub template: &'static str,
    /// The button `Enter` answers with, if any.
    pub default_button: Option<&'static str>,
    /// The line it leaves in the notification history.
    pub history_body: String,
    /// The buttons the card shows, in order ([`ToastButtons`]).
    pub buttons: Vec<ToastButton>,
}

/// The notifications on screen now (or queued behind the ones that are), in
/// the order they were raised, each with the buttons its card shows — what
/// automation reads as live.
///
/// A viewer's probe source (`sl_viewer_automation::ProbeSources`).
pub fn live_notifications(
    world: &mut World,
) -> Vec<(crate::notifications::NotificationId, Vec<ToastButton>)> {
    let mut toasts = world.query::<(&Toast, Option<&ToastButtons>)>();
    let mut live: Vec<_> = toasts
        .iter(world)
        .filter(|(toast, _buttons)| !toast.resolved)
        .map(|(toast, buttons)| {
            (
                toast.id,
                buttons.map_or_else(Vec::new, |buttons| buttons.0.clone()),
            )
        })
        .collect();
    live.sort_unstable_by_key(|(id, _buttons)| *id);
    live
}

/// Adopt an externally-built card `root` as a managed toast in the shared corner
/// channel — the way a bespoke-content notification (the group-notice card,
/// `crate::group_notice`) joins the catalogue toasts so it inherits the same
/// priority ordering and "N more" overflow-cycling rather than owning a second
/// channel.
///
/// Parents the card into the channel, tags it with a `Toast` (of the given
/// `kind` — its [`lifetime_secs`](NotificationKind::lifetime_secs) drives whether
/// it fades or sticks), and records a history entry. The caller is responsible for
/// wiring the card's own dismiss affordances to a [`ResolveNotification`] (so a
/// **user** close is what ends it — display alone never does). Returns the toast's
/// [`NotificationId`](crate::notifications::NotificationId).
pub fn adopt_toast(
    commands: &mut Commands,
    manager: &mut NotificationManager,
    channel: &NotificationChannelRoot,
    root: Entity,
    toast: ToastSpec,
) -> crate::notifications::NotificationId {
    let ToastSpec {
        kind,
        priority,
        template,
        default_button,
        history_body,
        buttons,
    } = toast;
    let id = manager.allocate_id();
    commands.entity(root).insert((
        Toast {
            id,
            template,
            priority,
            default_button,
            age: 0.0,
            lifetime: kind.lifetime_secs(),
            opacity: 1.0,
            hovered: false,
            overflowed: false,
            queued: 0.0,
            resolved: false,
            input_field: None,
        },
        ToastButtons(buttons),
        ChildOf(channel.channel),
    ));
    manager.push_history(NotificationRecord {
        id,
        template,
        kind,
        body: history_body,
        response: None,
    });
    id
}

/// Spawn a full-screen modal scrim under the UI root, centring its child dialog
/// and blocking the world behind it.
fn spawn_modal_scrim(commands: &mut Commands, root: Entity) -> Entity {
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            LogicalInset(LogicalRect {
                inline_start: Val::Px(0.0),
                block_start: Val::Px(0.0),
                ..LogicalRect::AUTO
            }),
            BackgroundColor(SCRIM_COLOR),
            GlobalZIndex(MODAL_SCRIM_Z),
            // Blocks every click behind it — the whole point of a modal.
            Pickable {
                should_block_lower: true,
                is_hoverable: true,
            },
            Name::new("modal-scrim"),
            ChildOf(root),
        ))
        .id()
}

/// Whether the named notification is currently suppressed (`show again` unticked)
/// in the settings store.
fn is_suppressed(settings: Option<&ViewerSettings>, name: &str) -> bool {
    settings
        .and_then(|settings| settings.store().get_bool(name).ok())
        .is_some_and(|show| !show)
}

/// The button a suppressed raise auto-responds with — the reference
/// `handleIgnoredNotification` per [`NotificationIgnore`] kind: the form's
/// default button for the default-response kinds, the saved
/// [`last_response_setting_name`] button (falling back to the default when
/// none is saved or the saved name no longer matches a form button) for
/// [`NotificationIgnore::LastResponse`], and nothing for
/// [`NotificationIgnore::ShowAgain`]. `None` / `CheckboxOnly` templates are
/// never suppressed, so the answer for them is moot (`None`).
fn auto_response_button(
    tmpl: &NotificationTemplate,
    settings: Option<&ViewerSettings>,
) -> Option<&'static str> {
    match tmpl.ignore {
        NotificationIgnore::DefaultResponse | NotificationIgnore::DefaultResponseSessionOnly => {
            tmpl.default_button()
        }
        NotificationIgnore::LastResponse => settings
            .and_then(|settings| {
                let setting = last_response_setting_name(tmpl.name);
                let saved = settings.store().get_str(&setting).ok()?;
                tmpl.form
                    .iter()
                    .find(|button| button.name == saved)
                    .map(|button| button.name)
            })
            .or_else(|| tmpl.default_button()),
        NotificationIgnore::ShowAgain
        | NotificationIgnore::None
        | NotificationIgnore::CheckboxOnly => None,
    }
}

/// The label on the toast's ignore checkbox, by [`NotificationIgnore`] kind
/// (the reference `LLToastPanel` variants): the plain "don't show me this
/// again" for the default kinds, its session-only variant, "always choose
/// this option" for [`NotificationIgnore::LastResponse`], and — for
/// [`NotificationIgnore::CheckboxOnly`] — the template's own
/// [`ignore_key`](NotificationTemplate::ignore_key) text, which in the
/// reference *is* the checkbox label ("Remember this computer for 30
/// days."). Templates with no checkbox resolve to the plain label, unused.
fn ignore_checkbox_label(tmpl: &NotificationTemplate, translator: &Translator) -> String {
    match tmpl.ignore {
        NotificationIgnore::CheckboxOnly => tmpl.ignore_key.map_or_else(
            || translator.get("notification-ignore-checkbox"),
            |key| translator.get(key),
        ),
        NotificationIgnore::DefaultResponseSessionOnly => {
            translator.get("notification-ignore-checkbox-session")
        }
        NotificationIgnore::LastResponse => translator.get("notification-ignore-choice"),
        NotificationIgnore::None
        | NotificationIgnore::DefaultResponse
        | NotificationIgnore::ShowAgain => translator.get("notification-ignore-checkbox"),
    }
}

/// Where a raised toast is put, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the notification channel it
/// is spawned under, and the UI root that channel hangs from.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct RaiseTargets<'w> {
    /// The notification channel the toast is spawned under.
    channel: Option<Res<'w, NotificationChannelRoot>>,
    /// The UI root the channel hangs from.
    root: Res<'w, UiRoot>,
}

/// What decides whether a notification is raised now, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the settings that can
/// suppress it, our do-not-disturb state, and the queue it is held in meanwhile.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct RaiseGate<'w> {
    /// The settings that can suppress a notification kind outright.
    settings: Option<Res<'w, ViewerSettings>>,
    /// Our presence, which defers a toast while do-not-disturb is on.
    presence: Option<Res<'w, crate::social::PresenceState>>,
    /// The queue a deferred toast is held in.
    queue: ResMut<'w, DoNotDisturbQueue>,
}

/// Everything a raise writes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the dismissal of a toast it
/// replaces, the chat line a chat-routed notification becomes, its persistence,
/// and the response an auto-answered one gives.
#[derive(bevy::ecs::system::SystemParam)]
struct RaiseOut<'w> {
    /// The dismissal of a toast this one replaces.
    dismiss: MessageWriter<'w, DismissNotification>,
    /// The local-chat line a chat-routed notification becomes.
    chat: MessageWriter<'w, LocalChatNotice>,
    /// The persistence of a notification that survives a relog.
    persist: MessageWriter<'w, PersistNotification>,
    /// The response an auto-answered notification gives.
    responses: MessageWriter<'w, NotificationResponse>,
}

/// The widgets a resolution reads its answer from, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the toasts themselves, their
/// children, the ignore checkbox and the reply field.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct ResolveWidgets<'w, 's> {
    /// The toasts being resolved.
    toasts: Query<'w, 's, &'static Toast>,
    /// Their children, walked to find the controls below.
    children: Query<'w, 's, &'static Children>,
    /// The "ignore this kind" checkbox.
    checkboxes: Query<'w, 's, Has<Checked>, With<IgnoreCheckbox>>,
    /// The reply field, for a notification that takes text.
    editors: Query<
        'w,
        's,
        (
            &'static EditableText,
            Option<&'static sl_viewer_ui_widgets::ui_text_input::PasswordField>,
        ),
    >,
}

/// Raise the queued [`ShowNotification`]s: look up the catalogue template, honour
/// suppression and `unique` dedup, resolve the body + button labels through
/// i18n, build the toast (corner card or modal scrim) and wire its buttons and
/// ignore checkbox.
fn raise_notifications(
    mut commands: Commands,
    mut requests: MessageReader<ShowNotification>,
    mut manager: ResMut<NotificationManager>,
    targets: RaiseTargets,
    translator: Translator,
    gate: RaiseGate,
    out: RaiseOut,
) {
    let RaiseTargets { channel, root } = targets;
    let RaiseGate {
        settings,
        presence,
        mut queue,
    } = gate;
    let RaiseOut {
        mut dismiss,
        mut chat,
        mut persist,
        mut responses,
    } = out;
    let Some(channel) = channel else {
        return;
    };
    // Do Not Disturb holds the corner channel back and replays it on the way
    // out — so the raises this frame are the fresh ones plus, on the falling
    // edge, everything that was held.
    let busy = presence.is_some_and(|presence| presence.is_do_not_disturb());
    let mut pending: Vec<ShowNotification> = if !busy && queue.was_busy {
        let held = std::mem::take(&mut queue.held);
        let dropped = std::mem::take(&mut queue.dropped);
        if !held.is_empty() {
            info!(
                "notification: do-not-disturb ended, showing {} held notification(s) \
                 ({dropped} older one(s) were dropped to bound the hold list)",
                held.len()
            );
        }
        held
    } else {
        Vec::new()
    };
    queue.was_busy = busy;
    pending.extend(requests.read().cloned());
    for request in &pending {
        let Some(tmpl) = template(request.template) else {
            warn!(
                "notification: dropping raise of unknown template {}",
                request.template
            );
            continue;
        };
        // Do Not Disturb: hold the corner toast for later rather than
        // interrupting. A modal is never held (see [`DoNotDisturbQueue`]).
        if busy && !tmpl.kind.is_modal() {
            queue.hold(request.clone());
            debug!(template = tmpl.name, "notification held for do-not-disturb");
            continue;
        }
        // A suppressed raise is not shown, but it still *answers* — the
        // reference `handleIgnoredNotification`: the default button (or the
        // saved last response) fires so the confirmed action proceeds
        // instead of silently doing nothing. `ShowAgain` alone stays mute.
        if tmpl.ignore.is_suppressible() && is_suppressed(settings.as_deref(), tmpl.name) {
            debug!(template = tmpl.name, "notification suppressed");
            responses.write(NotificationResponse {
                id: manager.allocate_id(),
                template: tmpl.name,
                button: auto_response_button(tmpl, settings.as_deref()).map(ButtonName::Borrowed),
                ignored: true,
                input: None,
            });
            continue;
        }
        // `unique`: a repeat with the same context replaces its predecessor.
        if tmpl.unique
            && let Some(previous) = manager.live_unique(tmpl.name, request.context.as_deref())
        {
            dismiss.write(DismissNotification { id: previous });
        }

        let raw = request
            .body
            .clone()
            .unwrap_or_else(|| translator.get(tmpl.message_key));
        let body = substitute(&raw, &request.args);
        let id = manager.allocate_id();
        // Button labels are `[KEY]`-substituted like the body, so a dynamic
        // reference label ("Create group for L$[COST]", "[ACTION] Now")
        // resolves from the raise's args.
        let buttons = tmpl
            .form
            .iter()
            .map(|button| ToastButtonSpec {
                name: button.name,
                label: substitute(&translator.get(button.label_key), &request.args),
                is_default: button.is_default,
            })
            .collect();
        // The input field's pre-filled text resolves like the body: through
        // i18n, then `[KEY]`-substituted with the raise's args (the reference
        // defaults are templates like `[DESC] (new)`). A field with no
        // default key starts empty (the announcement prompts).
        let input = tmpl.input.map(|input| {
            input
                .default_key
                .map(|key| substitute(&translator.get(key), &request.args))
                .unwrap_or_default()
        });
        let content = ToastContent {
            kind: tmpl.kind,
            // The title substitutes too — the reference offer labels carry
            // [NAME_LABEL].
            title: tmpl
                .title_key
                .map(|key| substitute(&translator.get(key), &request.args)),
            body: body.clone(),
            buttons,
            ignorable: tmpl.ignore.offers_checkbox(),
            ignore_label: ignore_checkbox_label(tmpl, &translator),
            // A modal is dismissed by choosing a button; every corner toast gets a
            // close × so a fading tip / notify can be dismissed early.
            closable: !tmpl.kind.is_modal(),
            font_size: TOAST_FONT_SIZE,
            input,
            input_masked: tmpl.input.is_some_and(|input| input.masked),
        };
        let card = build_toast_card(&mut commands, &content);
        let offered = ToastButtons(
            content
                .buttons
                .iter()
                .map(|button| ToastButton {
                    name: button.name.to_owned(),
                    label: button.label.clone(),
                    is_default: button.is_default,
                })
                .collect(),
        );

        // A modal lives on a centred scrim; every other kind is a corner toast.
        let toast_entity = if tmpl.kind.is_modal() {
            let scrim = spawn_modal_scrim(&mut commands, root.0);
            commands.entity(card.root).insert(ChildOf(scrim));
            scrim
        } else {
            commands.entity(card.root).insert(ChildOf(channel.channel));
            card.root
        };
        commands.entity(toast_entity).insert(offered);
        commands.entity(toast_entity).insert(Toast {
            id,
            template: tmpl.name,
            priority: tmpl.priority,
            default_button: tmpl.default_button(),
            age: 0.0,
            lifetime: tmpl.kind.lifetime_secs(),
            opacity: 1.0,
            hovered: false,
            overflowed: false,
            queued: 0.0,
            resolved: false,
            input_field: card.input,
        });

        // Hovering pauses a fading toast's timer.
        if tmpl.kind.fades() {
            let target = toast_entity;
            commands
                .entity(card.root)
                .observe(
                    move |_over: On<PointerOver>, mut toasts: Query<&mut Toast>| {
                        if let Ok(mut toast) = toasts.get_mut(target) {
                            toast.hovered = true;
                        }
                    },
                )
                .observe(move |_out: On<PointerOut>, mut toasts: Query<&mut Toast>| {
                    if let Ok(mut toast) = toasts.get_mut(target) {
                        toast.hovered = false;
                    }
                });
        }

        // Wire each button to a resolve carrying its name. With an input field
        // the field holds tab stop 1, so the buttons start after it.
        let button_tab_base = if card.input.is_some() { 2 } else { 1 };
        for (index, (button, name)) in card.buttons.iter().enumerate() {
            let target = toast_entity;
            let name = *name;
            let tab = i32::try_from(index)
                .unwrap_or(0)
                .saturating_add(button_tab_base);
            commands
                .entity(*button)
                .insert((Button, TabIndex(tab)))
                .observe(
                    move |_activate: On<Activate>,
                          mut resolves: MessageWriter<ResolveNotification>| {
                        resolves.write(ResolveNotification::named(target, name));
                    },
                );
        }

        // Wire the close (×) button to dismiss the toast early (no button choice).
        if let Some(close) = card.close {
            let target = toast_entity;
            commands
                .entity(close)
                .insert((Button, TabIndex(0)))
                .observe(
                    move |_activate: On<Activate>,
                          mut resolves: MessageWriter<ResolveNotification>| {
                        resolves.write(ResolveNotification::dismissed(target));
                    },
                );
        }

        // Honour `log_to_chat`: echo the body into the nearby-chat overlay, as the
        // reference does for a notification tagged `log_to_chat`.
        if tmpl.log_to_chat {
            chat.write(LocalChatNotice::new(body.clone()));
        }
        manager.push_history(NotificationRecord {
            id,
            template: tmpl.name,
            kind: tmpl.kind,
            body,
            response: None,
        });
        if tmpl.unique {
            manager.register_unique(tmpl.name, request.context.as_deref(), id);
        }
        // Persist a sticky (non-fading) `persist` notification so it re-displays
        // after a relog until the user answers it — the reference
        // `LLPersistentNotificationStorage`. A fading tip / notify is transient by
        // nature and is not persisted.
        if tmpl.persist && !tmpl.kind.fades() {
            persist.write(PersistNotification {
                id,
                kind: PersistedKind::Catalogue {
                    template: tmpl.name.to_owned(),
                    args: request.args.pairs().to_vec(),
                    body: request.body.clone(),
                    context: request.context.clone(),
                },
            });
        }
        debug!(
            template = tmpl.name,
            persist = tmpl.persist,
            "notification raised"
        );
    }
}

/// Advance each fading toast's age (paused while hovered), fade it over the last
/// [`crate::notifications::TOAST_FADE_SECS`], and resolve it (with its default
/// button) once it has fully faded. Alerts and modals ([`lifetime`](Toast::lifetime)
/// `0`) never auto-expire.
///
/// A toast queued off-screen advances [`Toast::queued`] instead — the timer it
/// *does* get to run, and the only thing that ever brings it back to the front
/// of a busy stack.
fn age_and_fade_toasts(
    time: Res<Time>,
    mut toasts: Query<(Entity, &mut Toast)>,
    mut resolves: MessageWriter<ResolveNotification>,
    mut restack: MessageWriter<RestackToasts>,
) {
    let dt = time.delta_secs();
    for (entity, mut toast) in &mut toasts {
        if toast.resolved {
            continue;
        }
        // A queued toast advances its *wait* instead of its age, which is what
        // eventually promotes it (see `queued` / `aged_rank`). Crossing an aging
        // step changes the stack order, so ask for a restack — nothing else
        // would, since no toast was added.
        if toast.overflowed {
            let before = aged_rank(toast.priority, toast.queued);
            toast.queued += dt;
            if aged_rank(toast.priority, toast.queued) != before {
                restack.write(RestackToasts);
            }
        }
        if !should_age(toast.overflowed, toast.hovered, toast.lifetime) {
            continue;
        }
        toast.age += dt;
        let total = toast.lifetime + crate::notifications::TOAST_FADE_SECS;
        if toast.age >= total {
            toast.resolved = true;
            resolves.write(ResolveNotification {
                toast: entity,
                button: toast.default_button.map(ButtonName::Borrowed),
            });
        } else if toast.age > toast.lifetime {
            let faded = (toast.age - toast.lifetime) / crate::notifications::TOAST_FADE_SECS;
            toast.opacity = (1.0 - faded).clamp(0.0, 1.0);
        } else {
            toast.opacity = 1.0;
        }
    }
}

/// Turn each [`DismissNotification`] into a [`ResolveNotification`] (no button)
/// for the toast bearing that id, if it is still live.
fn handle_dismiss(
    mut dismissals: MessageReader<DismissNotification>,
    toasts: Query<(Entity, &Toast)>,
    mut resolves: MessageWriter<ResolveNotification>,
) {
    for dismissal in dismissals.read() {
        if let Some((entity, _toast)) = toasts
            .iter()
            .find(|(_entity, toast)| toast.id == dismissal.id)
        {
            resolves.write(ResolveNotification::dismissed(entity));
        }
    }
}

/// Resolve each teardown: record the response and (if ticked) the suppression,
/// clear the dedup index, emit the public [`NotificationResponse`], and despawn
/// the toast (recursively, so a modal's scrim and dialog both go). Deduplicates
/// repeat resolves for one toast within a frame.
fn resolve_notifications(
    mut commands: Commands,
    mut resolutions: MessageReader<ResolveNotification>,
    mut manager: ResMut<NotificationManager>,
    widgets: ResolveWidgets,
    mut responses: MessageWriter<NotificationResponse>,
    mut settings: Option<ResMut<ViewerSettings>>,
) {
    let ResolveWidgets {
        toasts,
        children,
        checkboxes,
        editors,
    } = widgets;
    let mut handled: std::collections::HashSet<Entity> = std::collections::HashSet::new();
    for resolution in resolutions.read() {
        if !handled.insert(resolution.toast) {
            continue;
        }
        let Ok(toast) = toasts.get(resolution.toast) else {
            // Already torn down (e.g. a stale expiry after a click).
            continue;
        };
        let ignored = children
            .iter_descendants(resolution.toast)
            .any(|node| checkboxes.get(node).unwrap_or(false));
        // A ticked checkbox records what its kind means: a suppression for
        // the suppressible kinds (plus, for `LastResponse`, the button to
        // replay — the reference saves the response under `Default<name>`),
        // and nothing at all for `CheckboxOnly`, whose state rides the
        // response for the template's owner alone.
        if ignored
            && let Some(settings) = settings.as_deref_mut()
            && let Some(tmpl) = template(toast.template)
            && tmpl.ignore.is_suppressible()
        {
            settings.set_account(toast.template, SettingValue::Bool(false));
            if tmpl.ignore == NotificationIgnore::LastResponse
                && let Some(button) = resolution.button.as_deref()
            {
                settings.set_account(
                    &last_response_setting_name(toast.template),
                    SettingValue::String(button.to_owned()),
                );
            }
        }
        manager.record_response(toast.id, resolution.button.clone());
        manager.clear_unique(toast.id);
        // The input field's edited text, for a template that carries one —
        // read only when a button was chosen (a dismissal submits nothing).
        let input = resolution
            .button
            .as_ref()
            .and(toast.input_field)
            .and_then(|field| editors.get(field).ok())
            .map(|(editor, secret)| {
                // A masked field's editor holds only bullets; the typed text
                // is its password field's.
                secret.map_or_else(
                    || editor.value().to_string(),
                    |secret| secret.secret().to_owned(),
                )
            });
        responses.write(NotificationResponse {
            id: toast.id,
            template: toast.template,
            button: resolution.button.clone(),
            ignored,
            input,
        });
        commands.entity(resolution.toast).despawn();
    }
}

/// A bare app holding the host's resolve path and an empty channel to adopt
/// into — for a bespoke card's test to click its buttons and read back what
/// the history recorded, without the rest of the host.
#[cfg(test)]
pub(crate) fn resolve_test_app() -> (App, NotificationChannelRoot) {
    let mut app = App::new();
    app.add_message::<ResolveNotification>()
        .add_message::<NotificationResponse>()
        .init_resource::<NotificationManager>()
        .add_systems(Update, resolve_notifications);
    // Every key resolves to itself, so a card's labels are its locale keys.
    crate::i18n::install_untranslated(&mut app);
    let channel = app.world_mut().spawn(Node::default()).id();
    let overflow = app
        .world_mut()
        .spawn((Node::default(), ChildOf(channel)))
        .id();
    (app, NotificationChannelRoot { channel, overflow })
}

/// The response the history recorded for the only notification in `app`'s
/// [`NotificationManager`], or `None` while it has none.
#[cfg(test)]
pub(crate) fn recorded_response(app: &App) -> Option<String> {
    app.world()
        .resource::<NotificationManager>()
        .history()
        .last()
        .and_then(|record| record.response.as_deref())
        .map(ToOwned::to_owned)
}

/// Click the button whose [`Name`] is `name` and run the resolve; the response
/// the history recorded, as [`recorded_response`].
///
/// # Errors
///
/// When no entity has that name.
#[cfg(test)]
pub(crate) fn click_named(app: &mut App, name: &str) -> Result<Option<String>, String> {
    let mut named = app.world_mut().query::<(Entity, &Name)>();
    let entity = named
        .iter(app.world())
        .find(|(_entity, entity_name)| entity_name.as_str() == name)
        .map(|(entity, _name)| entity)
        .ok_or_else(|| format!("no button named {name}"))?;
    app.world_mut().trigger(Activate {
        entity,
        button: None,
    });
    app.update();
    Ok(recorded_response(app))
}

/// Scale each fading node's colours by its toast's opacity, capturing the base
/// colour the first frame the fade begins (see [`FadeColor`]). A full-opacity
/// toast is left under the skin's control.
fn apply_toast_opacity(
    toasts: Query<&Toast>,
    mut faders: Query<(
        &mut FadeColor,
        Option<&mut BackgroundColor>,
        Option<&mut TextColor>,
    )>,
) {
    for (mut fade, background, text) in &mut faders {
        let opacity = toasts.get(fade.toast).map_or(1.0, |toast| toast.opacity);
        if opacity >= 1.0 {
            // Under the skin's control at full opacity; reset so a re-fade
            // recaptures a possibly re-themed colour.
            fade.base_bg = None;
            fade.base_text = None;
            continue;
        }
        if let Some(mut background) = background {
            let base = *fade.base_bg.get_or_insert(background.0);
            background.0 = base.with_alpha(base.alpha() * opacity);
        }
        if let Some(mut text) = text {
            let base = *fade.base_text.get_or_insert(text.0);
            text.0 = base.with_alpha(base.alpha() * opacity);
        }
    }
}

/// Whether a toast's on-screen timer runs this frame: only a kind that expires
/// at all ([`Toast::lifetime`] above zero), only while the pointer is off it (the
/// reference `stopToastTimer`), and only while it is actually on screen — a
/// queued toast must not expire unseen.
///
/// Extracted because it is half of the starvation bug: pausing a queued toast is
/// right, and is only safe while something else guarantees the queue drains
/// ([`aged_rank`]).
const fn should_age(overflowed: bool, hovered: bool, lifetime: f32) -> bool {
    lifetime > 0.0 && !hovered && !overflowed
}

/// A priority's index, `0` (least prominent) to [`TOP_PRIORITY_RANK`], so a
/// queued toast's rank can be raised a step at a time.
const fn priority_rank(priority: NotificationPriority) -> u8 {
    match priority {
        NotificationPriority::Unspecified => 0,
        NotificationPriority::Low => 1,
        NotificationPriority::Normal => 2,
        NotificationPriority::High => 3,
        NotificationPriority::Critical => 4,
    }
}

/// The highest [`priority_rank`], the ceiling aging raises a queued toast to.
const TOP_PRIORITY_RANK: u8 = priority_rank(NotificationPriority::Critical);

/// The rank a toast sorts at: its own priority, raised one step per whole
/// [`QUEUE_AGING_SECS`] it has spent queued, capped at [`TOP_PRIORITY_RANK`].
///
/// This is the whole of the anti-starvation guarantee. A toast that has waited
/// `4 × QUEUE_AGING_SECS` sorts at the top rank whatever it was raised at, and
/// the wait tie-break inside a rank then puts it above every *fresh* toast of
/// that rank — so no number of higher-priority arrivals can keep it queued
/// beyond that bound. Below the bound priority still wins, which is why aging is
/// gradual rather than a single "queued too long, go first" flag: a critical
/// alert raised now is not made to wait behind a tip that has been queued a
/// while.
fn aged_rank(priority: NotificationPriority, queued: f32) -> u8 {
    let mut rank = priority_rank(priority);
    let mut waited = queued;
    while rank < TOP_PRIORITY_RANK && waited >= QUEUE_AGING_SECS {
        rank = rank.saturating_add(1);
        waited -= QUEUE_AGING_SECS;
    }
    rank
}

/// Order two toasts in the stack: highest [`aged_rank`] first (the top, most
/// visible end), then the longest-queued first so a toast that has waited takes
/// the slot ahead of a fresh one of the same rank *and* keeps it once promoted,
/// then the newer (smaller age) first so a fresh toast of equal standing sits
/// above an older one.
fn compare_toasts(first: &Toast, second: &Toast) -> Ordering {
    aged_rank(second.priority, second.queued)
        .cmp(&aged_rank(first.priority, first.queued))
        .then_with(|| second.queued.total_cmp(&first.queued))
        .then_with(|| first.age.total_cmp(&second.age))
}

/// Split a stack order into the toasts that are shown and the toasts that queue
/// behind them, at [`MAX_VISIBLE_TOASTS`].
fn visible_split<T>(ordered: &[T]) -> (&[T], &[T]) {
    ordered.split_at(ordered.len().min(MAX_VISIBLE_TOASTS))
}

/// Asks [`order_channel_by_priority`] to re-sort the stack for a reason other
/// than a toast being added — today, a queued toast whose wait has raised its
/// [`aged_rank`]. Deliberately *not* a per-frame sort: an unconditional re-sort
/// would fight the manual `cycle_toasts` rotation (and rewrite the channel's
/// children every frame, which is the per-frame-write pattern the UI audit
/// records).
#[derive(Message, Debug, Clone, Copy)]
struct RestackToasts;

/// Keep the corner channel ordered by [`compare_toasts`]: a higher-ranked toast
/// floats to the more visible top of the stack. Runs when a toast is added (a
/// removal preserves the surviving order, so no reorder is needed) or when a
/// queued toast's wait has changed its rank ([`RestackToasts`]).
fn order_channel_by_priority(
    mut commands: Commands,
    channel: Option<Res<NotificationChannelRoot>>,
    added: Query<(), Added<Toast>>,
    mut restack: MessageReader<RestackToasts>,
    children: Query<&Children>,
    toasts: Query<&Toast>,
) {
    let asked = restack.read().count() > 0;
    if added.is_empty() && !asked {
        return;
    }
    let Some(channel) = channel else {
        return;
    };
    let Ok(current) = children.get(channel.channel) else {
        return;
    };
    let mut ordered: Vec<Entity> = current
        .iter()
        .filter(|entity| toasts.contains(*entity))
        .collect();
    ordered.sort_by(
        |first, second| match (toasts.get(*first), toasts.get(*second)) {
            (Ok(first), Ok(second)) => compare_toasts(first, second),
            _unexpected => Ordering::Equal,
        },
    );
    // The overflow control stays the last child, below the stack.
    ordered.push(channel.overflow);
    commands.entity(channel.channel).add_children(&ordered);
}

/// Cap the visible stack at `MAX_VISIBLE_TOASTS`: show the top toasts in the
/// channel's order and hide (and pause) the rest. Runs every frame (cheap: a
/// handful of nodes), so a dismissal promotes the next queued toast.
///
/// Split from [`update_overflow_control`], which paints the "N more ▸" button,
/// so this half — the one carrying the visible/queued decision the starvation
/// invariant is about — can be driven headlessly without an i18n bundle.
fn apply_toast_overflow(
    channel: Option<Res<NotificationChannelRoot>>,
    children: Query<&Children>,
    mut toasts: Query<(&mut Toast, &mut Node)>,
) {
    let Some(channel) = channel else {
        return;
    };
    let Ok(current) = children.get(channel.channel) else {
        return;
    };
    let stack: Vec<Entity> = current
        .iter()
        .filter(|entity| toasts.contains(*entity))
        .collect();
    let (visible, _queued) = visible_split(&stack);
    let shown = visible.len();
    for (index, child) in stack.iter().enumerate() {
        let Ok((mut toast, mut node)) = toasts.get_mut(*child) else {
            continue;
        };
        let visible = index < shown;
        let display = if visible {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
        if toast.overflowed == visible {
            toast.overflowed = !visible;
        }
    }
}

/// Drop the toasts past [`MAX_QUEUED_TOASTS`] so a flood of in-world
/// notifications cannot grow the channel without limit.
///
/// The ones dropped are the **most recently raised**, not the lowest-ranked: a
/// full queue refuses new arrivals rather than discarding a toast that has been
/// waiting, which is what the aging in [`aged_rank`] spent that wait earning. A
/// cap that dropped the tail of the stack order would delete exactly the starving
/// toast this task exists to rescue.
///
/// Only a **fading** toast is eligible: one that waits for an answer is kept
/// however deep the queue is (see [`MAX_QUEUED_TOASTS`]), and a queue made
/// entirely of those is left alone rather than silently thinned.
///
/// A drop is a resolve with no button — exactly what the close × writes — so the
/// notification's history entry, dedup index and persistence are torn down by the
/// one path that knows how, and the drop is logged rather than silent.
fn cap_queued_toasts(
    channel: Option<Res<NotificationChannelRoot>>,
    children: Query<&Children>,
    toasts: Query<&Toast>,
    mut resolves: MessageWriter<ResolveNotification>,
) {
    let Some(channel) = channel else {
        return;
    };
    let Ok(current) = children.get(channel.channel) else {
        return;
    };
    let stack: Vec<Entity> = current
        .iter()
        .filter(|entity| toasts.get(*entity).is_ok_and(|toast| !toast.resolved))
        .collect();
    let (_visible, queued) = visible_split(&stack);
    let excess = queued.len().saturating_sub(MAX_QUEUED_TOASTS);
    if excess == 0 {
        return;
    }
    // Youngest first, by how long the toast has existed at all: `age` runs while
    // it is shown and `queued` while it is not, so their sum is its life so far
    // however often it changed places.
    let mut eligible: Vec<(f32, Entity)> = queued
        .iter()
        .filter_map(|entity| {
            let toast = toasts.get(*entity).ok()?;
            // An alert waiting for its answer is not ours to discard.
            (toast.lifetime > 0.0).then_some((toast.age + toast.queued, *entity))
        })
        .collect();
    eligible.sort_by(|first, second| first.0.total_cmp(&second.0));
    for (_life, entity) in eligible.iter().take(excess) {
        let template = toasts.get(*entity).map_or("", |toast| toast.template);
        warn!(
            template,
            queued = queued.len(),
            "notification: the toast queue is full, dropping the newest queued toast"
        );
        resolves.write(ResolveNotification::dismissed(*entity));
    }
}

/// Drive the overflow control — shown as a "N more ▸" button when toasts are
/// queued, hidden otherwise. Runs every frame so the count stays current.
fn update_overflow_control(
    channel: Option<Res<NotificationChannelRoot>>,
    translator: Translator,
    children: Query<&Children>,
    toasts: Query<&Toast>,
    mut control_node: Query<&mut Node, (With<OverflowControl>, Without<Toast>)>,
    mut control_text: Query<&mut Text, With<OverflowControl>>,
) {
    let Some(channel) = channel else {
        return;
    };
    let Ok(current) = children.get(channel.channel) else {
        return;
    };
    let shown = current
        .iter()
        .filter(|entity| toasts.contains(*entity))
        .count();
    let hidden = shown.saturating_sub(MAX_VISIBLE_TOASTS);
    if let Ok(mut node) = control_node.get_mut(channel.overflow) {
        let display = if hidden > 0 {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
    }
    if hidden > 0
        && let Ok(mut text) = control_text.get_mut(channel.overflow)
    {
        let count = i64::try_from(hidden).unwrap_or(i64::MAX);
        let label = translator.format(
            "notification-overflow",
            &crate::i18n::TransArgs::new().int("count", count),
        );
        if text.0 != label {
            text.0 = label;
        }
    }
}

/// Rotate the queued toasts on a [`CycleToasts`] (the overflow control was
/// clicked): move the top toast to the back so the next hidden one comes into
/// view. A new toast re-sorts the stack ([`order_channel_by_priority`]); this is
/// the manual page-through in between.
fn cycle_toasts(
    mut commands: Commands,
    mut events: MessageReader<CycleToasts>,
    channel: Option<Res<NotificationChannelRoot>>,
    children: Query<&Children>,
    toasts: Query<&Toast>,
) {
    if events.read().count() == 0 {
        return;
    }
    let Some(channel) = channel else {
        return;
    };
    let Ok(current) = children.get(channel.channel) else {
        return;
    };
    let mut ordered: Vec<Entity> = current
        .iter()
        .filter(|entity| toasts.contains(*entity))
        .collect();
    if ordered.len() <= MAX_VISIBLE_TOASTS {
        return;
    }
    ordered.rotate_left(1);
    ordered.push(channel.overflow);
    commands.entity(channel.channel).add_children(&ordered);
}

/// Log each resolved notification's outcome against its history record — the
/// host's own consumer of the [`NotificationResponse`] stream until the specific
/// dialog tasks wire their protocol replies, and a useful diagnostic (every
/// notification's content and answer, one line). Reads the history ring the
/// future list / history panel ([[viewer-notification-history]]) renders.
fn log_notification_responses(
    mut responses: MessageReader<NotificationResponse>,
    manager: Res<NotificationManager>,
) {
    for response in responses.read() {
        if let Some(record) = manager.history().find(|record| record.id == response.id) {
            debug!(
                template = record.template,
                kind = ?record.kind,
                body = record.body.as_str(),
                recorded = ?record.response,
                button = ?response.button,
                ignored = response.ignored,
                input = ?response.input,
                "notification resolved"
            );
        } else {
            debug!(
                template = response.template,
                button = ?response.button,
                ignored = response.ignored,
                input = ?response.input,
                "notification resolved (not in history)"
            );
        }
    }
}

/// The server alert key of a Marketplace listing changed by the service,
/// which the inventory's marketplace answers.
const SLM_UPDATE_FOLDER_ALERT: &str = "SLM_UPDATE_FOLDER";

/// **The live source** (viewer-only): surface the simulator's `AlertMessage` and
/// `AgentAlertMessage` — a stream nothing consumed before — as notifications. A
/// modal `AgentAlertMessage` becomes the modal [`GenericAlert`] confirm; a plain
/// alert becomes a [`SystemMessage`] notify. A keyed `AlertInfo` whose key names
/// a catalogue template raises that template with the `ExtraParams` as `[KEY]`
/// substitutions.
///
/// [`GenericAlert`]: crate::notifications::NOTIFICATIONS
/// [`SystemMessage`]: crate::notifications::NOTIFICATIONS
pub fn ingest_alert_messages(
    mut events: MessageReader<SlEvent>,
    mut show: MessageWriter<ShowNotification>,
    display: sl_viewer_world_api::rlv_display::RlvDisplayFilter,
    avatars: Option<Res<sl_viewer_world_api::AvatarState>>,
) {
    // A simulator's own words, not a catalogued notice, lose every place and
    // every hidden name under RLV (`process_alert_core`).
    let filtered = |text: &str| match avatars.as_deref() {
        Some(avatars) => display.filter_text(text, avatars),
        None => text.to_owned(),
    };
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::AlertMessage {
                message,
                alert_info,
                ..
            } => {
                // A restart notice is the countdown card's to show
                // (`crate::region_restart`).
                if crate::region_restart::is_restart_notice(message, alert_info) {
                    continue;
                }
                // The marketplace's listing update is the inventory's to
                // answer (`sl_viewer_inventory::marketplace`), which asks the
                // service for the listing again and raises the template only
                // for one it cannot ask about (the reference's
                // `LLMarketplaceData` alert callback).
                if alert_info
                    .iter()
                    .any(|info| info.message == SLM_UPDATE_FOLDER_ALERT)
                {
                    continue;
                }
                // A place refused for its maturity rating is asked about by
                // `sl_viewer_places`, which offers what helps. A teleport's
                // refusal comes with its failure, never here.
                if alert_info
                    .iter()
                    .filter_map(MaturityRefusal::from_alert)
                    .any(|refusal| refusal.refused != RefusedForMaturity::Teleport)
                {
                    continue;
                }
                // A keyed alert whose key is in the catalogue raises that template
                // with the parameters substituted; otherwise the plain string is a
                // generic system message.
                let keyed = alert_info
                    .iter()
                    .find_map(|info| template(&info.message).map(|tmpl| (info, tmpl)));
                if let Some((info, tmpl)) = keyed {
                    let mut request = ShowNotification::new(tmpl.name);
                    request.args =
                        crate::notifications::NotificationArgs::from_pairs(info.parameters());
                    show.write(request);
                    continue;
                }
                match named_server_alert(message) {
                    NamedAlert::Catalogued(name) => {
                        show.write(ShowNotification::new(name));
                    }
                    NamedAlert::Plain(text) | NamedAlert::Important(text) if !text.is_empty() => {
                        show.write(
                            ShowNotification::new("SystemMessage").with_body(filtered(text)),
                        );
                    }
                    NamedAlert::Plain(_empty) | NamedAlert::Important(_empty) => {}
                }
            }
            SlSessionEvent::AgentAlertMessage { modal, message, .. } => {
                if crate::region_restart::is_restart_notice(message, &[]) {
                    continue;
                }
                match named_server_alert(message) {
                    NamedAlert::Catalogued(name) => {
                        show.write(ShowNotification::new(name));
                    }
                    NamedAlert::Plain(text) if !text.is_empty() => {
                        let template_name = if *modal {
                            "GenericAlert"
                        } else {
                            "SystemMessage"
                        };
                        show.write(ShowNotification::new(template_name).with_body(filtered(text)));
                    }
                    NamedAlert::Important(text) if !text.is_empty() => {
                        show.write(
                            ShowNotification::new("SystemMessage").with_body(filtered(text)),
                        );
                    }
                    NamedAlert::Plain(_empty) | NamedAlert::Important(_empty) => {}
                }
            }
            _other => {}
        }
    }
}

/// The prefix a simulator puts before the *name* of an alert-channel
/// notification it wants raised, instead of a text to show (the reference's
/// `process_alert_core`, `ALERT_PREFIX`).
const ALERT_NAME_PREFIX: &str = "ALERT: ";

/// The same for a notification-channel one (`NOTIFY_PREFIX`). Second Life
/// refuses entry to a closed parcel this way: `NOTIFY: Cannot enter parcel:
/// not a group member`, measured on aditi on 2026-10-05.
const NOTIFY_NAME_PREFIX: &str = "NOTIFY: ";

/// What a plain alert string asks the viewer to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NamedAlert<'a> {
    /// The string names this catalogue template; its own text is shown.
    Catalogued(&'static str),
    /// The string is the text to show.
    Plain(&'a str),
    /// The string was marked important with a leading `/` (OpenSim's
    /// refusals of a pass, among others): the text after it, shown as a
    /// system message whether or not the alert asked to be modal.
    Important(&'a str),
}

/// Reads a plain alert string the way the reference's `process_alert_core`
/// does: one that begins `ALERT: ` or `NOTIFY: ` names a notification rather
/// than being one, so that a simulator's alerts can be translated.
///
/// A name the catalogue does not have is shown as the text it is, without the
/// prefix — the simulator said *something*, and a raw `NOTIFY: ` in front of
/// it helps nobody. One that begins `/` is the text after it, marked
/// important (the reference's "show in upper-right box, not tip").
fn named_server_alert(message: &str) -> NamedAlert<'_> {
    if let Some(text) = message.strip_prefix('/') {
        return NamedAlert::Important(text);
    }
    let Some(name) = message
        .strip_prefix(ALERT_NAME_PREFIX)
        .or_else(|| message.strip_prefix(NOTIFY_NAME_PREFIX))
    else {
        return NamedAlert::Plain(message);
    };
    template(name).map_or(NamedAlert::Plain(name), |known| {
        NamedAlert::Catalogued(known.name)
    })
}

/// Whether `key`'s last raise is at least [`COMMAND_FAILURE_COOLDOWN`] old,
/// recording `now` as its latest raise when it is.
///
/// The one coalescing rule the two protocol-report systems share: both watch a
/// stream that can repeat every frame while the session is unhealthy, and both
/// want at most one toast per distinct subject per window. Returning `false`
/// suppresses only the *toast* — the failure itself is already logged where it
/// happened.
fn off_cooldown<K: Eq + std::hash::Hash>(
    last_raised: &mut HashMap<K, Duration>,
    key: K,
    now: Duration,
) -> bool {
    if last_raised
        .get(&key)
        .is_some_and(|raised| now.saturating_sub(*raised) < COMMAND_FAILURE_COOLDOWN)
    {
        return false;
    }
    let _previous = last_raised.insert(key, now);
    true
}

/// How long the same command's send-failure notification is suppressed after
/// being raised. The driver queues per-frame commands (camera, controls), so a
/// circuit that is down would otherwise raise the same failure every frame; the
/// network thread still logs each occurrence.
pub const COMMAND_FAILURE_COOLDOWN: Duration = Duration::from_secs(10);

/// **The live source** (viewer-only): surface a queued protocol command whose
/// send **failed** — the request never reached the simulator, so the user's
/// delete, rez, terraform or parcel edit did nothing — as a
/// [`ViewerCommandSendFailed`] toast naming the action and the reason.
///
/// Raises are coalesced per command name on a [`COMMAND_FAILURE_COOLDOWN`], and
/// the catalogue entry is `unique` with the command name as its context, so a
/// command that fails every frame replaces its own toast rather than stacking.
/// Suppressing a *raise* is not suppressing the *error*: the driver's network
/// thread logs every failure as it happens.
///
/// [`ViewerCommandSendFailed`]: crate::notifications::NOTIFICATIONS
pub fn announce_command_failures(
    mut failures: MessageReader<SlCommandFailed>,
    mut show: MessageWriter<ShowNotification>,
    time: Res<Time>,
    mut last_raised: Local<HashMap<&'static str, Duration>>,
) {
    let now = time.elapsed();
    for failure in failures.read() {
        if !off_cooldown(&mut last_raised, failure.command, now) {
            continue;
        }
        show.write(
            ShowNotification::new("ViewerCommandSendFailed")
                .arg("COMMAND", failure.command.to_owned())
                .arg("REASON", failure.error.to_string())
                // The `unique` context: one live toast per failing command.
                .with_context(failure.command.to_owned()),
        );
    }
}

/// The name of the developer setting that turns protocol-diagnostic collection
/// on and off (section `diagnostics`).
pub const SETTING_COLLECT_DIAGNOSTICS: &str = "CollectProtocolDiagnostics";

/// The settings section the diagnostics knobs live under.
const DIAGNOSTICS_SECTION: &[&str] = &["diagnostics"];

/// The `ExpectedReplyMissing` request labels that reach the **user** rather
/// than only the log.
///
/// An allowlist, not a filter, because the label is an open vocabulary and most
/// of what lands in it is not the user's business:
///
/// - a **capability** name, when a driver reports a failed CAPS request this
///   way. Most are background fetches, and a capability the grid does not
///   implement at all fails on every login (stock OpenSim and
///   `SimulatorFeatures`) — a permanent toast about a grid's feature set.
/// - a **message** name, when a reliable packet exhausted its retransmissions.
///   The session tears the circuit down straight after, so the disconnect is
///   the news; a toast naming the packet would arrive alongside it.
/// - [`Diagnostic::LOGOUT_REQUEST`], which the logout itself already surfaces.
///
/// What is left is [`Diagnostic::SIT_REQUEST`]: the session keeps running,
/// nothing else is surfaced, and the agent is simply left standing. New entries
/// belong here only when the same three things are true — the user asked for
/// it, it silently did not happen, and nothing else says so.
pub const USER_VISIBLE_REQUESTS: &[&str] = &[Diagnostic::SIT_REQUEST];

/// How many distinct "expected, unmodelled" diagnostics are remembered for the
/// log-once rule before it degrades to logging every occurrence.
///
/// The keys are grid-controlled strings (a capability event name), so the set is
/// bounded rather than trusted; a real grid produces a few dozen.
const DIAGNOSTIC_LOG_ONCE_CAP: usize = 256;

/// Register the diagnostics developer settings.
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        DIAGNOSTICS_SECTION,
        SETTING_COLLECT_DIAGNOSTICS,
        SettingValue::Bool(true),
        "setting-desc-CollectProtocolDiagnostics",
    );
}

/// **The live source** (viewer-only): drain the protocol
/// [`Diagnostic`] stream — the anomalies the session
/// would otherwise silently drop — into the log, and raise a
/// [`ViewerRequestNoReply`] toast for the one class a *user* can feel.
///
/// Level per variant, because the five are not equally interesting:
///
/// - `DecodeFailed` and `CapsDecodeFailed` are genuine protocol gaps in this
///   client and are rare, so they are `warn`; the failed decode's captured bytes
///   follow at `debug`, since a hexdump does not belong in a warning line.
/// - `ExpectedReplyMissing` means something the session asked for was never
///   answered — `warn`, plus the toast below.
/// - `UnhandledMessage` and `UnknownCapsEvent` are *expected*: they name traffic
///   this client does not model, they repeat for every arrival, and on some
///   grids they never stop. They are `debug`, and each distinct one is logged
///   **once** — building the dedup key only when that level is actually on, so
///   the ordinary run pays nothing for them.
///
/// Only `ExpectedReplyMissing` reaches the screen, and only for the labels in
/// [`USER_VISIBLE_REQUESTS`] — coalesced per label like
/// [`announce_command_failures`]. See that list for why it is an allowlist.
///
/// [`ViewerRequestNoReply`]: crate::notifications::NOTIFICATIONS
pub fn ingest_protocol_diagnostics(
    mut diagnostics: MessageReader<SlDiagnostic>,
    mut show: MessageWriter<ShowNotification>,
    time: Res<Time>,
    mut logged_once: Local<HashSet<String>>,
    mut last_raised: Local<HashMap<String, Duration>>,
) {
    let now = time.elapsed();
    for SlDiagnostic(diagnostic) in diagnostics.read() {
        match diagnostic {
            Diagnostic::UnhandledMessage { .. } | Diagnostic::UnknownCapsEvent { .. } => {
                if !tracing::enabled!(tracing::Level::DEBUG) {
                    continue;
                }
                let line = diagnostic.to_string();
                // Past the cap the set stops growing and the rule degrades to
                // logging every occurrence — noisy, but only at a level the
                // developer asked for, and never unbounded memory.
                if logged_once.len() < DIAGNOSTIC_LOG_ONCE_CAP && !logged_once.insert(line.clone())
                {
                    continue;
                }
                debug!("protocol diagnostic: {line}");
            }
            Diagnostic::DecodeFailed { .. } => {
                warn!("protocol diagnostic: {diagnostic}");
                if let Some(dump) = diagnostic.hexdump() {
                    debug!("the bytes that failed to decode:\n{dump}");
                }
            }
            Diagnostic::CapsDecodeFailed { .. } => {
                warn!("protocol diagnostic: {diagnostic}");
            }
            Diagnostic::ExpectedReplyMissing { request, .. } => {
                warn!("protocol diagnostic: {diagnostic}");
                if !USER_VISIBLE_REQUESTS.contains(&request.as_str()) {
                    continue;
                }
                if !off_cooldown(&mut last_raised, request.clone(), now) {
                    continue;
                }
                show.write(
                    ShowNotification::new("ViewerRequestNoReply")
                        .arg("REQUEST", request.clone())
                        // The `unique` context: one live toast per request.
                        .with_context(request.clone()),
                );
            }
            // `Diagnostic` is `#[non_exhaustive]`: a kind added upstream still
            // reaches the log rather than vanishing.
            other => warn!("protocol diagnostic: {other}"),
        }
    }
}

/// Push the collection switch to the session whenever it changes.
///
/// The plugin is added before the settings store exists, so the driver starts
/// with collection on and this corrects it on the first tick — and on every
/// later edit, from the debug-settings editor or the Advanced menu. Polling
/// [`ViewerSettings`] change detection (rather than the preferences floater's
/// apply hook) is what makes the raw editor work as a writer.
pub fn apply_diagnostics_setting(
    settings: Res<ViewerSettings>,
    mut sl: MessageWriter<SlCommand>,
    mut pushed: Local<Option<bool>>,
) {
    if !settings.is_changed() && pushed.is_some() {
        return;
    }
    let enabled = settings
        .store()
        .get_bool(SETTING_COLLECT_DIAGNOSTICS)
        .unwrap_or(true);
    if *pushed == Some(enabled) {
        return;
    }
    *pushed = Some(enabled);
    sl.write(SlCommand(Command::SetDiagnostics(enabled)));
}

/// **The demo source** (viewer-only, gated on [`DEMO_ENV`]): raise a staggered
/// spread of sample notifications so the live stacking / timeout / fade / modal
/// behaviour can be watched without a server alert. The plugin registers it
/// only when the env var is set.
///
/// Two stages, spaced in time: first the four **corner** toasts (after a short
/// settle so the Fluent bundle has loaded and their text resolves through i18n
/// rather than echoing raw keys), then a few seconds later the centred **modal**
/// — so the corner stack is seen in its corner before the modal's scrim covers
/// it. Bodies are resolved through [`Translator`] so they localise like the rest
/// of the UI.
pub fn spawn_notification_demo(
    time: Res<Time>,
    translator: Translator,
    mut show: MessageWriter<ShowNotification>,
    mut stage: Local<u8>,
    mut elapsed: Local<f32>,
) {
    if *stage >= 2 {
        return;
    }
    *elapsed += time.delta_secs();
    if *stage == 0 {
        // Let the i18n bundle (an async asset) and the login settle, so the toast
        // text resolves through Fluent rather than falling back to its raw key.
        if *elapsed < DEMO_START_DELAY_SECS {
            return;
        }
        show.write(
            ShowNotification::new("SystemTip").with_body(translator.get("notification-demo-tip")),
        );
        show.write(
            ShowNotification::new("SystemMessage")
                .with_body(translator.get("notification-demo-notify")),
        );
        show.write(
            ShowNotification::new("RegionRestartMinutes")
                .arg("MINUTES", "5")
                // The reference dedups a restart countdown per region; the context
                // scopes the `unique` so two regions' restarts coexist.
                .with_context("demo-region"),
        );
        show.write(
            ShowNotification::new("GenericAlert")
                .with_body(translator.get("notification-demo-alert")),
        );
        *stage = 1;
        *elapsed = 0.0;
        return;
    }
    if *elapsed >= DEMO_MODAL_DELAY_SECS {
        show.write(ShowNotification::new("ConfirmQuit"));
        *stage = 2;
    }
}

/// The gallery / test-harness specimen (`viewer-ui-test-harness`): a static
/// alert-style toast card — a paragraph body, an OK / Cancel button row and the
/// ignore checkbox — built through the same `build_toast_card` the live host
/// uses, minus the handlers (its buttons emit an inert [`UiAction`]).
pub fn spawn_notification_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: ElementCx,
) -> Entity {
    let content = ToastContent {
        kind: NotificationKind::Alert,
        // A title so the layout matrix sweeps the header line too.
        title: Some(cx.text("Region restart")),
        body: cx.text(SPECIMEN_BODY),
        buttons: vec![
            ToastButtonSpec {
                name: "OK",
                label: cx.text("OK"),
                is_default: true,
            },
            ToastButtonSpec {
                name: "Cancel",
                label: cx.text("Cancel"),
                is_default: false,
            },
        ],
        ignorable: true,
        ignore_label: cx.text("Don't show me this again"),
        closable: true,
        font_size: cx.font_size,
        // The input field rides the specimen so the harness's layout matrix
        // sweeps the save-outfit-style prompt (body + field + buttons).
        input: Some(cx.text("My Outfit (new)")),
        input_masked: false,
    };
    let card = build_toast_card(commands, &content);
    commands.entity(card.root).insert(ChildOf(parent));
    // The close × is wired inert in the specimen (an action like the buttons).
    if let Some(close) = card.close {
        commands
            .entity(close)
            .insert((Button, TabIndex(0)))
            .observe(
                move |_activate: On<Activate>, mut actions: MessageWriter<UiAction>| {
                    actions.write(UiAction {
                        element: NOTIFICATION_ELEMENT,
                        action: "close",
                    });
                },
            );
    }
    for (index, (button, name)) in card.buttons.iter().enumerate() {
        let name = *name;
        let tab = i32::try_from(index).unwrap_or(0).saturating_add(1);
        commands
            .entity(*button)
            .insert((Button, TabIndex(tab)))
            .observe(
                move |_activate: On<Activate>, mut actions: MessageWriter<UiAction>| {
                    actions.write(UiAction {
                        element: NOTIFICATION_ELEMENT,
                        action: name,
                    });
                },
            );
    }
    card.root
}

/// How many toasts the overflow specimen says are queued behind the visible one.
const SPECIMEN_QUEUED: usize = 3;

/// The gallery / test-harness specimen of a **full** toast channel: the
/// visible toast ([`spawn_notification_specimen`]'s card) with the "N more ▸"
/// overflow control beneath it, as the live channel draws it once more than
/// `MAX_VISIBLE_TOASTS` toasts are up. The control is the live one
/// (`spawn_overflow_control`) — and with it the skin's `glyph::CYCLE` mark,
/// the only `::after` glyph slot in the viewer, which no other specimen shows.
/// Its press reports an inert [`UiAction`].
pub fn spawn_notification_overflow_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: ElementCx,
) -> Entity {
    let channel = commands
        .spawn((
            column(Val::Px(TOAST_GAP)),
            Name::new("notification-overflow-specimen"),
            ChildOf(parent),
        ))
        .id();
    spawn_notification_specimen(commands, channel, cx);
    let overflow = spawn_overflow_control(commands, channel, cx.font_size, Display::Flex);
    // The English the live control's `notification-overflow` message formats
    // to: a plural selector with a placeable, which a harness without Fluent
    // cannot resolve.
    commands
        .entity(overflow)
        .insert(Text::new(cx.text(&format!("{SPECIMEN_QUEUED} more"))))
        .observe(
            move |_activate: On<Activate>, mut actions: MessageWriter<UiAction>| {
                actions.write(UiAction {
                    element: NOTIFICATION_ELEMENT,
                    action: "overflow",
                });
            },
        );
    channel
}

/// The specimen's body prose — a paragraph long enough to force the wrap the
/// matrix sweeps.
const SPECIMEN_BODY: &str = "The region you are in now will restart in 5 minutes. If you stay in \
    this region you will be logged out until the restart is complete.";

#[cfg(test)]
mod tests {
    use bevy::prelude::{App, Messages, Update};
    use bevy::text::EditableText;
    use bevy::ui::Checked;
    use pretty_assertions::assert_eq;
    use sl_settings::{Scope, SettingValue, SettingsStore};

    use bevy::time::Time;
    use sl_client_bevy::{
        Command, Diagnostic, MessageId, MessageStatus, SessionError, SlCommand, SlCommandFailed,
        SlDiagnostic, WireError,
    };

    use bevy::ecs::schedule::IntoScheduleConfigs as _;
    use bevy::prelude::{ChildOf, Entity, Node};
    use core::cmp::Ordering;

    use super::{
        DoNotDisturbQueue, IgnoreCheckbox, MAX_HELD_NOTIFICATIONS, MAX_QUEUED_TOASTS,
        MAX_VISIBLE_TOASTS, NotificationChannelRoot, QUEUE_AGING_SECS, ResolveNotification,
        RestackToasts, SETTING_COLLECT_DIAGNOSTICS, TOP_PRIORITY_RANK, Toast, ToastSpec,
        adopt_toast, age_and_fade_toasts, aged_rank, announce_command_failures,
        apply_diagnostics_setting, apply_toast_overflow, auto_response_button, cap_queued_toasts,
        compare_toasts, ingest_protocol_diagnostics, live_notifications, order_channel_by_priority,
        priority_rank, resolve_notifications, should_age, visible_split,
    };
    use crate::notifications::{
        NOTIFICATIONS, NotificationButton, NotificationIgnore, NotificationKind,
        NotificationManager, NotificationPriority, NotificationResponse, NotificationTemplate,
        ShowNotification, ToastButton, last_response_setting_name,
    };
    use crate::settings::ViewerSettings;

    /// A boxed error so tests can use `?` instead of the disallowed
    /// `unwrap` / `expect`.
    type TestError = Box<dyn core::error::Error>;

    /// A two-button form for the synthetic templates: "OK" default, "Cancel".
    const TEST_FORM: &[NotificationButton] = &[
        NotificationButton {
            name: "OK",
            label_key: "k-ok",
            is_default: true,
        },
        NotificationButton {
            name: "Cancel",
            label_key: "k-cancel",
            is_default: false,
        },
    ];

    /// A synthetic template with the given ignore kind over [`TEST_FORM`].
    const fn synthetic(ignore: NotificationIgnore) -> NotificationTemplate {
        NotificationTemplate {
            name: "SyntheticIgnoreProbe",
            kind: NotificationKind::Alert,
            message_key: "k-body",
            title_key: None,
            priority: NotificationPriority::Normal,
            persist: false,
            log_to_chat: false,
            unique: false,
            ignore,
            ignore_key: Some("k-ignore"),
            form: TEST_FORM,
            input: None,
        }
    }

    /// A refusal that names a maturity rating is left to the questions of
    /// `sl_viewer_places`; one that names none is raised as it came.
    #[test]
    fn a_refusal_that_names_a_rating_is_left_to_the_questions() {
        use crate::notifications::ShowNotification;
        use bevy::prelude::{App, Messages, Update};
        use sl_client_bevy::{AlertInfo, SlEvent, SlSessionEvent};

        for (extra_params, expected) in [
            (
                "<? LLSD/XML ?>\n<llsd><map><key>_region_access</key>\
                 <integer>21</integer></map></llsd>\n",
                Vec::new(),
            ),
            ("", vec!["RegionEntryAccessBlocked"]),
        ] {
            let mut app = App::new();
            app.add_message::<SlEvent>()
                .add_message::<ShowNotification>()
                .add_systems(Update, super::ingest_alert_messages);
            app.world_mut()
                .write_message(SlEvent(SlSessionEvent::AlertMessage {
                    message: "no".to_owned(),
                    alert_info: vec![AlertInfo {
                        message: "RegionEntryAccessBlocked".to_owned(),
                        extra_params: extra_params.to_owned(),
                    }],
                    agents: Vec::new(),
                }));
            app.update();
            let raised: Vec<_> = app
                .world_mut()
                .resource_mut::<Messages<ShowNotification>>()
                .drain()
                .map(|show| show.template)
                .collect();
            assert_eq!(raised, expected, "{extra_params:?}");
        }
    }

    /// A plain alert that begins `NOTIFY: ` or `ALERT: ` names a catalogue
    /// notification — Second Life's refusal at a closed parcel's line, as
    /// aditi sent it — and is raised as that notification rather than shown as
    /// its own name. Anything else is the text to show, and a name the
    /// catalogue lacks is shown without the prefix.
    #[test]
    fn a_prefixed_server_alert_names_a_notification() {
        use super::{NamedAlert, named_server_alert};
        for name in [
            "Cannot enter parcel: not a group member",
            "Cannot enter parcel: banned",
            "Cannot enter parcel: not on access list",
        ] {
            assert_eq!(
                named_server_alert(&format!("NOTIFY: {name}")),
                NamedAlert::Catalogued(name)
            );
            assert_eq!(
                named_server_alert(&format!("ALERT: {name}")),
                NamedAlert::Catalogued(name)
            );
        }
        // OpenSim's refusal is a sentence, not a name.
        assert_eq!(
            named_server_alert("You are banned from parcel"),
            NamedAlert::Plain("You are banned from parcel")
        );
        assert_eq!(
            named_server_alert("NOTIFY: NoSuchNotificationAnywhere"),
            NamedAlert::Plain("NoSuchNotificationAnywhere")
        );
        // The prefix counts at the start only.
        assert_eq!(
            named_server_alert("He said NOTIFY: Cannot enter parcel: banned"),
            NamedAlert::Plain("He said NOTIFY: Cannot enter parcel: banned")
        );
        // OpenSim marks a pass refusal important with a leading slash, which
        // is not part of the text (land-transactions, 2026-10-17).
        assert_eq!(
            named_server_alert("/You already have a pass valid for 59.87 minutes"),
            NamedAlert::Important("You already have a pass valid for 59.87 minutes")
        );
    }

    /// The default-response kinds auto-answer with the form's default button;
    /// show-again answers nothing — the reference `handleIgnoredNotification`
    /// per kind, with no store involved.
    #[test]
    fn suppressed_kinds_pick_their_auto_response() {
        let default = synthetic(NotificationIgnore::DefaultResponse);
        assert_eq!(auto_response_button(&default, None), Some("OK"));
        let session = synthetic(NotificationIgnore::DefaultResponseSessionOnly);
        assert_eq!(auto_response_button(&session, None), Some("OK"));
        let show_again = synthetic(NotificationIgnore::ShowAgain);
        assert_eq!(auto_response_button(&show_again, None), None);
    }

    /// A last-response template replays the saved button; an unsaved (empty)
    /// or no-longer-matching saved name falls back to the default button.
    #[test]
    fn last_response_replays_the_saved_button() -> Result<(), TestError> {
        let tmpl = synthetic(NotificationIgnore::LastResponse);
        let setting = last_response_setting_name(tmpl.name);
        let mut store = SettingsStore::new();
        store.register(&setting, SettingValue::String(String::new()), "saved")?;
        let mut settings = ViewerSettings::from_store_for_test(store);
        // Unsaved (the registered empty default): the default button.
        assert_eq!(auto_response_button(&tmpl, Some(&settings)), Some("OK"));
        // Saved and still a form button: replayed.
        settings.set_account(&setting, SettingValue::String("Cancel".to_owned()));
        assert_eq!(auto_response_button(&tmpl, Some(&settings)), Some("Cancel"));
        // Saved but no longer a form button (a form edit since): the default.
        settings.set_account(&setting, SettingValue::String("Gone".to_owned()));
        assert_eq!(auto_response_button(&tmpl, Some(&settings)), Some("OK"));
        Ok(())
    }

    /// Drive [`resolve_notifications`] through a throwaway app against a toast
    /// whose [`Toast::input_field`] is a real [`EditableText`] holding
    /// "Renamed Outfit", resolving it with `button`, and return the single
    /// response written (`None` if none was) — the host-level round trip that
    /// a form field's edited text reaches [`NotificationResponse::input`].
    fn resolve_with_field(button: Option<&'static str>) -> Option<NotificationResponse> {
        let mut app = App::new();
        app.add_message::<ResolveNotification>();
        app.add_message::<NotificationResponse>();
        app.init_resource::<NotificationManager>();
        app.add_systems(Update, resolve_notifications);
        let field = app
            .world_mut()
            .spawn(EditableText::new("Renamed Outfit"))
            .id();
        let id = app
            .world_mut()
            .resource_mut::<NotificationManager>()
            .allocate_id();
        let toast = app
            .world_mut()
            .spawn(Toast {
                id,
                template: "RenameOutfit",
                priority: NotificationPriority::Normal,
                default_button: Some("OK"),
                age: 0.0,
                lifetime: 0.0,
                opacity: 1.0,
                hovered: false,
                overflowed: false,
                queued: 0.0,
                resolved: false,
                input_field: Some(field),
            })
            .id();
        app.world_mut().write_message(ResolveNotification {
            toast,
            button: button.map(std::borrow::Cow::Borrowed),
        });
        app.update();
        let messages = app.world().resource::<Messages<NotificationResponse>>();
        let mut cursor = messages.get_cursor();
        cursor.read(messages).next().cloned()
    }

    /// Drive [`resolve_notifications`] against a real catalogue template whose
    /// toast carries a **ticked** ignore checkbox, over a store pre-seeded by
    /// `register`, and return the app for store inspection.
    fn resolve_ticked(
        template: &'static str,
        button: Option<&'static str>,
        register: impl FnOnce(&mut SettingsStore),
    ) -> App {
        let mut store = SettingsStore::new();
        register(&mut store);
        let mut app = App::new();
        app.add_message::<ResolveNotification>();
        app.add_message::<NotificationResponse>();
        app.init_resource::<NotificationManager>();
        app.insert_resource(ViewerSettings::from_store_for_test(store));
        app.add_systems(Update, resolve_notifications);
        let checkbox = app.world_mut().spawn((IgnoreCheckbox, Checked)).id();
        let id = app
            .world_mut()
            .resource_mut::<NotificationManager>()
            .allocate_id();
        let toast = app
            .world_mut()
            .spawn(Toast {
                id,
                template,
                priority: NotificationPriority::Normal,
                default_button: Some("OK"),
                age: 0.0,
                lifetime: 0.0,
                opacity: 1.0,
                hovered: false,
                overflowed: false,
                queued: 0.0,
                resolved: false,
                input_field: None,
            })
            .add_child(checkbox)
            .id();
        app.world_mut().write_message(ResolveNotification {
            toast,
            button: button.map(std::borrow::Cow::Borrowed),
        });
        app.update();
        app
    }

    /// The account-scope override a test's store holds for `name`, if any.
    fn account_override(app: &App, name: &str) -> Option<SettingValue> {
        app.world()
            .resource::<ViewerSettings>()
            .store()
            .get_override(Scope::Account, name)
            .cloned()
    }

    /// Ticking the box on a default-response template records the suppression
    /// (the account-scope `Bool(false)` the raise path honours).
    #[test]
    fn ticked_default_response_records_a_suppression() -> Result<(), TestError> {
        let tmpl = NOTIFICATIONS
            .iter()
            .find(|entry| entry.ignore == NotificationIgnore::DefaultResponse)
            .ok_or("no DefaultResponse template in the catalogue")?;
        let app = resolve_ticked(tmpl.name, None, |store| {
            store
                .register(tmpl.name, SettingValue::Bool(true), "show")
                .ok();
        });
        assert_eq!(
            account_override(&app, tmpl.name),
            Some(SettingValue::Bool(false))
        );
        Ok(())
    }

    /// Ticking the box on a last-response template records the suppression
    /// *and* the chosen button, so the next raise replays it.
    #[test]
    fn ticked_last_response_saves_the_chosen_button() -> Result<(), TestError> {
        let tmpl = NOTIFICATIONS
            .iter()
            .find(|entry| entry.ignore == NotificationIgnore::LastResponse)
            .ok_or("no LastResponse template in the catalogue")?;
        let chosen = tmpl
            .form
            .first()
            .map(|button| button.name)
            .ok_or("a LastResponse template needs a form")?;
        let saved_setting = last_response_setting_name(tmpl.name);
        let app = resolve_ticked(tmpl.name, Some(chosen), |store| {
            store
                .register(tmpl.name, SettingValue::Bool(true), "show")
                .ok();
            store
                .register(&saved_setting, SettingValue::String(String::new()), "saved")
                .ok();
        });
        assert_eq!(
            account_override(&app, tmpl.name),
            Some(SettingValue::Bool(false))
        );
        assert_eq!(
            account_override(&app, &saved_setting),
            Some(SettingValue::String(chosen.to_owned()))
        );
        Ok(())
    }

    /// Ticking the box on a checkbox-only template writes **no** setting — the
    /// state rides the response's `ignored` flag for the owner alone.
    #[test]
    fn ticked_checkbox_only_writes_no_setting() -> Result<(), TestError> {
        let tmpl = NOTIFICATIONS
            .iter()
            .find(|entry| entry.ignore == NotificationIgnore::CheckboxOnly)
            .ok_or("no CheckboxOnly template in the catalogue")?;
        let app = resolve_ticked(tmpl.name, None, |store| {
            store
                .register(tmpl.name, SettingValue::Bool(true), "not written")
                .ok();
        });
        assert_eq!(account_override(&app, tmpl.name), None);
        let messages = app.world().resource::<Messages<NotificationResponse>>();
        let mut cursor = messages.get_cursor();
        let response = cursor.read(messages).next().cloned();
        assert_eq!(response.map(|response| response.ignored), Some(true));
        Ok(())
    }

    /// Choosing a button submits the input field: its edited text arrives on
    /// the response alongside the button name.
    #[test]
    fn resolving_a_button_returns_the_input_fields_text() {
        let response = resolve_with_field(Some("OK"));
        assert_eq!(
            response.as_ref().and_then(|r| r.input.as_deref()),
            Some("Renamed Outfit")
        );
        assert_eq!(
            response.as_ref().and_then(|r| r.button.as_deref()),
            Some("OK")
        );
    }

    /// A dismissal (no button chosen) submits nothing: the response carries no
    /// input text even though the field exists.
    #[test]
    fn dismissing_returns_no_input() {
        let response = resolve_with_field(None);
        assert!(response.is_some(), "a dismissal still writes a response");
        assert_eq!(response.and_then(|r| r.input), None);
    }

    /// An app wired for [`announce_command_failures`] alone.
    fn command_failure_app() -> App {
        let mut app = App::new();
        app.add_message::<SlCommandFailed>();
        app.add_message::<ShowNotification>();
        app.init_resource::<Time>();
        app.add_systems(Update, announce_command_failures);
        app
    }

    /// Drain and return the frame's [`ShowNotification`]s. Draining keeps the
    /// count exact across several `update()`s, which a fresh cursor would not
    /// (the double buffer drops the oldest frame).
    fn drain_raises(app: &mut App) -> Vec<ShowNotification> {
        app.world_mut()
            .resource_mut::<Messages<ShowNotification>>()
            .drain()
            .collect()
    }

    /// A failed command becomes a toast naming the action and the reason, with
    /// the command name as the `unique` context — the whole point of
    /// [`SlCommandFailed`]: an action that did nothing says so.
    #[test]
    fn a_failed_command_raises_a_named_notification() -> Result<(), TestError> {
        let mut app = command_failure_app();
        app.world_mut().write_message(SlCommandFailed {
            command: "DeleteObjects",
            error: SessionError::NoCircuit,
        });
        app.update();
        let raises = drain_raises(&mut app);
        assert_eq!(raises.len(), 1, "one raise for one failure");
        let raise = raises.first().ok_or("no raise was written")?;
        assert_eq!(raise.template, "ViewerCommandSendFailed");
        assert_eq!(raise.context.as_deref(), Some("DeleteObjects"));
        let args: Vec<(&str, &str)> = raise
            .args
            .pairs()
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        assert!(
            args.contains(&("COMMAND", "DeleteObjects")),
            "the toast names the action: {args:?}"
        );
        assert!(
            args.iter()
                .any(|(key, value)| *key == "REASON" && !value.is_empty()),
            "the reason is rendered from the error: {args:?}"
        );
        Ok(())
    }

    /// A per-frame command (camera, controls) fails every frame while the
    /// circuit is down; only the first raise inside the cooldown reaches the
    /// screen, and a *different* command is never suppressed by it.
    #[test]
    fn repeat_failures_are_coalesced_per_command() {
        let mut app = command_failure_app();
        let mut raised = 0;
        for _tick in 0..3 {
            app.world_mut().write_message(SlCommandFailed {
                command: "SetCamera",
                error: SessionError::NoCircuit,
            });
            app.update();
            raised += drain_raises(&mut app).len();
        }
        assert_eq!(raised, 1, "the repeats are coalesced");
        app.world_mut().write_message(SlCommandFailed {
            command: "DeleteObjects",
            error: SessionError::NoCircuit,
        });
        app.update();
        assert_eq!(
            drain_raises(&mut app).len(),
            1,
            "another command has its own cooldown"
        );
    }

    /// An app wired for [`ingest_protocol_diagnostics`] alone.
    fn diagnostic_app() -> App {
        let mut app = App::new();
        app.add_message::<SlDiagnostic>();
        app.add_message::<ShowNotification>();
        app.init_resource::<Time>();
        app.add_systems(Update, ingest_protocol_diagnostics);
        app
    }

    /// Feed one diagnostic and return what reached the screen that frame.
    fn raises_for(app: &mut App, diagnostic: Diagnostic) -> Vec<ShowNotification> {
        app.world_mut().write_message(SlDiagnostic(diagnostic));
        app.update();
        drain_raises(app)
    }

    /// A missing reply for something the user asked for reaches the screen
    /// naming the request — the one diagnostic class a user can feel.
    #[test]
    fn a_missing_reply_raises_a_named_notification() -> Result<(), TestError> {
        let mut app = diagnostic_app();
        let raises = raises_for(
            &mut app,
            Diagnostic::ExpectedReplyMissing {
                request: Diagnostic::SIT_REQUEST.to_owned(),
                sequence: None,
            },
        );
        assert_eq!(raises.len(), 1, "one raise for one missing reply");
        let raise = raises.first().ok_or("no raise was written")?;
        assert_eq!(raise.template, "ViewerRequestNoReply");
        assert_eq!(raise.context.as_deref(), Some("Sit"));
        let args: Vec<(&str, &str)> = raise
            .args
            .pairs()
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        assert!(
            args.contains(&("REQUEST", "Sit")),
            "the toast names the request: {args:?}"
        );
        Ok(())
    }

    /// The missing replies that are *not* the user's business stay off the
    /// screen: a logout (already surfaced as the logout), a capability the grid
    /// does not implement at all (stock OpenSim never serves
    /// `SimulatorFeatures`, so this fires on every login there), and a reliable
    /// packet that died with the circuit (the disconnect is the news).
    #[test]
    fn background_missing_replies_are_not_raised() {
        let mut app = diagnostic_app();
        for (request, sequence) in [
            (Diagnostic::LOGOUT_REQUEST.to_owned(), None),
            ("SimulatorFeatures".to_owned(), None),
            (
                "AgentThrottle".to_owned(),
                Some(sl_client_bevy::SequenceNumber(7)),
            ),
        ] {
            let raises = raises_for(
                &mut app,
                Diagnostic::ExpectedReplyMissing { request, sequence },
            );
            assert!(raises.is_empty(), "only agent operations reach the screen");
        }
    }

    /// The developer-facing variants are logged, never raised: an unmodelled
    /// message or a decode failure is not something to interrupt a user with.
    #[test]
    fn developer_diagnostics_stay_out_of_the_ui() {
        let mut app = diagnostic_app();
        for diagnostic in [
            Diagnostic::UnhandledMessage {
                id: MessageId::High(1),
                name: "SomeMessage",
                status: MessageStatus::Current,
                child: false,
            },
            Diagnostic::UnknownCapsEvent {
                message: "WeirdEvent".to_owned(),
            },
            Diagnostic::CapsDecodeFailed {
                message: "ParcelProperties".to_owned(),
                reason: Some("missing field".to_owned()),
            },
            Diagnostic::DecodeFailed {
                id: MessageId::High(1),
                name: None,
                error: WireError::UnexpectedEof {
                    needed: 4,
                    available: 1,
                },
                raw: vec![0x01, 0x02],
                failed_offset: 1,
            },
        ] {
            let raises = raises_for(&mut app, diagnostic);
            assert!(raises.is_empty(), "developer diagnostics are log-only");
        }
    }

    /// A user retrying the same action against an unresponsive simulator gets
    /// one toast, not one per attempt.
    #[test]
    fn repeat_missing_replies_are_coalesced_per_request() {
        let mut app = diagnostic_app();
        let mut raised = 0;
        for _attempt in 0..3 {
            raised += raises_for(
                &mut app,
                Diagnostic::ExpectedReplyMissing {
                    request: Diagnostic::SIT_REQUEST.to_owned(),
                    sequence: None,
                },
            )
            .len();
        }
        assert_eq!(raised, 1, "the repeats are coalesced");
    }

    /// Every allowlisted label is one the catalogue template can actually
    /// render, and the allowlist never quietly grows to include the background
    /// traffic the live grid produces on every login.
    #[test]
    fn only_agent_operations_are_user_visible() {
        assert_eq!(
            super::USER_VISIBLE_REQUESTS,
            [Diagnostic::SIT_REQUEST],
            "widening this list needs the three tests in its doc comment to hold"
        );
    }

    /// The switch is pushed once at startup and again on every change, and
    /// never re-sent for a write that left it alone — the session must not be
    /// told to reconfigure on every settings edit.
    #[test]
    fn the_collection_switch_is_pushed_on_change_only() -> Result<(), TestError> {
        let mut store = SettingsStore::new();
        store.register(
            SETTING_COLLECT_DIAGNOSTICS,
            SettingValue::Bool(true),
            "collect",
        )?;
        let mut app = App::new();
        app.add_message::<SlCommand>();
        app.insert_resource(ViewerSettings::from_store_for_test(store));
        app.add_systems(Update, apply_diagnostics_setting);

        app.update();
        assert_eq!(
            pushed_diagnostics(&mut app),
            vec![true],
            "the startup value is pushed once"
        );
        app.update();
        assert!(
            pushed_diagnostics(&mut app).is_empty(),
            "an unchanged tick pushes nothing"
        );

        app.world_mut()
            .resource_mut::<ViewerSettings>()
            .set_account(SETTING_COLLECT_DIAGNOSTICS, SettingValue::Bool(false));
        app.update();
        assert_eq!(
            pushed_diagnostics(&mut app),
            vec![false],
            "turning it off is pushed"
        );

        // A settings write that does not touch this value marks the resource
        // changed but must not re-push.
        app.world_mut()
            .resource_mut::<ViewerSettings>()
            .set_account(SETTING_COLLECT_DIAGNOSTICS, SettingValue::Bool(false));
        app.update();
        assert!(
            pushed_diagnostics(&mut app).is_empty(),
            "re-writing the same value pushes nothing"
        );
        Ok(())
    }

    /// Drain the frame's `SetDiagnostics` pushes.
    fn pushed_diagnostics(app: &mut App) -> Vec<bool> {
        app.world_mut()
            .resource_mut::<Messages<SlCommand>>()
            .drain()
            .filter_map(|command| match command.0 {
                Command::SetDiagnostics(enabled) => Some(enabled),
                _other => None,
            })
            .collect()
    }

    /// A toast's timer runs only when it is on screen, unhovered, and of a kind
    /// that expires at all — the three-way pause the queue depends on.
    #[test]
    fn only_a_shown_unhovered_fading_toast_ages() {
        let tip = NotificationKind::Tip.lifetime_secs();
        assert!(should_age(false, false, tip), "shown and unhovered ages");
        assert!(!should_age(true, false, tip), "a queued toast is paused");
        assert!(!should_age(false, true, tip), "a hovered toast is paused");
        assert!(
            !should_age(false, false, NotificationKind::Alert.lifetime_secs()),
            "an alert never expires on its own"
        );
    }

    /// The visible/queued split is exactly `MAX_VISIBLE_TOASTS` wide, and a
    /// shorter stack is all visible with nothing queued.
    #[test]
    fn the_stack_splits_at_the_visible_cap() {
        let stack: Vec<u8> = (0..5).collect();
        let (visible, queued) = visible_split(&stack);
        assert_eq!(visible.len(), MAX_VISIBLE_TOASTS);
        assert_eq!(queued.len(), 5_usize.saturating_sub(MAX_VISIBLE_TOASTS));
        let short: Vec<u8> = Vec::new();
        let empty: &[u8] = &short;
        assert_eq!(visible_split(&short), (empty, empty));
    }

    /// Waiting raises a queued toast one priority step per `QUEUE_AGING_SECS`,
    /// and stops at the top — so the bound is four steps, not unbounded.
    #[test]
    fn a_wait_raises_a_toast_one_priority_step_at_a_time() {
        let low = NotificationPriority::Low;
        assert_eq!(aged_rank(low, 0.0), priority_rank(low), "a fresh toast");
        assert_eq!(
            aged_rank(low, QUEUE_AGING_SECS),
            priority_rank(NotificationPriority::Normal)
        );
        assert_eq!(
            aged_rank(low, QUEUE_AGING_SECS * 2.0),
            priority_rank(NotificationPriority::High)
        );
        assert_eq!(
            aged_rank(low, QUEUE_AGING_SECS * 3.0),
            TOP_PRIORITY_RANK,
            "three steps take Low to the top"
        );
        assert_eq!(
            aged_rank(low, QUEUE_AGING_SECS * 100.0),
            TOP_PRIORITY_RANK,
            "and it stops there"
        );
    }

    /// A `Toast` for the ordering and flood tests: the given priority and kind,
    /// otherwise fresh.
    fn probe_toast(priority: NotificationPriority, kind: NotificationKind) -> Toast {
        Toast {
            // The id only matters where a response is matched back, which the
            // ordering tests do not do; `raise_probe` overwrites it with one the
            // manager allocated.
            id: NotificationManager::default().allocate_id(),
            template: "SyntheticFlood",
            priority,
            default_button: None,
            age: 0.0,
            lifetime: kind.lifetime_secs(),
            opacity: 1.0,
            hovered: false,
            overflowed: false,
            queued: 0.0,
            resolved: false,
            input_field: None,
        }
    }

    /// Priority decides the order between fresh toasts, and a long enough wait
    /// overturns it — the ordering half of the anti-starvation guarantee, with
    /// the wait itself breaking the tie once both sort at the top rank.
    #[test]
    fn a_long_wait_outranks_a_fresh_higher_priority_toast() {
        let critical = probe_toast(NotificationPriority::Critical, NotificationKind::Notify);
        let mut tip = probe_toast(NotificationPriority::Unspecified, NotificationKind::Tip);
        assert_eq!(
            compare_toasts(&critical, &tip),
            Ordering::Less,
            "fresh, the critical toast sorts first"
        );
        tip.queued = QUEUE_AGING_SECS * 2.0;
        assert_eq!(
            compare_toasts(&critical, &tip),
            Ordering::Less,
            "a partial wait does not yet overturn the priority"
        );
        tip.queued = QUEUE_AGING_SECS * 4.0;
        assert_eq!(
            compare_toasts(&critical, &tip),
            Ordering::Greater,
            "a full wait puts the queued toast first"
        );
    }

    /// One simulated frame: advance the clock by `dt` seconds and run the
    /// schedule.
    fn step(app: &mut App, dt: f32) {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(core::time::Duration::from_secs_f32(dt));
        app.update();
    }

    /// An app running the stack systems (age, order, overflow, cap, resolve)
    /// over an empty channel, plus the channel resource. No i18n: the overflow
    /// control's label is a separate system.
    fn stack_app() -> (App, NotificationChannelRoot) {
        let mut app = App::new();
        app.add_message::<ResolveNotification>()
            .add_message::<NotificationResponse>()
            .add_message::<RestackToasts>()
            .init_resource::<NotificationManager>()
            .init_resource::<Time>()
            .add_systems(
                Update,
                (
                    age_and_fade_toasts,
                    order_channel_by_priority,
                    apply_toast_overflow,
                    cap_queued_toasts,
                    resolve_notifications,
                )
                    .chain(),
            );
        let channel = app.world_mut().spawn(Node::default()).id();
        let overflow = app
            .world_mut()
            .spawn((Node::default(), ChildOf(channel)))
            .id();
        let root = NotificationChannelRoot { channel, overflow };
        app.insert_resource(root);
        (app, root)
    }

    /// Raise one toast of `priority` / `kind` into the channel.
    fn raise_probe(
        app: &mut App,
        channel: &NotificationChannelRoot,
        priority: NotificationPriority,
        kind: NotificationKind,
    ) -> Entity {
        let id = app
            .world_mut()
            .resource_mut::<NotificationManager>()
            .allocate_id();
        let mut toast = probe_toast(priority, kind);
        toast.id = id;
        app.world_mut()
            .spawn((toast, Node::default(), ChildOf(channel.channel)))
            .id()
    }

    /// Whether `entity`'s toast is still alive and on screen.
    fn is_shown(app: &App, entity: Entity) -> bool {
        app.world()
            .get::<Toast>(entity)
            .is_some_and(|toast| !toast.overflowed)
    }

    /// How many live toasts the channel holds.
    fn live_toasts(app: &mut App) -> usize {
        app.world_mut()
            .query::<&Toast>()
            .iter(app.world())
            .filter(|toast| !toast.resolved)
            .count()
    }

    /// An adopted card is live with exactly the buttons it declared — a script
    /// dialog's own, not a catalogue form — until it is answered.
    #[test]
    fn a_live_card_reports_the_buttons_it_declared() -> Result<(), TestError> {
        use bevy::ecs::system::RunSystemOnce as _;
        use bevy::prelude::{Commands, Res, ResMut};

        let (mut app, _channel) = stack_app();
        let card = app.world_mut().spawn(Node::default()).id();
        let declared = vec![
            ToastButton::new("Red", "Red"),
            ToastButton::new("Ignore", "Ignore"),
        ];
        let spec_buttons = declared.clone();
        let id = app
            .world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      mut manager: ResMut<NotificationManager>,
                      channel: Res<NotificationChannelRoot>| {
                    adopt_toast(
                        &mut commands,
                        &mut manager,
                        &channel,
                        card,
                        ToastSpec {
                            kind: NotificationKind::Alert,
                            priority: NotificationPriority::Normal,
                            template: "ScriptDialog",
                            default_button: None,
                            history_body: "Pick a colour".to_owned(),
                            buttons: spec_buttons.clone(),
                        },
                    )
                },
            )
            .map_err(|error| error.to_string())?;
        assert_eq!(live_notifications(app.world_mut()), vec![(id, declared)]);
        app.world_mut()
            .write_message(ResolveNotification::dismissed(card));
        app.update();
        assert_eq!(live_notifications(app.world_mut()), Vec::new());
        Ok(())
    }

    /// **The invariant.** Under an unending stream of `Critical` arrivals — one
    /// every frame, each outranking it — a single low-priority toast is still
    /// shown, within the bound the aging sets, and not before its rank has been
    /// earned. Without the aging it waits for ever, which is the filed bug.
    #[test]
    fn a_flood_of_higher_priority_arrivals_cannot_queue_a_toast_for_ever() -> Result<(), TestError>
    {
        /// One simulated frame, in seconds.
        const DT: f32 = 0.25;
        /// Frames to run: 80 s at `DT`. Three aging steps (60 s) take `Low` to
        /// the top rank, where the wait tie-break puts it above every fresh
        /// arrival; the fourth step is slack. A **fixed frame count**, not a
        /// `while elapsed < QUEUE_AGING_SECS * 4.0` — raising that constant would
        /// then make this test run for ever rather than fail.
        const FRAMES: usize = 320;
        let (mut app, channel) = stack_app();
        let victim = raise_probe(
            &mut app,
            &channel,
            NotificationPriority::Low,
            NotificationKind::Tip,
        );
        step(&mut app, DT);
        let mut elapsed = DT;
        let mut shown_at = None;
        let mut peak = 0_usize;
        for _frame in 0..FRAMES {
            raise_probe(
                &mut app,
                &channel,
                NotificationPriority::Critical,
                NotificationKind::Notify,
            );
            step(&mut app, DT);
            elapsed += DT;
            peak = peak.max(live_toasts(&mut app));
            if shown_at.is_none() && is_shown(&app, victim) {
                shown_at = Some(elapsed);
            }
        }
        let shown_at = shown_at.ok_or("the queued toast was never shown")?;
        assert!(
            shown_at >= QUEUE_AGING_SECS * 3.0,
            "priority still wins in the short term; shown after {shown_at} s"
        );
        assert!(
            peak <= MAX_VISIBLE_TOASTS.saturating_add(MAX_QUEUED_TOASTS),
            "the channel stays bounded under the flood; peaked at {peak}"
        );
        Ok(())
    }

    /// A queue made of alerts — each waiting for an answer — is never thinned by
    /// the cap, however far past it the flood goes.
    #[test]
    fn the_queue_cap_never_discards_a_toast_awaiting_an_answer() {
        let (mut app, channel) = stack_app();
        let flood = MAX_VISIBLE_TOASTS
            .saturating_add(MAX_QUEUED_TOASTS)
            .saturating_add(8);
        for _index in 0..flood {
            raise_probe(
                &mut app,
                &channel,
                NotificationPriority::Normal,
                NotificationKind::Alert,
            );
        }
        step(&mut app, 0.25);
        step(&mut app, 0.25);
        assert_eq!(live_toasts(&mut app), flood, "every alert survives the cap");
    }

    /// The Do Not Disturb hold list is bounded, drops the **oldest** when full,
    /// and counts what it dropped so the drain can say so.
    #[test]
    fn the_do_not_disturb_hold_list_is_bounded() -> Result<(), TestError> {
        let mut queue = DoNotDisturbQueue::default();
        for index in 0..MAX_HELD_NOTIFICATIONS.saturating_add(5) {
            let mut request = ShowNotification::new("SyntheticFlood");
            request.context = Some(index.to_string());
            queue.hold(request);
        }
        assert_eq!(queue.held.len(), MAX_HELD_NOTIFICATIONS);
        assert_eq!(queue.dropped, 5);
        let oldest = queue.held.first().ok_or("a bounded queue still holds")?;
        assert_eq!(
            oldest.context.as_deref(),
            Some("5"),
            "the five oldest were the ones dropped"
        );
        Ok(())
    }

    /// A resolve built from an answer carries its name, an owned name is kept
    /// as given, and `answered` chooses only for `Some`.
    #[test]
    fn resolve_constructors_name_what_was_chosen() {
        use crate::notifications::GroupNoticeAnswer;
        let toast = Entity::PLACEHOLDER;
        let chose = ResolveNotification::chose(toast, GroupNoticeAnswer::Ok);
        assert_eq!(chose.button.as_deref(), Some("OK"));
        let named = ResolveNotification::named(toast, "Yes#2".to_owned());
        assert_eq!(named.button.as_deref(), Some("Yes#2"));
        let answered = ResolveNotification::answered(toast, Some(GroupNoticeAnswer::Ok));
        assert_eq!(answered.button.as_deref(), Some("OK"));
        let closed = ResolveNotification::answered::<GroupNoticeAnswer>(toast, None);
        assert_eq!(closed.button, None);
        assert_eq!(ResolveNotification::dismissed(toast).button, None);
    }

    /// An owned button name — a script dialog's own button — reaches the
    /// history and the response as given.
    #[test]
    fn an_owned_button_name_is_recorded() -> Result<(), TestError> {
        let (mut app, channel) = super::resolve_test_app();
        let id = app
            .world_mut()
            .resource_mut::<NotificationManager>()
            .allocate_id();
        let mut toast = probe_toast(NotificationPriority::Normal, NotificationKind::Alert);
        toast.id = id;
        toast.template = "ScriptDialog";
        let card = app
            .world_mut()
            .spawn((toast, Node::default(), ChildOf(channel.channel)))
            .id();
        app.world_mut()
            .resource_mut::<NotificationManager>()
            .push_history(crate::notifications::NotificationRecord {
                id,
                template: "ScriptDialog",
                kind: NotificationKind::Alert,
                body: "Pick one".to_owned(),
                response: None,
            });
        app.world_mut()
            .write_message(ResolveNotification::named(card, format!("Red#{}", 2)));
        app.update();
        assert_eq!(super::recorded_response(&app).as_deref(), Some("Red#2"));
        let messages = app.world().resource::<Messages<NotificationResponse>>();
        let response = messages.get_cursor().read(messages).next().cloned();
        assert_eq!(
            response.and_then(|response| response.button).as_deref(),
            Some("Red#2")
        );
        Ok(())
    }
}
