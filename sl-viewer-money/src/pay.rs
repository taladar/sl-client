//! **Paying**: the reference's two pay windows, **Pay Resident** (a resident
//! or a group, paid directly) and the object's **Pay** (a prim paid through its
//! scripts), and the flow in front of them.
//!
//! The flow is the reference's (`llfloaterpay.cpp`, `llviewermenu.cpp`
//! `handle_give_money_dialog`, `llavataractions.cpp` `pay`,
//! `llviewermessage.cpp` `give_money`):
//!
//! 1. A request to pay ([`OpenPay`]) asks RLV first (`@pay` for a resident,
//!    `@buy` for an object), then, while Do Not Disturb is on, warns that
//!    nothing offered for the payment will arrive (`DoNotDisturbModePay`):
//!    answering OK turns Do Not Disturb off, and either answer opens the
//!    window.
//! 2. A resident's window offers the four quick amounts (L$1, 5, 10, 20), an
//!    amount of the payer's own and an optional message. An object's window
//!    offers nothing until the object answers its `RequestPayPrice`: the
//!    amount field is hidden for `PAY_HIDE`, shown empty for `PAY_DEFAULT` and
//!    filled with any other price, and each quick button shows the amount the
//!    script gave it, or is hidden for none ([`layout_of`]). The window names
//!    the object's owner and the object, from the linkset root's properties.
//! 3. A payment above the confirmation threshold (Firestorm's
//!    `FSConfirmPayments` / `FSPaymentConfirmationThreshold`, on and L$200 by
//!    default) asks `PayConfirmation` first, unless the agent pays itself
//!    ([`needs_confirmation`]). The amount is remembered for the next window
//!    (FIRE-16812).
//! 4. A payment the balance does not cover opens Buy L$ instead
//!    ([`OpenBuyCurrency`], the reference's `can_afford_transaction`); any
//!    other goes out as a `MoneyTransferRequest`: a gift (`5001`) with the
//!    message to a resident or group, a payment to an object (`5008`) named
//!    after the object to the object's own region. Paying a blocked resident
//!    unblocks them (`LLMuteList::autoRemove`, `AutoUnmuteByMoney`).
//!
//! # Where we depart from the reference, on purpose
//!
//! - **One window of each kind.** The reference keys a pay window per payee;
//!   here a second request replaces what the window shows.
//! - **A balance not stated yet does not stop a payment.** The reference reads
//!   an unknown balance as L$0, so it opens Buy L$ for any payment made before
//!   the first balance reply; here the grid decides, as the buy flow does, and
//!   such a payment is confirmed above the threshold rather than never.
//!
//! Reference (Firestorm, read-only): `llfloaterpay.cpp`, `floater_pay.xml`,
//! `floater_pay_object.xml`, `llviewermenu.cpp` (`handle_give_money_dialog`,
//! `complete_give_money`, `enable_pay_object`, `enable_pay_avatar`),
//! `llavataractions.cpp` (`pay`, `handlePay`), `llviewermessage.cpp`
//! (`give_money`), `llstatusbar.cpp` (`can_afford_transaction`),
//! `llmutelist.cpp` (`autoRemove`).

use bevy::prelude::*;
use bevy::text::{EditableText, FontCx, LayoutCx};
use bevy::ui::InteractionDisabled;
use bevy::ui_widgets::Activate;
use sl_client_bevy::{
    AgentKey, Command, GroupKey, InventoryType, LindenAmount, MoneyPayee, MoneyTransactionType,
    OwnerKey, SlCommand, SlEvent, SlIdentity, SlSessionEvent,
};
use sl_settings::SettingValue;
use sl_viewer_intents::{OpenBuyCurrency, OpenPay, PayTarget, RequestUnblock};
use sl_viewer_inventory::inventory::item_icon;
use sl_viewer_kit::agent_balance::AgentBalance;
use sl_viewer_kit::grid_currency::GridCurrency;
use sl_viewer_notices::ui_name_link::{
    NameLink, NameLinkSpec, NameTarget, set_name_link, spawn_name_link,
};
use sl_viewer_notifications::{
    NotificationResponse, OkCancel, ShowNotification, TemplateRef, YesNo,
};
use sl_viewer_settings::ViewerSettings;
use sl_viewer_social::groups::GroupsModel;
use sl_viewer_social::mute::MuteModel;
use sl_viewer_social::presence::PresenceState;
use sl_viewer_ui_core::i18n::{Translated, Translator};
use sl_viewer_ui_core::skin::text_role;
use sl_viewer_ui_core::skin_palette::SkinPalette;
use sl_viewer_ui_core::ui::{UiPanelShown, UiRoot, UiScaffoldSystems, column, row};
use sl_viewer_ui_core::ui_element::ElementCx;
use sl_viewer_ui_core::ui_font::UiFont;
use sl_viewer_ui_core::ui_spawn::{self, ButtonKind, ButtonSpec, UiLabel};
use sl_viewer_ui_core::ui_text::set_editor_text;
use sl_viewer_ui_widgets::floater::{
    FloaterCaps, FloaterCommand, FloaterHandle, FloaterOp, FloaterSpec, spawn_floater,
};
use sl_viewer_ui_widgets::ui_text_input::{TextInputKind, TextInputSpec, spawn_text_input};
use sl_viewer_world_api::rlv_gate::RlvGate;
use sl_viewer_world_api::{AvatarState, ObjectState};

/// The Pay Resident window's stable id (`floater_pay.xml`).
pub const PAY_RESIDENT_FLOATER_ID: &str = "pay-resident";

/// The object's Pay window's stable id (`floater_pay_object.xml`).
pub const PAY_OBJECT_FLOATER_ID: &str = "pay-object";

/// Whether a payment above [`SETTING_CONFIRMATION_THRESHOLD`] is confirmed
/// first (Firestorm's, on by default).
pub const SETTING_CONFIRM_PAYMENTS: &str = "FSConfirmPayments";

/// The amount above which a payment is confirmed (Firestorm's, L$200).
pub const SETTING_CONFIRMATION_THRESHOLD: &str = "FSPaymentConfirmationThreshold";

/// The reference's default confirmation threshold, in L$.
const DEFAULT_CONFIRMATION_THRESHOLD: i32 = 200;

/// The settings section the payment settings are kept under.
const MONEY_SECTION: &[&str] = &["money"];

/// The warning a payment raises while Do Not Disturb is on.
const DO_NOT_DISTURB_MODE_PAY: TemplateRef<YesNo> = TemplateRef::new("DoNotDisturbModePay");

/// The confirmation a payment above the threshold asks.
const PAY_CONFIRMATION: TemplateRef<OkCancel> = TemplateRef::new("PayConfirmation");

/// What paying an object no longer in view says.
const PAY_OBJECT_FAILED: &str = "PayObjectFailed";

/// What paying a blocked resident says once it unblocked them.
const AUTO_UNMUTE_BY_MONEY: &str = "AutoUnmuteByMoney";

/// The reference's `PAY_PRICE_HIDE`: no amount field.
pub const PAY_PRICE_HIDE: i32 = -1;

/// The reference's `PAY_PRICE_DEFAULT`: an empty amount field.
pub const PAY_PRICE_DEFAULT: i32 = -2;

/// The reference's `MAX_PAY_BUTTONS`.
pub const MAX_PAY_BUTTONS: usize = 4;

/// The quick amounts a resident is offered (`PAY_BUTTON_DEFAULT_0` … `_3`).
pub const DEFAULT_PAY_BUTTONS: [u64; MAX_PAY_BUTTONS] = [1, 5, 10, 20];

/// The windows' text size, in logical pixels.
const FONT_SIZE: f32 = 13.0;

/// The longest amount the field takes (`max_length_bytes="9"`).
const AMOUNT_MAX_CHARACTERS: usize = 9;

/// The longest payment message the field takes (`max_length_bytes="127"`).
const MESSAGE_MAX_CHARACTERS: usize = 127;

// ---------------------------------------------------------------------------
// The rules, pure
// ---------------------------------------------------------------------------

/// What a pay window offers: whether there is an amount field and what it
/// starts with, and each quick button's amount.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PayLayout {
    /// Whether the amount field and its Pay button are shown.
    pub amount_shown: bool,
    /// The amount the field is filled with (an object's set price).
    pub prefill: Option<u64>,
    /// Each quick button's amount, or `None` where the button is hidden.
    pub buttons: [Option<u64>; MAX_PAY_BUTTONS],
}

impl PayLayout {
    /// A resident's window: the four default amounts and the amount field
    /// (`payDirectly`).
    #[must_use]
    pub const fn resident() -> Self {
        let [first, second, third, fourth] = DEFAULT_PAY_BUTTONS;
        Self {
            amount_shown: true,
            prefill: None,
            buttons: [Some(first), Some(second), Some(third), Some(fourth)],
        }
    }

    /// An object's window before it answers: nothing to pay with
    /// (`postBuild` hides every control).
    #[must_use]
    pub const fn waiting() -> Self {
        Self {
            amount_shown: false,
            prefill: None,
            buttons: [None; MAX_PAY_BUTTONS],
        }
    }

    /// The amount quick button `index` pays, if it is shown.
    #[must_use]
    pub fn button(&self, index: usize) -> Option<u64> {
        self.buttons.get(index).copied().flatten()
    }
}

/// An object's window as its `PayPriceReply` lays it out
/// (`LLFloaterPay::processPayPriceReply`): no amount field for `PAY_HIDE`, an
/// empty one for `PAY_DEFAULT`, one filled with the price otherwise; a quick
/// button for each amount above zero among the first four, none for the rest.
#[must_use]
pub fn layout_of(default_price: i32, buttons: &[i32]) -> PayLayout {
    let mut layout = PayLayout::waiting();
    match default_price {
        PAY_PRICE_HIDE => {}
        PAY_PRICE_DEFAULT => layout.amount_shown = true,
        price => {
            layout.amount_shown = true;
            layout.prefill = Some(u64::from(price.unsigned_abs()));
        }
    }
    for (slot, amount) in layout.buttons.iter_mut().zip(buttons) {
        *slot = u64::try_from(*amount).ok().filter(|amount| *amount > 0);
    }
    layout
}

/// The amount typed into the field, if it is one above zero (`onKeystroke`
/// enables Pay only then).
#[must_use]
pub fn entered_amount(text: &str) -> Option<u64> {
    text.trim().parse::<u64>().ok().filter(|amount| *amount > 0)
}

/// Whether paying `amount` asks `PayConfirmation` first (`LLFloaterPay::onGive`,
/// FIRE-16092 and FIRE-24208): confirmations on, the amount above the
/// threshold, a balance that covers it (one not stated yet is taken to: the
/// payment goes out and the grid decides), and a payee other than the agent.
#[must_use]
pub fn needs_confirmation(
    amount: u64,
    confirm: bool,
    threshold: i32,
    balance: Option<i64>,
    to_self: bool,
) -> bool {
    let above = u64::try_from(threshold).map_or(true, |threshold| amount > threshold);
    let covered = balance.is_none_or(|balance| u64::try_from(balance).is_ok_and(|b| b >= amount));
    confirm && above && covered && !to_self
}

/// Whether the balance covers `amount` (`can_afford_transaction`); a balance
/// not stated yet leaves it to the grid.
#[must_use]
pub fn can_afford(amount: u64, balance: Option<i64>) -> bool {
    balance.is_none_or(|balance| u64::try_from(balance).is_ok_and(|balance| balance >= amount))
}

/// The label of a quick button paying `amount`, in `symbol` (`L$5`).
#[must_use]
pub fn amount_label(symbol: &str, amount: u64) -> String {
    format!("{symbol}{amount}")
}

/// The transfer a payment of `amount` to `target` is (`give_money`'s
/// callback arguments): the payee, its kind, the transaction type and the
/// description.
#[must_use]
pub fn transfer_for(
    target: &PayTarget,
    amount: u64,
    message: &str,
    object_name: Option<&str>,
) -> Command {
    let (dest, payee, kind, description) = match *target {
        PayTarget::Resident(agent) => (
            agent.uuid(),
            MoneyPayee::Agent,
            MoneyTransactionType::Gift,
            message.to_owned(),
        ),
        PayTarget::Group(group) => (
            group.uuid(),
            MoneyPayee::Group,
            MoneyTransactionType::Gift,
            message.to_owned(),
        ),
        PayTarget::Object { full, .. } => (
            full.uuid(),
            MoneyPayee::Object,
            MoneyTransactionType::PayObject,
            object_name.unwrap_or_default().to_owned(),
        ),
    };
    Command::SendMoneyTransfer {
        dest,
        payee,
        amount: LindenAmount(amount),
        kind,
        description,
    }
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

/// Which window a payment is shown in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PayKind {
    /// Pay Resident (a resident or a group).
    Direct,
    /// An object's Pay.
    Object,
}

impl PayKind {
    /// The window `target` is paid in.
    const fn of(target: &PayTarget) -> Self {
        match target {
            PayTarget::Resident(_) | PayTarget::Group(_) => Self::Direct,
            PayTarget::Object { .. } => Self::Object,
        }
    }
}

/// The payment a window shows.
#[derive(Debug, Clone)]
struct Payment {
    /// Who or what is paid.
    target: PayTarget,
    /// What the window offers.
    layout: PayLayout,
    /// The object's root name, once its properties arrived.
    object_name: Option<String>,
    /// The object's owner, once its properties arrived.
    object_owner: Option<OwnerKey>,
}

/// The pay flow's state.
#[derive(Resource, Debug, Default)]
pub struct PayFlow {
    /// The payment waiting for the Do Not Disturb warning's answer.
    awaiting_dnd: Option<PayTarget>,
    /// The payment a window shows.
    shown: Option<Payment>,
    /// The amount waiting for `PayConfirmation`'s answer.
    confirming: Option<u64>,
    /// The amount last paid, which the next window starts with (FIRE-16812).
    last_amount: Option<u64>,
    /// A prefill the amount field still has to take.
    fill: Option<String>,
}

/// What a window's button asks.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
enum PayPress {
    /// A quick button, by its slot.
    Quick(usize),
    /// Pay the amount typed.
    Pay,
    /// Cancel.
    Cancel,
}

/// One window's controls, updated in place.
#[derive(Debug, Clone, Copy)]
struct PayWidgets {
    /// The window's chrome.
    handle: FloaterHandle,
    /// The payee's name.
    payee: Entity,
    /// The object's name (the object's window only).
    object_name: Option<Entity>,
    /// The quick buttons and their labels.
    quick: [(Entity, Entity); MAX_PAY_BUTTONS],
    /// The "Or, choose amount:" row.
    amount_row: Entity,
    /// The amount field.
    amount_field: Entity,
    /// The payment message field (Pay Resident only).
    message_field: Option<Entity>,
    /// Pay.
    pay_button: Entity,
}

/// Both windows' controls.
#[derive(Resource, Debug, Clone, Copy)]
struct PayWindows {
    /// Pay Resident.
    direct: PayWidgets,
    /// The object's Pay.
    object: PayWidgets,
}

impl PayWindows {
    /// The controls of `kind`'s window.
    const fn of(&self, kind: PayKind) -> &PayWidgets {
        match kind {
            PayKind::Direct => &self.direct,
            PayKind::Object => &self.object,
        }
    }
}

// ---------------------------------------------------------------------------
// Plugin
// ---------------------------------------------------------------------------

/// Registers the pay flow, its two windows and their buttons.
#[derive(Debug, Clone, Copy, Default)]
pub struct PayPlugin;

impl Plugin for PayPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PayFlow>()
            .init_resource::<AgentBalance>()
            .init_resource::<PresenceState>()
            .add_message::<OpenPay>()
            .add_message::<OpenBuyCurrency>()
            .add_message::<PayPress>()
            .add_message::<ShowNotification>()
            .add_message::<NotificationResponse>()
            .add_message::<RequestUnblock>()
            .add_message::<FloaterCommand>()
            .add_systems(
                Startup,
                spawn_pay_windows.after(UiScaffoldSystems::SpawnRoot),
            )
            .add_systems(
                Update,
                (
                    open_pay_requests,
                    answer_do_not_disturb,
                    ingest_pay_replies,
                    close_hidden_payment,
                    fill_amount_field,
                    draw_pay_window,
                    handle_pay_presses,
                    answer_pay_confirmation,
                )
                    .chain(),
            );
    }
}

/// Register the payment confirmation settings.
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        MONEY_SECTION,
        SETTING_CONFIRM_PAYMENTS,
        SettingValue::Bool(true),
        "setting-desc-FSConfirmPayments",
    );
    settings.register_in(
        MONEY_SECTION,
        SETTING_CONFIRMATION_THRESHOLD,
        SettingValue::I32(DEFAULT_CONFIRMATION_THRESHOLD),
        "setting-desc-FSPaymentConfirmationThreshold",
    );
}

// ---------------------------------------------------------------------------
// The flow
// ---------------------------------------------------------------------------

/// What opening a window reads and writes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct PayOpen<'w, 's> {
    /// The windows' controls.
    windows: Option<Res<'w, PayWindows>>,
    /// The windows' open state.
    panels: Query<'w, 's, &'static mut UiPanelShown>,
    /// The wire.
    commands: MessageWriter<'w, SlCommand>,
    /// Raises the window.
    floaters: MessageWriter<'w, FloaterCommand>,
}

impl PayOpen<'_, '_> {
    /// Show `target`'s window: lay it out, ask what it still needs to know and
    /// open it (closing the other kind's).
    fn show(&mut self, flow: &mut PayFlow, target: PayTarget) {
        let layout = match target {
            PayTarget::Resident(_) | PayTarget::Group(_) => PayLayout::resident(),
            PayTarget::Object { full, root } => {
                // The pay buttons are the prim's; its name and owner the
                // root's, as the reference's selection root node gives them.
                self.commands
                    .write(SlCommand(Command::RequestPayPrice { object_id: full }));
                self.commands
                    .write(SlCommand(Command::RequestObjectPropertiesFamily {
                        request_flags: 0,
                        object_id: root,
                    }));
                PayLayout::waiting()
            }
        };
        flow.shown = Some(Payment {
            target,
            layout,
            object_name: None,
            object_owner: None,
        });
        flow.confirming = None;
        flow.fill = Some(
            flow.last_amount
                .map(|amount| amount.to_string())
                .unwrap_or_default(),
        );
        let Some(windows) = self.windows.as_deref() else {
            return;
        };
        let kind = PayKind::of(&target);
        let (show, hide) = match kind {
            PayKind::Direct => (windows.direct.handle.root, windows.object.handle.root),
            PayKind::Object => (windows.object.handle.root, windows.direct.handle.root),
        };
        set_shown(&mut self.panels, hide, false);
        set_shown(&mut self.panels, show, true);
        self.floaters.write(FloaterCommand {
            floater: show,
            op: FloaterOp::BringToFront,
        });
    }
}

/// Show or hide a window, touching its state only when it changes.
pub(crate) fn set_shown(panels: &mut Query<&mut UiPanelShown>, floater: Entity, shown: bool) {
    if let Ok(mut panel) = panels.get_mut(floater)
        && panel.0 != shown
    {
        panel.0 = shown;
    }
}

/// Whether RLV lets `target` be paid: `@pay` for a resident (the reference's
/// `canPayAvatar`), `@buy` for an object (`canPayObject`). A group is paid as
/// the reference pays one, unasked.
fn rlv_allows(rlv: &RlvGate, target: &PayTarget) -> bool {
    match target {
        PayTarget::Resident(_) => rlv.allows(|rlv| rlv.can_pay_avatar()),
        PayTarget::Group(_) => true,
        PayTarget::Object { .. } => rlv.allows(|rlv| rlv.can_pay_object()),
    }
}

/// Take each request to pay: refuse what RLV forbids, warn while Do Not
/// Disturb is on, open the window otherwise.
fn open_pay_requests(
    mut requests: MessageReader<OpenPay>,
    mut flow: ResMut<PayFlow>,
    presence: Res<PresenceState>,
    rlv: RlvGate,
    mut notices: MessageWriter<ShowNotification>,
    mut open: PayOpen,
) {
    for request in requests.read() {
        if !rlv_allows(&rlv, &request.target) {
            info!("pay: RLV forbids paying {:?}", request.target);
            continue;
        }
        if presence.is_do_not_disturb() {
            flow.awaiting_dnd = Some(request.target);
            notices.write(ShowNotification::new(DO_NOT_DISTURB_MODE_PAY.name()));
            continue;
        }
        open.show(&mut flow, request.target);
    }
}

/// The Do Not Disturb warning's answer: OK turns it off; either answer opens
/// the window (`complete_give_money`, `handlePay`).
fn answer_do_not_disturb(
    mut responses: MessageReader<NotificationResponse>,
    mut flow: ResMut<PayFlow>,
    mut presence: ResMut<PresenceState>,
    mut open: PayOpen,
) {
    for response in responses.read() {
        if !response.is_for(DO_NOT_DISTURB_MODE_PAY) {
            continue;
        }
        let Some(target) = flow.awaiting_dnd.take() else {
            continue;
        };
        if response.answer(DO_NOT_DISTURB_MODE_PAY) == Some(YesNo::Yes) {
            presence.set_do_not_disturb(false);
        }
        open.show(&mut flow, target);
    }
}

/// Fold the object's answers into its window: the pay layout, and the root's
/// name and owner.
fn ingest_pay_replies(mut events: MessageReader<SlEvent>, mut flow: ResMut<PayFlow>) {
    for event in events.read() {
        let Some(payment) = flow.shown.as_mut() else {
            continue;
        };
        let PayTarget::Object { full, root } = payment.target else {
            continue;
        };
        match &event.0 {
            SlSessionEvent::PayPriceReply {
                object_id,
                default_pay_price,
                pay_buttons,
            } if *object_id == full => {
                payment.layout = layout_of(*default_pay_price, pay_buttons);
                if let Some(prefill) = payment.layout.prefill {
                    flow.fill = Some(prefill.to_string());
                }
            }
            SlSessionEvent::ObjectPropertiesFamily { properties }
                if properties.object_id == root =>
            {
                payment.object_name = Some(properties.name.clone());
                payment.object_owner = Some(properties.owner);
            }
            _ => {}
        }
    }
}

/// Forget a payment whose window was closed by its own close button.
fn close_hidden_payment(
    mut flow: ResMut<PayFlow>,
    windows: Option<Res<PayWindows>>,
    panels: Query<&UiPanelShown>,
) {
    let (Some(windows), Some(payment)) = (windows, flow.shown.as_ref()) else {
        return;
    };
    let root = windows.of(PayKind::of(&payment.target)).handle.root;
    if panels.get(root).is_ok_and(|shown| !shown.0) {
        flow.shown = None;
        flow.confirming = None;
    }
}

/// Put a prefill into the shown window's amount field.
fn fill_amount_field(
    mut flow: ResMut<PayFlow>,
    windows: Option<Res<PayWindows>>,
    mut fields: Query<&mut EditableText>,
    mut font_cx: ResMut<FontCx>,
    mut layout_cx: ResMut<LayoutCx>,
) {
    let (Some(windows), Some(kind)) = (
        windows,
        flow.shown
            .as_ref()
            .map(|payment| PayKind::of(&payment.target)),
    ) else {
        return;
    };
    let Some(text) = flow.fill.take() else {
        return;
    };
    let widgets = windows.of(kind);
    if let Ok(mut field) = fields.get_mut(widgets.amount_field)
        && field.value().to_string() != text
    {
        set_editor_text(&mut field, &text, &mut font_cx, &mut layout_cx);
    }
    // A fresh window starts with an empty message.
    if let Some(message) = widgets.message_field
        && let Ok(mut field) = fields.get_mut(message)
        && !field.value().to_string().is_empty()
    {
        set_editor_text(&mut field, "", &mut font_cx, &mut layout_cx);
    }
}

/// What drawing a window reads, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct PayViewInputs<'w> {
    /// The strings.
    translator: Translator<'w>,
    /// The grid's money symbol.
    currency: Option<Res<'w, GridCurrency>>,
    /// Avatar names.
    avatars: Option<Res<'w, AvatarState>>,
    /// Group names.
    groups: Option<Res<'w, GroupsModel>>,
}

impl PayViewInputs<'_> {
    /// The money symbol.
    fn symbol(&self) -> String {
        self.currency.as_ref().map_or_else(
            || sl_viewer_kit::grid_currency::LINDEN_SYMBOL.to_owned(),
            |currency| currency.symbol().to_owned(),
        )
    }

    /// The name shown for `owner`, or `None` while it is not known.
    fn owner_name(&self, owner: OwnerKey) -> Option<String> {
        match owner {
            OwnerKey::Agent(agent) => self.agent_name(agent),
            OwnerKey::Group(group) => self.group_name(group),
        }
    }

    /// A resident's shown name, if it is known.
    fn agent_name(&self, agent: AgentKey) -> Option<String> {
        self.avatars
            .as_ref()
            .and_then(|avatars| avatars.shown_name_of(agent))
            .map(str::to_owned)
    }

    /// A group's name, if it is known.
    fn group_name(&self, group: GroupKey) -> Option<String> {
        self.groups
            .as_ref()
            .and_then(|groups| groups.group_name(group))
            .map(str::to_owned)
    }

    /// Who `payment` pays, by name, or the "loading" text.
    fn payee(&self, payment: &Payment) -> String {
        let name = match payment.target {
            PayTarget::Resident(agent) => self.agent_name(agent),
            PayTarget::Group(group) => self.group_name(group),
            PayTarget::Object { .. } => payment
                .object_owner
                .and_then(|owner| self.owner_name(owner)),
        };
        name.unwrap_or_else(|| self.translator.get("pay-name-loading"))
    }

    /// Whom the payee link names: the resident or group paid, or an object's
    /// owner once its properties arrived.
    const fn payee_target(payment: &Payment) -> NameTarget<OwnerKey> {
        match payment.target {
            PayTarget::Resident(agent) => NameTarget::Set(OwnerKey::Agent(agent)),
            PayTarget::Group(group) => NameTarget::Set(OwnerKey::Group(group)),
            PayTarget::Object { .. } => match payment.object_owner {
                Some(owner) => NameTarget::Set(owner),
                None => NameTarget::Loading,
            },
        }
    }

    /// The window's title key: Pay Group for a group's money, Pay Resident
    /// otherwise (`finishPayUI`).
    const fn title_key(payment: &Payment) -> &'static str {
        let to_group = match payment.target {
            PayTarget::Group(_) => true,
            PayTarget::Resident(_) => false,
            PayTarget::Object { .. } => {
                matches!(payment.object_owner, Some(OwnerKey::Group(_)))
            }
        };
        if to_group {
            "pay-title-group"
        } else {
            "pay-title-resident"
        }
    }
}

/// What a window's controls are set from, so they are touched only when it
/// changes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PayView {
    /// The title.
    title: String,
    /// The object's name.
    object_name: String,
    /// Each quick button's label, or `None` where it is hidden.
    quick: [Option<String>; MAX_PAY_BUTTONS],
    /// Whether the amount row is shown.
    amount_shown: bool,
    /// Whether Pay may be pressed.
    can_pay: bool,
    /// Whether the message may be written (RLV's `@sendim`, FIRE-21803).
    message_enabled: bool,
}

/// Keep the shown window's controls in step with its payment.
#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system: each parameter is one query or resource the draw reads"
)]
fn draw_pay_window(
    mut commands: Commands,
    flow: Res<PayFlow>,
    windows: Option<Res<PayWindows>>,
    inputs: PayViewInputs,
    rlv: RlvGate,
    fields: Query<&EditableText>,
    mut texts: Query<&mut Text>,
    mut nodes: Query<&mut Node>,
    mut links: Query<&mut NameLink>,
    mut drawn: Local<Option<PayView>>,
) {
    let (Some(windows), Some(payment)) = (windows, flow.shown.as_ref()) else {
        *drawn = None;
        return;
    };
    let widgets = windows.of(PayKind::of(&payment.target));
    let symbol = inputs.symbol();
    let typed = fields
        .get(widgets.amount_field)
        .ok()
        .and_then(|field| entered_amount(&field.value().to_string()));
    let message_enabled = match payment.target {
        PayTarget::Resident(agent) => rlv.allows(|rlv| rlv.can_send_im(agent.uuid())),
        PayTarget::Group(group) => rlv.allows(|rlv| rlv.can_send_im(group.uuid())),
        PayTarget::Object { .. } => false,
    };
    let view = PayView {
        title: inputs.translator.get(PayViewInputs::title_key(payment)),
        object_name: payment.object_name.clone().unwrap_or_default(),
        quick: core::array::from_fn(|index| {
            payment
                .layout
                .button(index)
                .map(|amount| amount_label(&symbol, amount))
        }),
        amount_shown: payment.layout.amount_shown,
        can_pay: payment.layout.amount_shown && typed.is_some(),
        message_enabled,
    };
    // The link changes its binding only when it differs, so this is cheap.
    set_name_link(
        &mut links,
        Some(widgets.payee),
        PayViewInputs::payee_target(payment),
    );
    if drawn.as_ref() == Some(&view) {
        return;
    }
    set_text(&mut texts, widgets.handle.title_text, &view.title);
    if let Some(name) = widgets.object_name {
        set_text(&mut texts, name, &view.object_name);
    }
    for ((button, label), shown) in widgets.quick.iter().zip(&view.quick) {
        set_display(&mut nodes, *button, shown.is_some());
        if let Some(text) = shown {
            set_text(&mut texts, *label, text);
        }
    }
    set_display(&mut nodes, widgets.amount_row, view.amount_shown);
    set_display(&mut nodes, widgets.pay_button, view.amount_shown);
    set_enabled(&mut commands, widgets.pay_button, view.can_pay);
    if let Some(message) = widgets.message_field {
        set_enabled(&mut commands, message, view.message_enabled);
    }
    *drawn = Some(view);
}

/// Set a text node's text, touching it only when it changes.
pub(crate) fn set_text(texts: &mut Query<&mut Text>, entity: Entity, value: &str) {
    if let Ok(mut text) = texts.get_mut(entity)
        && text.0 != value
    {
        value.clone_into(&mut text.0);
    }
}

/// Show or hide a node in the layout.
pub(crate) fn set_display(nodes: &mut Query<&mut Node>, entity: Entity, shown: bool) {
    let display = if shown { Display::Flex } else { Display::None };
    if let Ok(mut node) = nodes.get_mut(entity)
        && node.display != display
    {
        node.display = display;
    }
}

/// Enable or grey a control.
pub(crate) fn set_enabled(commands: &mut Commands, entity: Entity, enabled: bool) {
    if enabled {
        commands.entity(entity).remove::<InteractionDisabled>();
    } else {
        commands.entity(entity).insert(InteractionDisabled);
    }
}

/// What a press reads and writes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct PayGive<'w, 's> {
    /// Who we are.
    identity: Res<'w, SlIdentity>,
    /// The balance the grid last stated.
    balance: Res<'w, AgentBalance>,
    /// The confirmation settings.
    settings: Option<Res<'w, ViewerSettings>>,
    /// The windows' controls.
    windows: Option<Res<'w, PayWindows>>,
    /// The fields.
    fields: Query<'w, 's, &'static EditableText>,
    /// The windows' open state.
    panels: Query<'w, 's, &'static mut UiPanelShown>,
    /// The objects in view, to tell a paid object is still there.
    objects: Option<Res<'w, ObjectState>>,
    /// The block list, to unblock a resident paid.
    mutes: Option<Res<'w, MuteModel>>,
    /// Names, for the confirmation and the unblock notice.
    names: PayViewInputs<'w>,
    /// The wire.
    commands: MessageWriter<'w, SlCommand>,
    /// The confirmation and the refusals.
    notices: MessageWriter<'w, ShowNotification>,
    /// Buy L$, for a payment the balance does not cover.
    buy_currency: MessageWriter<'w, OpenBuyCurrency>,
    /// The unblock of a resident paid.
    unblocks: MessageWriter<'w, RequestUnblock>,
}

impl PayGive<'_, '_> {
    /// The text in a field, or nothing.
    fn field_text(&self, field: Option<Entity>) -> String {
        field
            .and_then(|field| self.fields.get(field).ok())
            .map(|field| field.value().to_string())
            .unwrap_or_default()
    }

    /// Close the shown window.
    fn close(&mut self, flow: &mut PayFlow) {
        if let (Some(windows), Some(payment)) = (self.windows.as_deref(), flow.shown.take()) {
            let root = windows.of(PayKind::of(&payment.target)).handle.root;
            set_shown(&mut self.panels, root, false);
        }
        flow.confirming = None;
    }

    /// Whether the agent pays itself (FIRE-24208 skips the confirmation).
    fn pays_self(&self, payment: &Payment) -> bool {
        let Some(me) = self.identity.agent_id else {
            return false;
        };
        match payment.target {
            PayTarget::Resident(agent) => agent == me,
            PayTarget::Group(_) => false,
            PayTarget::Object { .. } => payment.object_owner == Some(OwnerKey::Agent(me)),
        }
    }

    /// The setting the confirmation reads, with the reference's defaults.
    fn confirmation(&self) -> (bool, i32) {
        self.settings
            .as_ref()
            .map_or((true, DEFAULT_CONFIRMATION_THRESHOLD), |settings| {
                let store = settings.store();
                (
                    store.get_bool(SETTING_CONFIRM_PAYMENTS).unwrap_or(true),
                    store
                        .get_i32(SETTING_CONFIRMATION_THRESHOLD)
                        .unwrap_or(DEFAULT_CONFIRMATION_THRESHOLD),
                )
            })
    }

    /// A press of a quick button or Pay for `amount`: confirm first when it
    /// asks for that, pay otherwise (`onGive`).
    fn offer(&mut self, flow: &mut PayFlow, amount: u64) {
        let Some(payment) = flow.shown.as_ref() else {
            return;
        };
        if let PayTarget::Object { full, .. } = payment.target
            && self
                .objects
                .as_ref()
                .is_some_and(|objects| objects.scoped_by_full_id(full.uuid()).is_empty())
        {
            self.notices.write(ShowNotification::new(PAY_OBJECT_FAILED));
            self.close(flow);
            return;
        }
        let (confirm, threshold) = self.confirmation();
        if needs_confirmation(
            amount,
            confirm,
            threshold,
            self.balance.linden_dollars(),
            self.pays_self(payment),
        ) {
            let target = self.names.payee(payment);
            flow.confirming = Some(amount);
            self.notices.write(
                ShowNotification::new(PAY_CONFIRMATION.name())
                    .arg("AMOUNT", amount.to_string())
                    .arg("TARGET", target),
            );
            return;
        }
        self.give(flow, amount);
    }

    /// Pay `amount` and close the window (`give`, `give_money`).
    fn give(&mut self, flow: &mut PayFlow, amount: u64) {
        let Some(payment) = flow.shown.clone() else {
            return;
        };
        flow.last_amount = Some(amount);
        let widgets = self
            .windows
            .as_deref()
            .map(|windows| *windows.of(PayKind::of(&payment.target)));
        let message = self.field_text(widgets.and_then(|widgets| widgets.message_field));
        self.close(flow);
        if !can_afford(amount, self.balance.linden_dollars()) {
            self.buy_currency.write(OpenBuyCurrency::for_price(
                self.names.translator.get("pay-giving"),
                i64::try_from(amount).unwrap_or(i64::MAX),
            ));
            return;
        }
        self.commands.write(SlCommand(transfer_for(
            &payment.target,
            amount,
            &message,
            payment.object_name.as_deref(),
        )));
        // Paying a blocked resident unblocks them (`autoRemove`, `AR_MONEY`).
        if let PayTarget::Resident(agent) = payment.target
            && self
                .mutes
                .as_ref()
                .is_some_and(|mutes| mutes.is_muted(agent.uuid()))
        {
            let name = self.names.agent_name(agent).unwrap_or_default();
            self.unblocks
                .write(RequestUnblock::new(agent.uuid(), name.clone()));
            self.notices
                .write(ShowNotification::new(AUTO_UNMUTE_BY_MONEY).arg("NAME", name));
        }
    }
}

/// Act on the windows' buttons.
fn handle_pay_presses(
    mut presses: MessageReader<PayPress>,
    mut flow: ResMut<PayFlow>,
    mut give: PayGive,
) {
    for press in presses.read() {
        let Some(payment) = flow.shown.as_ref() else {
            continue;
        };
        let amount = match *press {
            PayPress::Cancel => {
                give.close(&mut flow);
                continue;
            }
            PayPress::Quick(index) => payment.layout.button(index),
            PayPress::Pay => {
                let field = give
                    .windows
                    .as_deref()
                    .map(|windows| windows.of(PayKind::of(&payment.target)).amount_field);
                payment
                    .layout
                    .amount_shown
                    .then(|| entered_amount(&give.field_text(field)))
                    .flatten()
            }
        };
        if let Some(amount) = amount {
            give.offer(&mut flow, amount);
        }
    }
}

/// `PayConfirmation`'s answer: Pay pays and closes; Cancel leaves the window
/// open (`payConfirmationCallback`).
fn answer_pay_confirmation(
    mut responses: MessageReader<NotificationResponse>,
    mut flow: ResMut<PayFlow>,
    mut give: PayGive,
) {
    for response in responses.read() {
        if !response.is_for(PAY_CONFIRMATION) {
            continue;
        }
        let Some(amount) = flow.confirming.take() else {
            continue;
        };
        if response.answer(PAY_CONFIRMATION) == Some(OkCancel::Ok) {
            give.give(&mut flow, amount);
        }
    }
}

// ---------------------------------------------------------------------------
// The windows
// ---------------------------------------------------------------------------

/// Pay Resident's [`FloaterSpec`] (`floater_pay.xml`: 250 × 240, not
/// minimizable).
#[must_use]
pub fn pay_resident_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: PAY_RESIDENT_FLOATER_ID,
        title: "Pay Resident".to_owned(),
        position: Vec2::new(400.0, 180.0),
        default_size: None,
        min_size: None,
        dock_host: None,
        caps: FloaterCaps {
            resizable: false,
            minimizable: false,
            closable: true,
            dockable: false,
        },
    }
}

/// The object's Pay [`FloaterSpec`] (`floater_pay_object.xml`: 250 × 225, not
/// minimizable).
#[must_use]
pub fn pay_object_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: PAY_OBJECT_FLOATER_ID,
        title: "Pay Resident".to_owned(),
        position: Vec2::new(420.0, 200.0),
        default_size: None,
        min_size: None,
        dock_host: None,
        caps: FloaterCaps {
            resizable: false,
            minimizable: false,
            closable: true,
            dockable: false,
        },
    }
}

/// Startup: both windows, chrome and controls; what they show is set as a
/// payment opens.
fn spawn_pay_windows(mut commands: Commands, root: Res<UiRoot>) {
    let direct = spawn_floater(&mut commands, root.0, pay_resident_floater_spec());
    let object = spawn_floater(&mut commands, root.0, pay_object_floater_spec());
    let direct = spawn_pay_content(&mut commands, direct, PayKind::Direct, FONT_SIZE, true);
    let object = spawn_pay_content(&mut commands, object, PayKind::Object, FONT_SIZE, true);
    commands.insert_resource(PayWindows { direct, object });
}

/// Spawn a line of text, translated from `key` when `translate` is set and
/// taken literally otherwise.
pub(crate) fn spawn_text(
    commands: &mut Commands,
    parent: Entity,
    text: &str,
    translate: bool,
    font_size: f32,
    name: &'static str,
) -> Entity {
    let mut line = commands.spawn((
        Text::new(if translate {
            String::new()
        } else {
            text.to_owned()
        }),
        UiFont::Sans.at(font_size),
        text_role(SkinPalette::FALLBACK.text_primary),
        Node {
            flex_shrink: 0.0,
            ..default()
        },
        Pickable::IGNORE,
        Name::new(name),
        ChildOf(parent),
    ));
    if translate {
        line.insert(Translated::new(text.to_owned()));
    }
    line.id()
}

/// Spawn a window button that writes `press`.
fn spawn_pay_button(
    commands: &mut Commands,
    parent: Entity,
    label: UiLabel,
    name: String,
    press: PayPress,
    tab_index: i32,
    font_size: f32,
) -> (Entity, Entity) {
    let spawned = ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(label, name)
            .kind(ButtonKind::Headless)
            .tab_index(tab_index)
            .label_color(SkinPalette::FALLBACK.text_primary)
            .font_size(font_size),
    );
    commands.entity(spawned.button).observe(
        move |_activate: On<Activate>, presses: Option<ResMut<Messages<PayPress>>>| {
            // Absent only in the gallery, whose specimen pays nobody.
            if let Some(mut presses) = presses {
                presses.write(press);
            } else {
                warn!("pay: no pay flow to take the press");
            }
        },
    );
    (spawned.button, spawned.label)
}

/// Spawn a window's controls into its content slot. Shared by the live
/// windows and their specimens; `translate` is false in a specimen, whose
/// labels are fixed sample text.
fn spawn_pay_content(
    commands: &mut Commands,
    handle: FloaterHandle,
    kind: PayKind,
    font_size: f32,
    translate: bool,
) -> PayWidgets {
    let content = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                padding: UiRect::all(Val::Px(8.0)),
                ..column(Val::Px(6.0))
            },
            Name::new("pay-content"),
            ChildOf(handle.content),
        ))
        .id();
    // The payee, as a link to their profile (the reference's SLURL).
    let payee = spawn_name_link(
        commands,
        content,
        NameLinkSpec::new("pay-name-loading", "pay-name-loading").with_font_size(font_size),
    );
    commands.entity(payee).insert(Name::new("pay-payee"));
    let object_name = (kind == PayKind::Object).then(|| {
        spawn_text(
            commands,
            content,
            "pay-via-object",
            translate,
            font_size,
            "pay-via-object",
        );
        let object_row = commands
            .spawn((
                Node {
                    align_items: AlignItems::Center,
                    ..row(Val::Px(6.0))
                },
                Name::new("pay-object-row"),
                ChildOf(content),
            ))
            .id();
        spawn_text(
            commands,
            object_row,
            item_icon(InventoryType::Object),
            false,
            font_size,
            "pay-object-icon",
        );
        spawn_text(
            commands,
            object_row,
            "",
            false,
            font_size,
            "pay-object-name",
        )
    });
    let grid = commands
        .spawn((
            Node {
                flex_wrap: FlexWrap::Wrap,
                width: Val::Px(font_size * 15.0),
                align_self: AlignSelf::Center,
                ..row(Val::Px(8.0))
            },
            Name::new("pay-quick-buttons"),
            ChildOf(content),
        ))
        .id();
    let quick: [(Entity, Entity); MAX_PAY_BUTTONS] = core::array::from_fn(|index| {
        let amount = DEFAULT_PAY_BUTTONS.get(index).copied().unwrap_or_default();
        let tab_index = i32::try_from(index).unwrap_or_default();
        spawn_pay_button(
            commands,
            grid,
            UiLabel::Literal(amount_label(
                sl_viewer_kit::grid_currency::LINDEN_SYMBOL,
                amount,
            )),
            format!("pay-quick:{index}"),
            PayPress::Quick(index),
            tab_index,
            font_size,
        )
    });
    let amount_row = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                ..row(Val::Px(6.0))
            },
            Name::new("pay-amount-row"),
            ChildOf(content),
        ))
        .id();
    spawn_text(
        commands,
        amount_row,
        "pay-amount-text",
        translate,
        font_size,
        "pay-amount-text",
    );
    let amount_field = spawn_text_input(
        commands,
        amount_row,
        &TextInputSpec {
            font_size,
            width_glyphs: 8.0,
            tab_index: 4,
            max_characters: Some(AMOUNT_MAX_CHARACTERS),
            name_key: Some("pay-amount-name"),
            ..TextInputSpec::new("pay-amount", TextInputKind::NonNegativeInteger)
        },
    );
    let message_field = (kind == PayKind::Direct).then(|| {
        spawn_text(
            commands,
            content,
            "pay-message-label",
            translate,
            font_size,
            "pay-message-label",
        );
        spawn_text_input(
            commands,
            content,
            &TextInputSpec {
                font_size,
                width_glyphs: 20.0,
                tab_index: 5,
                max_characters: Some(MESSAGE_MAX_CHARACTERS),
                name_key: Some("pay-message-name"),
                ..TextInputSpec::new("pay-message", TextInputKind::Line)
            },
        )
    });
    let buttons = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                justify_content: JustifyContent::FlexEnd,
                ..row(Val::Px(6.0))
            },
            Name::new("pay-buttons"),
            ChildOf(content),
        ))
        .id();
    let label = |key: &str, literal: &str| {
        if translate {
            UiLabel::key(key)
        } else {
            UiLabel::Literal(literal.to_owned())
        }
    };
    let (pay_button, _label) = spawn_pay_button(
        commands,
        buttons,
        label("pay-button-pay", "Pay"),
        "pay-button:pay".to_owned(),
        PayPress::Pay,
        6,
        font_size,
    );
    spawn_pay_button(
        commands,
        buttons,
        label("pay-button-cancel", "Cancel"),
        "pay-button:cancel".to_owned(),
        PayPress::Cancel,
        7,
        font_size,
    );
    PayWidgets {
        handle,
        payee,
        object_name,
        quick,
        amount_row,
        amount_field,
        message_field,
        pay_button,
    }
}

/// A specimen's chrome-less handle: the content slot is `parent` itself.
pub(crate) const fn specimen_handle(parent: Entity) -> FloaterHandle {
    FloaterHandle {
        root: parent,
        content: parent,
        title_text: parent,
    }
}

/// Pay Resident's specimen: a resident, the four default amounts, an amount
/// and a message.
pub fn spawn_pay_resident_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: ElementCx,
) -> Entity {
    // The payee link reads "(loading…)" here: the gallery binds nobody.
    spawn_pay_content(
        commands,
        specimen_handle(parent),
        PayKind::Direct,
        cx.font_size,
        false,
    );
    parent
}

/// The object's Pay specimen: a tip jar whose script offers three of the four
/// quick amounts and hides the amount field.
pub fn spawn_pay_object_specimen(commands: &mut Commands, parent: Entity, cx: ElementCx) -> Entity {
    let widgets = spawn_pay_content(
        commands,
        specimen_handle(parent),
        PayKind::Object,
        cx.font_size,
        false,
    );
    if let Some(name) = widgets.object_name {
        commands.entity(name).insert(Text::new(cx.text("Tip jar")));
    }
    if let Some((button, _label)) = widgets.quick.last() {
        commands.entity(*button).insert(Node {
            display: Display::None,
            ..default()
        });
    }
    commands.entity(widgets.amount_row).insert(Node {
        display: Display::None,
        ..default()
    });
    commands.entity(widgets.pay_button).insert(Node {
        display: Display::None,
        ..default()
    });
    parent
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{ObjectKey, Uuid};

    /// A transfer's fields, for comparing (`Command` has no `PartialEq`).
    type Transfer = (Uuid, MoneyPayee, LindenAmount, MoneyTransactionType, String);

    /// The fields of a `SendMoneyTransfer`, or `None` for any other command.
    fn transfer_fields(command: Command) -> Option<Transfer> {
        match command {
            Command::SendMoneyTransfer {
                dest,
                payee,
                amount,
                kind,
                description,
            } => Some((dest, payee, amount, kind, description)),
            _ => None,
        }
    }

    /// `processPayPriceReply`: `PAY_HIDE` hides the field, `PAY_DEFAULT`
    /// shows it empty, any other price fills it; a button shows only an amount
    /// above zero, and only the first four count.
    #[test]
    fn a_pay_price_reply_lays_the_window_out() {
        assert_eq!(
            layout_of(PAY_PRICE_HIDE, &[1, 5, 10, 20]),
            PayLayout {
                amount_shown: false,
                prefill: None,
                buttons: [Some(1), Some(5), Some(10), Some(20)],
            }
        );
        assert_eq!(
            layout_of(PAY_PRICE_DEFAULT, &[-2, -2, -2, -2]),
            PayLayout {
                amount_shown: true,
                prefill: None,
                buttons: [None; MAX_PAY_BUTTONS],
            },
            "OpenSim's untouched layout offers the field and no button"
        );
        assert_eq!(
            layout_of(7, &[3, 5, -1, 20, 99]),
            PayLayout {
                amount_shown: true,
                prefill: Some(7),
                buttons: [Some(3), Some(5), None, Some(20)],
            }
        );
        assert_eq!(
            layout_of(-5, &[0]),
            PayLayout {
                amount_shown: true,
                prefill: Some(5),
                buttons: [None; MAX_PAY_BUTTONS],
            },
            "a price below the two markers is taken by its size, as `llabs` does"
        );
    }

    /// A resident is offered the four defaults and the field; an object
    /// nothing until it answers.
    #[test]
    fn a_window_opens_on_the_references_layout() {
        assert_eq!(
            PayLayout::resident().buttons,
            [Some(1), Some(5), Some(10), Some(20)]
        );
        assert!(PayLayout::resident().amount_shown);
        assert_eq!(PayLayout::waiting(), layout_of(PAY_PRICE_HIDE, &[]));
    }

    /// Pay lights only for an amount above zero.
    #[test]
    fn only_an_amount_above_zero_is_paid() {
        assert_eq!(entered_amount(" 25 "), Some(25));
        assert_eq!(entered_amount("0"), None);
        assert_eq!(entered_amount(""), None);
    }

    /// FIRE-16092 and FIRE-24208: above the threshold, with a covering (or
    /// unknown) balance, and not to oneself.
    #[test]
    fn a_large_payment_is_confirmed() {
        assert!(needs_confirmation(201, true, 200, Some(500), false));
        assert!(!needs_confirmation(200, true, 200, Some(500), false));
        assert!(!needs_confirmation(201, false, 200, Some(500), false));
        assert!(
            !needs_confirmation(201, true, 200, Some(100), false),
            "a payment the balance does not cover goes to Buy L$ unconfirmed"
        );
        assert!(needs_confirmation(201, true, 200, None, false));
        assert!(!needs_confirmation(201, true, 200, Some(500), true));
        assert!(
            needs_confirmation(1, true, -1, Some(5), false),
            "a negative threshold confirms everything"
        );
    }

    /// `can_afford_transaction`, with an unknown balance left to the grid.
    #[test]
    fn the_balance_decides_what_can_be_paid() {
        assert!(can_afford(10, Some(10)));
        assert!(!can_afford(11, Some(10)));
        assert!(can_afford(11, None));
        assert!(!can_afford(1, Some(-3)));
    }

    /// `give_money`'s arguments: a gift with the message to a resident or a
    /// group, a payment named after the object to an object.
    #[test]
    fn a_payment_is_the_references_transfer() {
        let agent = AgentKey::from(Uuid::from_u128(1));
        let group = GroupKey::from(Uuid::from_u128(2));
        let prim = ObjectKey::from(Uuid::from_u128(3));
        let root = ObjectKey::from(Uuid::from_u128(4));
        assert_eq!(
            transfer_fields(transfer_for(&PayTarget::Resident(agent), 5, "thanks", None)),
            Some((
                agent.uuid(),
                MoneyPayee::Agent,
                LindenAmount(5),
                MoneyTransactionType::Gift,
                "thanks".to_owned(),
            ))
        );
        assert_eq!(
            transfer_fields(transfer_for(&PayTarget::Group(group), 5, "", None)),
            Some((
                group.uuid(),
                MoneyPayee::Group,
                LindenAmount(5),
                MoneyTransactionType::Gift,
                String::new(),
            ))
        );
        assert_eq!(
            transfer_fields(transfer_for(
                &PayTarget::Object { full: prim, root },
                20,
                "ignored",
                Some("Tip jar")
            )),
            Some((
                prim.uuid(),
                MoneyPayee::Object,
                LindenAmount(20),
                MoneyTransactionType::PayObject,
                "Tip jar".to_owned(),
            ))
        );
    }

    /// The quick buttons read in the grid's symbol.
    #[test]
    fn a_quick_button_names_its_amount() {
        assert_eq!(amount_label("L$", 5), "L$5");
        assert_eq!(amount_label("OS$", 20), "OS$20");
    }
}
