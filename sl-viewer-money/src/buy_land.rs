//! **Buy Land**: the reference's land purchase window (`llfloaterbuyland.cpp`,
//! `floater_buy_land.xml`), opened from the land pie's Buy This Land and World
//! ▸ Buy This Land ([`OpenBuyLand`]).
//!
//! The flow is the reference's `LLFloaterBuyLandUI`:
//!
//! 1. The parcel is asked for (the clicked point's, by a
//!    `ParcelPropertiesRequest`) or taken (the agent's own), and the estate's
//!    covenant with it (`EstateCovenantRequest`, its notecard read over the
//!    estate's transfer as About Region reads it).
//! 2. Whether it may be bought is the reference's `updateParcelInfo`
//!    ([`assess`]): for sale (at a price, or to a named buyer), not already
//!    the buyer's, not set to sell to another party (unless to a group whose
//!    land-deed and set-sale powers the agent holds), and for a group purchase
//!    only with the land-deed power in the active group.
//! 3. A parcel that may be bought asks the economy helper
//!    (`landtool.php` `preflightBuyLandPrep`) what owning it takes: a
//!    membership upgrade with its levels, a land-use fee increase, and the
//!    estimate for the L$ the price is short by. Its failure is the window's
//!    error, with Go to website when it names a page. The L$ to buy start as
//!    that shortfall and may be typed over: a typed amount is quoted by
//!    `currency.php`'s `getCurrencyQuote` two seconds after it last changed,
//!    as Buy L$'s is (the reference's `LLCurrencyUIManager`), and Purchase
//!    waits for the quote.
//! 4. **Purchase**, once the covenant is agreed to (a region without a
//!    covenant agrees for the buyer) and the balance plus the L$ to be bought
//!    meets the price, confirms as the preflight's `confirm` token says
//!    (`ConfirmPurchase`, `ConfirmPurchasePassword`, or not at all) with the
//!    reference's action text, then: with no upgrade, no L$ to buy and no
//!    password asked, sends the `ParcelBuy` straight away; otherwise asks the
//!    helper's `buyLandPrep` first and sends it on success. The window closes
//!    once the `ParcelBuy` is out; while a helper call is out it will not
//!    close (`CannotCloseFloaterBuyLand`).
//!
//! # Where we depart from the reference, on purpose
//!
//! - **No parcel snapshot and no step badges.** The window's text says what
//!   each step's badge says.
//! - **The menu entries are not greyed** by `canAgentBuyParcel`; the window
//!   says why a parcel cannot be bought.
//! - **A selection of several parcels does not arise**: the land pie and the
//!   menu name one parcel.
//!
//! Reference (Firestorm, read-only): `llfloaterbuyland.cpp`,
//! `floater_buy_land.xml`, `llviewerparcelmgr.cpp` (`setupParcelBuy`,
//! `sendParcelBuy`), `llconfirmationmanager.cpp`.

use bevy::prelude::*;
use bevy::text::{EditableText, FontCx, LayoutCx};
use bevy::ui::Checked;
use bevy::ui_widgets::{Activate, ValueChange};
use sl_client_bevy::{
    AgentKey, Command, EconomyCall, EconomyReply, EstateCovenant, GroupKey, HelperFailure,
    HelperOutcome, LandPrep, OwnerKey, ParcelFlags, ParcelInfo, RegionFlags, ScopedParcelId,
    SlAgentParcel, SlCommand, SlCurrentRegion, SlEvent, SlIdentity, SlRegionFlags,
    SlRegionIdentity, SlRegionLimits, SlSessionEvent, group_powers,
};
use sl_viewer_intents::{BuyLandParcel, OpenBuyLand};
use sl_viewer_kit::agent_balance::AgentBalance;
use sl_viewer_kit::grid_currency::GridCurrency;
use sl_viewer_notifications::{
    ConfirmPurchaseCancel, NotificationResponse, OkCancel, ShowNotification, TemplateRef,
};
use sl_viewer_platform::system_browser::{ExternalUrl, open_in_system_browser};
use sl_viewer_social::groups::GroupsModel;
use sl_viewer_ui_core::i18n::{TransArgs, Translated, Translator, UiLocale};
use sl_viewer_ui_core::skin_palette::SkinPalette;
use sl_viewer_ui_core::ui::{UiPanelShown, UiRoot, UiScaffoldSystems, column, row};
use sl_viewer_ui_core::ui_element::ElementCx;
use sl_viewer_ui_core::ui_spawn::{self, ButtonKind, ButtonSpec, UiLabel};
use sl_viewer_ui_core::ui_text::set_editor_text;
use sl_viewer_ui_widgets::floater::{
    FloaterCaps, FloaterCommand, FloaterHandle, FloaterOp, FloaterSpec, spawn_floater,
};
use sl_viewer_ui_widgets::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use sl_viewer_ui_widgets::ui_combo::{
    ComboSelection, ComboSpec, SetComboOptions, spawn_named_combo,
};
use sl_viewer_ui_widgets::ui_text_input::{TextInputKind, TextInputSpec, spawn_text_input};
use sl_viewer_world_api::AvatarState;

use crate::buy_currency::{AMOUNT_MAX_CHARACTERS, CurrencyState, Estimate, InFlight};
use crate::pay::{set_display, set_enabled, set_shown, set_text, spawn_text, specimen_handle};

/// The Buy Land window's stable id (`floater_buy_land.xml`).
pub const BUY_LAND_FLOATER_ID: &str = "buy-land";

/// The window's text size, in logical pixels.
const FONT_SIZE: f32 = 12.0;

/// The ratio of billable land a group's contributions must cover, the
/// reference's `GROUP_LAND_BONUS_FACTOR`.
const GROUP_LAND_BONUS_FACTOR: f64 = 1.1;

/// The first parcel request's sequence id: below About Land's range (which
/// counts down from -100000), counting down, so neither the grid's own
/// numbered pushes nor another window's question answer this one.
const BUY_LAND_SEQ_ID: i32 = -200_000;

/// The confirmation of a `click` preflight.
const CONFIRM_PURCHASE: TemplateRef<OkCancel> = TemplateRef::new("ConfirmPurchase");

/// The confirmation of a `password` preflight.
const CONFIRM_PURCHASE_PASSWORD: TemplateRef<ConfirmPurchaseCancel> =
    TemplateRef::new("ConfirmPurchasePassword");

/// The refusal to close while the helper is asked.
const CANNOT_CLOSE: &str = "CannotCloseFloaterBuyLand";

/// The level id a purchase sends when no membership upgrade is chosen.
const NO_LEVEL_CHANGE: &str = "noChange";

/// The `ParcelFlags` bit that sells the objects on the land with it
/// (`PF_SELL_PARCEL_OBJECTS`).
const SELL_PARCEL_OBJECTS: u32 = 1 << 16;

// ---------------------------------------------------------------------------
// The rules, pure
// ---------------------------------------------------------------------------

/// What the assessment of a parcel reads besides the parcel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BuyerFacts {
    /// The buyer.
    pub agent: AgentKey,
    /// The agent's active group.
    pub active_group: Option<GroupKey>,
    /// Whether the purchase is for the active group.
    pub for_group: bool,
    /// Whether the agent may buy land for the active group (`GP_LAND_DEED`).
    pub can_deed_for_active_group: bool,
    /// Whether the agent holds both the land-deed and the set-sale powers in
    /// the group the parcel is set to sell to, if it names one.
    pub authorized_group_powers: bool,
    /// The agent's L$ balance (an unknown one reads as 0, as the reference's).
    pub balance: i64,
    /// The region's billable factor.
    pub billable_factor: f32,
    /// The region's object limit, when it said one.
    pub max_tasks: Option<u32>,
    /// The region's claim price per square metre.
    pub claim_price_per_meter: i64,
}

/// Why a parcel cannot be bought (`mCannotBuyReason`), as a string key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CannotBuy {
    /// `cant_buy_for_group`.
    NoGroupPermission,
    /// `parcel_not_for_sale`.
    NotForSale,
    /// `group_already_owns`.
    GroupAlreadyOwns,
    /// `you_already_own`.
    YouAlreadyOwn,
    /// `set_to_sell_to_other`.
    SetToSellToOther,
    /// `no_public_land`.
    NoPublicLand,
}

impl CannotBuy {
    /// The string key.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::NoGroupPermission => "buy-land-cant-buy-for-group",
            Self::NotForSale => "buy-land-parcel-not-for-sale",
            Self::GroupAlreadyOwns => "buy-land-group-already-owns",
            Self::YouAlreadyOwn => "buy-land-you-already-own",
            Self::SetToSellToOther => "buy-land-set-to-sell-to-other",
            Self::NoPublicLand => "buy-land-no-public-land",
        }
    }
}

/// What a parcel is, as the window shows it (`updateParcelInfo`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the reference's updateParcelInfo keeps each of these as its own flag"
)]
pub struct Assessment {
    /// Whether it is public land claimed rather than bought.
    pub is_claim: bool,
    /// Whether it is for sale.
    pub for_sale: bool,
    /// Whether the group owns it.
    pub group_land: bool,
    /// The price.
    pub price: i64,
    /// Its area.
    pub actual_area: i64,
    /// The area billed for it.
    pub billable_area: i64,
    /// The objects it supports.
    pub supported_objects: i64,
    /// Whether the objects on it are sold with it.
    pub sold_with_objects: bool,
    /// The L$ the price is short by.
    pub cash_buy: i64,
    /// Why it cannot be bought, or `None` when it can.
    pub cannot_buy: Option<CannotBuy>,
}

/// What of a parcel its purchase reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParcelTerms {
    /// Its owner.
    pub owner: OwnerKey,
    /// Its area, in square metres.
    pub area: u32,
    /// Its object limit before the region's bonus.
    pub max_prims: i32,
    /// The region's object bonus.
    pub prim_bonus: f32,
    /// Whether it is flagged for sale.
    pub for_sale: bool,
    /// Whether its objects are sold with it.
    pub sell_with_objects: bool,
    /// Its sale price.
    pub sale_price: Option<u64>,
    /// The only buyer it is for sale to.
    pub auth_buyer: Option<AgentKey>,
}

impl ParcelTerms {
    /// The terms of `parcel`.
    #[must_use]
    pub fn of(parcel: &ParcelInfo) -> Self {
        Self {
            owner: parcel.owner,
            area: parcel.area.0,
            max_prims: parcel.max_prims,
            prim_bonus: parcel.parcel_prim_bonus,
            for_sale: parcel.flags().contains(ParcelFlags::FOR_SALE),
            sell_with_objects: parcel.raw_parcel_flags & SELL_PARCEL_OBJECTS != 0,
            sale_price: parcel.sale_price.as_ref().map(|price| price.0),
            auth_buyer: parcel.auth_buyer_id,
        }
    }
}

/// Assess `parcel` for `facts` (`LLFloaterBuyLandUI::updateParcelInfo`).
#[must_use]
pub fn assess(parcel: &ParcelTerms, facts: &BuyerFacts) -> Assessment {
    let owner_nil = match parcel.owner {
        OwnerKey::Agent(agent) => agent.uuid().is_nil(),
        OwnerKey::Group(group) => group.uuid().is_nil(),
    };
    let is_claim = owner_nil;
    let actual_area = i64::from(parcel.area);
    let flagged_for_sale = parcel.for_sale;
    let (for_sale, group_land, price) = if is_claim {
        (
            true,
            false,
            actual_area.saturating_mul(facts.claim_price_per_meter),
        )
    } else {
        let price = if flagged_for_sale {
            parcel
                .sale_price
                .map_or(0, |price| i64::try_from(price).unwrap_or(i64::MAX))
        } else {
            0
        };
        (
            flagged_for_sale,
            matches!(parcel.owner, OwnerKey::Group(_)),
            price,
        )
    };
    let billable_area = round_to_i64(f64::from(facts.billable_factor) * to_f64(actual_area));
    let mut supported_objects =
        round_to_i64(f64::from(parcel.max_prims) * f64::from(parcel.prim_bonus));
    if let Some(max_tasks) = facts.max_tasks.filter(|max| *max > 0) {
        supported_objects = supported_objects.min(i64::from(max_tasks));
    }
    let cash_buy = price.saturating_sub(facts.balance).max(0);
    let cannot_buy = cannot_buy(parcel, facts, is_claim, for_sale, price, actual_area);
    Assessment {
        is_claim,
        for_sale,
        group_land,
        price,
        actual_area,
        billable_area,
        supported_objects,
        sold_with_objects: parcel.sell_with_objects,
        cash_buy,
        cannot_buy,
    }
}

/// The reason half of `updateParcelInfo`.
fn cannot_buy(
    parcel: &ParcelTerms,
    facts: &BuyerFacts,
    is_claim: bool,
    for_sale: bool,
    price: i64,
    actual_area: i64,
) -> Option<CannotBuy> {
    if facts.for_group && !facts.can_deed_for_active_group {
        return Some(CannotBuy::NoGroupPermission);
    }
    if is_claim {
        return (actual_area == 0).then_some(CannotBuy::NoPublicLand);
    }
    if !for_sale || (price == 0 && parcel.auth_buyer.is_none()) {
        return Some(CannotBuy::NotForSale);
    }
    let new_owner = if facts.for_group {
        facts.active_group.map(OwnerKey::Group)
    } else {
        Some(OwnerKey::Agent(facts.agent))
    };
    if new_owner == Some(parcel.owner) {
        return Some(if facts.for_group {
            CannotBuy::GroupAlreadyOwns
        } else {
            CannotBuy::YouAlreadyOwn
        });
    }
    if let Some(buyer) = parcel.auth_buyer
        && buyer != facts.agent
        && !facts.authorized_group_powers
    {
        return Some(CannotBuy::SetToSellToOther);
    }
    None
}

/// An `i64` as an `f64` (land areas and prices fit it exactly).
#[expect(
    clippy::cast_precision_loss,
    clippy::as_conversions,
    reason = "land areas and L$ prices are far below 2^52"
)]
const fn to_f64(value: i64) -> f64 {
    value as f64
}

/// `ll_round` of a non-negative product, saturating.
#[expect(
    clippy::cast_possible_truncation,
    clippy::as_conversions,
    reason = "the value is rounded and clamped into i64's range first"
)]
const fn round_to_i64(value: f64) -> i64 {
    if value.is_nan() {
        return 0;
    }
    value.round().clamp(-9.0e18, 9.0e18) as i64
}

/// The smallest contribution that covers a billable area
/// (`llceil(billable / GROUP_LAND_BONUS_FACTOR)`).
#[must_use]
pub fn minimum_contribution(billable_area: i64) -> i64 {
    let ceiling = (to_f64(billable_area) / GROUP_LAND_BONUS_FACTOR).ceil();
    round_to_i64(ceiling)
}

/// Whether nothing beyond the `ParcelBuy` is needed (`runWebSitePrep`'s fast
/// path): no upgrade, no L$ to buy, no password asked.
#[must_use]
pub fn needs_no_helper(prep: &LandPrep, cash_buy: i64) -> bool {
    !prep.membership.upgrade
        && !prep.land_use.upgrade
        && cash_buy == 0
        && prep.confirm != "password"
}

/// The parcel's centre, as the window's location line reads it.
const fn centre(parcel: &ParcelInfo) -> (f32, f32) {
    (
        f32::midpoint(parcel.aabb_min.x(), parcel.aabb_max.x()),
        f32::midpoint(parcel.aabb_min.y(), parcel.aabb_max.y()),
    )
}

/// A float rounded down to a whole number for a location line.
#[expect(
    clippy::cast_possible_truncation,
    clippy::as_conversions,
    reason = "region-local metres, 0 to 256, truncated as the reference's (int)"
)]
const fn whole(value: f32) -> i64 {
    value as i64
}

// ---------------------------------------------------------------------------
// The state
// ---------------------------------------------------------------------------

/// A helper call in flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LandCall {
    /// `preflightBuyLandPrep`.
    Preflight,
    /// `buyLandPrep`.
    Buy,
}

/// The purchase.
#[derive(Resource, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the reference's LLFloaterBuyLandUI keeps each step's state as its own flag"
)]
pub struct BuyLandFlow {
    /// Whether the window is open.
    shown: bool,
    /// Whether the purchase is for the active group.
    for_group: bool,
    /// The parcel request awaiting its reply.
    pending_sequence: Option<i32>,
    /// The next parcel request's sequence id.
    next_sequence: i32,
    /// The parcel.
    parcel: Option<ParcelInfo>,
    /// The estate's covenant summary.
    covenant: Option<EstateCovenant>,
    /// The covenant's text, once read.
    covenant_text: Option<String>,
    /// Whether the covenant's notecard is being read.
    covenant_pending: bool,
    /// Whether the grid refused the covenant's notecard.
    covenant_unavailable: bool,
    /// Whether the buyer agrees to the covenant.
    agrees: bool,
    /// Whether the buyer's group contribution goes back.
    remove_contribution: bool,
    /// The preflight's answer.
    preflight: Option<LandPrep>,
    /// The call in flight.
    in_flight: Option<LandCall>,
    /// A helper failure (`tellUserError`).
    error: Option<HelperFailure>,
    /// Whether the purchase is being made (`processing`).
    processing: bool,
    /// Whether this window raised the confirmation now up.
    awaiting_confirm: bool,
    /// A text to put in the covenant field.
    fill_covenant: Option<String>,
    /// The levels the combo was last given.
    levels_shown: Vec<String>,
    /// The L$ to buy with the land, typed or the shortfall, and its quote
    /// (`mCurrency`, the reference's `LLCurrencyUIManager`).
    currency: CurrencyState,
    /// A text to put in the amount field.
    fill_amount: Option<String>,
    /// Whether [`error`](Self::error) is a failed quote, which a new amount
    /// clears.
    quote_failed: bool,
}

impl Default for BuyLandFlow {
    fn default() -> Self {
        Self {
            shown: false,
            for_group: false,
            pending_sequence: None,
            next_sequence: BUY_LAND_SEQ_ID,
            parcel: None,
            covenant: None,
            covenant_text: None,
            covenant_pending: false,
            covenant_unavailable: false,
            agrees: false,
            remove_contribution: false,
            preflight: None,
            in_flight: None,
            error: None,
            processing: false,
            awaiting_confirm: false,
            fill_covenant: None,
            levels_shown: Vec::new(),
            currency: CurrencyState::default(),
            fill_amount: None,
            quote_failed: false,
        }
    }
}

impl BuyLandFlow {
    /// Forget the purchase, keeping the sequence counter.
    fn reset(&mut self) {
        let next_sequence = self.next_sequence;
        *self = Self {
            next_sequence,
            ..Self::default()
        };
    }

    /// The next parcel request's sequence id.
    const fn sequence(&mut self) -> i32 {
        let id = self.next_sequence;
        self.next_sequence = self.next_sequence.wrapping_sub(1);
        id
    }

    /// Whether the covenant needs no agreeing to (a region without one).
    fn covenant_agreed_for_buyer(&self) -> bool {
        self.covenant
            .as_ref()
            .is_some_and(|covenant| covenant.covenant_id.is_none_or(|id| id.is_nil()))
    }

    /// Whether the buyer agrees, explicitly or by the covenant's absence.
    fn agreed(&self) -> bool {
        self.agrees || self.covenant_agreed_for_buyer()
    }

    /// Take the shortfall as the amount to buy unless the buyer typed one
    /// (`mCurrency.setAmount(cashBuy, true)`): no quote is asked for it, the
    /// preflight's estimate stands for it.
    fn offer_shortfall(&mut self, cash_buy: i64) {
        if self.currency.user_entered {
            return;
        }
        let amount = i32::try_from(cash_buy).unwrap_or(i32::MAX);
        if self.currency.amount != amount || self.fill_amount.is_none() {
            self.fill_amount = Some(amount_text(amount));
        }
        self.currency.amount = amount;
        self.currency.changed = false;
        if let Some(prep) = &self.preflight {
            self.currency.estimate = Some(Estimate {
                usd_cents: prep.estimated_cost,
                local: prep.estimated_local_cost.clone(),
            });
        }
    }

    /// The L$ to buy with the land.
    fn currency_buy(&self) -> i64 {
        i64::from(self.currency.amount.max(0))
    }

    /// Whether the amount to buy is settled: not changed since its quote
    /// and no quote out.
    const fn currency_settled(&self) -> bool {
        !self.currency.changed && self.currency.in_flight.is_none()
    }
}

/// The amount field's text: empty for nothing to buy, as the reference's
/// zero-is-special field reads.
fn amount_text(amount: i32) -> String {
    if amount == 0 {
        String::new()
    } else {
        amount.to_string()
    }
}

/// The balance after the purchase, with `currency_buy` bought.
const fn final_balance(balance: i64, currency_buy: i64, price: i64) -> i64 {
    balance.saturating_add(currency_buy).saturating_sub(price)
}

/// The window's controls.
#[derive(Resource, Debug, Clone, Copy)]
struct BuyLandWidgets {
    /// The window.
    handle: FloaterHandle,
    /// Region: name (rating).
    region: Entity,
    /// Type.
    region_type: Entity,
    /// Estate.
    estate: Entity,
    /// Estate owner.
    estate_owner: Entity,
    /// May be resold.
    resellable: Entity,
    /// May be joined or subdivided.
    changeable: Entity,
    /// "You must agree to the Estate Covenant:".
    covenant_label: Entity,
    /// The covenant's text.
    covenant_field: Entity,
    /// I Agree.
    agree: Entity,
    /// The parcel's location.
    parcel: Entity,
    /// Its size.
    size: Entity,
    /// Its price.
    price: Entity,
    /// "Buying this land will:".
    action: Entity,
    /// The error line.
    error: Entity,
    /// Go to website.
    error_web: Entity,
    /// Step one: the account.
    account_action: Entity,
    /// Step one's reason.
    account_reason: Entity,
    /// The membership level.
    level: Entity,
    /// Step two: land use.
    land_use_action: Entity,
    /// Step two's reason.
    land_use_reason: Entity,
    /// Step three: the payment.
    purchase_action: Entity,
    /// What the balance covers.
    currency_reason: Entity,
    /// The L$ to buy: its row, the field and the estimate.
    currency_buy: Entity,
    /// The amount field.
    currency_amount: Entity,
    /// "Buy additional L$".
    currency_label: Entity,
    /// "for approx. …".
    currency_estimate: Entity,
    /// The balance after.
    currency_balance: Entity,
    /// Remove the contribution.
    remove_contribution: Entity,
    /// Remove the contribution's caption.
    remove_contribution_label: Entity,
    /// Purchase.
    buy: Entity,
}

/// A press on the window.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuyLandPress {
    /// Purchase.
    Buy,
    /// Cancel.
    Cancel,
    /// Go to website.
    ErrorWeb,
}

/// Registers Buy Land.
#[derive(Debug, Clone, Copy, Default)]
pub struct BuyLandPlugin;

impl Plugin for BuyLandPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<BuyLandFlow>()
            .init_resource::<AgentBalance>()
            .init_resource::<GridCurrency>()
            .add_message::<OpenBuyLand>()
            .add_message::<BuyLandPress>()
            .add_message::<ShowNotification>()
            .add_message::<NotificationResponse>()
            .add_message::<FloaterCommand>()
            .add_message::<SetComboOptions>()
            .add_systems(
                Startup,
                spawn_buy_land_window.after(UiScaffoldSystems::SpawnRoot),
            )
            .add_systems(
                Update,
                (
                    open_buy_land,
                    ingest_land_events,
                    fill_covenant_field,
                    fill_amount_field,
                    read_land_amount,
                    ask_land_quote,
                    draw_buy_land,
                    handle_land_presses,
                    answer_land_confirmations,
                    guard_land_close,
                )
                    .chain(),
            );
    }
}

// ---------------------------------------------------------------------------
// The systems
// ---------------------------------------------------------------------------

/// What the window reads of the world, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct LandFacts<'w, 's> {
    /// Who we are.
    identity: Res<'w, SlIdentity>,
    /// The balance and the committed land.
    balance: Res<'w, AgentBalance>,
    /// The agent's groups.
    groups: Option<Res<'w, GroupsModel>>,
    /// The agent's region.
    region: Query<'w, 's, RegionParts, With<SlCurrentRegion>>,
}

/// What the window reads of the agent's region.
type RegionParts = (
    Option<&'static SlRegionIdentity>,
    Option<&'static SlRegionLimits>,
    Option<&'static SlRegionFlags>,
);

impl LandFacts<'_, '_> {
    /// The buyer's facts for `parcel`.
    fn buyer(&self, parcel: &ParcelInfo, for_group: bool) -> Option<BuyerFacts> {
        let agent = self.identity.agent_id?;
        let groups = self.groups.as_deref();
        let active_group = groups.and_then(GroupsModel::active);
        let can_deed_for_active_group = active_group.is_some_and(|group| {
            groups.is_some_and(|groups| groups.has_power(group, group_powers::LAND_DEED))
        });
        let authorized_group_powers = parcel.auth_buyer_id.is_some_and(|buyer| {
            let group = GroupKey::from(buyer.uuid());
            groups.is_some_and(|groups| {
                groups.has_power(group, group_powers::LAND_DEED)
                    && groups.has_power(group, group_powers::LAND_SET_SALE_INFO)
            })
        });
        let (identity, limits, _flags) = self.region.single().ok().unzip3();
        Some(BuyerFacts {
            agent,
            active_group,
            for_group,
            can_deed_for_active_group,
            authorized_group_powers,
            balance: self.balance.linden_dollars().unwrap_or(0),
            billable_factor: limits
                .flatten()
                .map(|limits| limits.0.billable_factor)
                .or_else(|| {
                    identity
                        .flatten()
                        .map(|identity| identity.0.billable_factor)
                })
                .unwrap_or(1.0),
            max_tasks: limits.flatten().map(|limits| limits.0.hard_max_objects),
            claim_price_per_meter: limits.flatten().map_or(0, |limits| {
                i64::try_from(limits.0.price_per_meter.0).unwrap_or(i64::MAX)
            }),
        })
    }
}

/// A three-way unzip of an optional triple.
trait Unzip3<A, B, C> {
    /// Each half, `None` where the triple is.
    fn unzip3(self) -> (Option<A>, Option<B>, Option<C>);
}

impl<A, B, C> Unzip3<A, B, C> for Option<(A, B, C)> {
    fn unzip3(self) -> (Option<A>, Option<B>, Option<C>) {
        match self {
            Some((a, b, c)) => (Some(a), Some(b), Some(c)),
            None => (None, None, None),
        }
    }
}

/// The language the helper is asked in.
fn language(locale: Option<&UiLocale>) -> String {
    locale.map_or_else(
        || "en".to_owned(),
        |locale| locale.lang.language.as_str().to_owned(),
    )
}

/// Ask the helper what owning the parcel takes, when it may be bought
/// (`updateWebSiteInfo`).
fn ask_preflight(
    flow: &mut BuyLandFlow,
    facts: &LandFacts,
    locale: Option<&UiLocale>,
    wire: &mut MessageWriter<SlCommand>,
) {
    let Some(parcel) = flow.parcel.as_ref() else {
        return;
    };
    let Some(buyer) = facts.buyer(parcel, flow.for_group) else {
        return;
    };
    let assessment = assess(&ParcelTerms::of(parcel), &buyer);
    flow.offer_shortfall(assessment.cash_buy);
    if assessment.cannot_buy.is_some() || flow.in_flight.is_some() {
        return;
    }
    flow.in_flight = Some(LandCall::Preflight);
    wire.write(SlCommand(Command::EconomyHelper(
        EconomyCall::PreflightBuyLand {
            language: language(locale),
            billable_area: if flow.for_group {
                0
            } else {
                i32::try_from(assessment.billable_area).unwrap_or(i32::MAX)
            },
            currency_buy: flow.currency.amount.max(0),
        },
    )));
}

/// Open the window for a request (`LLFloaterBuyLand::buyLand`).
#[expect(
    clippy::too_many_arguments,
    reason = "opening reads the request, the parcel, the facts and the window it raises"
)]
fn open_buy_land(
    mut requests: MessageReader<OpenBuyLand>,
    mut flow: ResMut<BuyLandFlow>,
    agent_parcel: Res<SlAgentParcel>,
    facts: LandFacts,
    locale: Option<Res<UiLocale>>,
    widgets: Option<Res<BuyLandWidgets>>,
    mut panels: Query<&mut UiPanelShown>,
    mut floaters: MessageWriter<FloaterCommand>,
    mut wire: MessageWriter<SlCommand>,
) {
    for request in requests.read() {
        if flow.in_flight == Some(LandCall::Buy) || flow.processing {
            // The reference keeps the parcel while the purchase is out.
            continue;
        }
        flow.reset();
        flow.shown = true;
        flow.for_group = request.for_group;
        flow.fill_covenant = Some(String::new());
        match request.parcel {
            BuyLandParcel::AgentParcel => {
                flow.parcel.clone_from(&agent_parcel.current);
            }
            BuyLandParcel::AtPoint { x, y } => {
                let sequence_id = flow.sequence();
                flow.pending_sequence = Some(sequence_id);
                wire.write(SlCommand(Command::RequestParcelProperties {
                    west: x,
                    south: y,
                    east: x,
                    north: y,
                    sequence_id,
                    snap_selection: true,
                }));
            }
        }
        wire.write(SlCommand(Command::RequestEstateCovenant));
        wire.write(SlCommand(Command::RequestMoneyBalance));
        ask_preflight(&mut flow, &facts, locale.as_deref(), &mut wire);
        if let Some(widgets) = widgets.as_deref() {
            set_shown(&mut panels, widgets.handle.root, true);
            floaters.write(FloaterCommand {
                floater: widgets.handle.root,
                op: FloaterOp::BringToFront,
            });
        }
    }
}

/// Fold the parcel, the covenant and the helper's answers in.
#[expect(
    clippy::too_many_arguments,
    reason = "the ingest reads every source the window is built from"
)]
fn ingest_land_events(
    mut events: MessageReader<SlEvent>,
    mut flow: ResMut<BuyLandFlow>,
    facts: LandFacts,
    locale: Option<Res<UiLocale>>,
    avatars: Option<ResMut<AvatarState>>,
    widgets: Option<Res<BuyLandWidgets>>,
    mut panels: Query<&mut UiPanelShown>,
    mut wire: MessageWriter<SlCommand>,
) {
    let mut avatars = avatars;
    for event in events.read() {
        if !flow.shown {
            continue;
        }
        match &event.0 {
            SlSessionEvent::ParcelProperties(parcel)
                if flow.pending_sequence == Some(parcel.sequence_id) =>
            {
                flow.pending_sequence = None;
                flow.parcel = Some((**parcel).clone());
                ask_preflight(&mut flow, &facts, locale.as_deref(), &mut wire);
            }
            SlSessionEvent::EstateCovenant(covenant) => {
                flow.covenant_unavailable = false;
                match covenant.covenant_id.filter(|id| !id.is_nil()) {
                    Some(_id) => {
                        if flow.covenant_text.is_none() && !flow.covenant_pending {
                            flow.covenant_pending = true;
                            wire.write(SlCommand(Command::FetchEstateCovenantAsset));
                        }
                    }
                    None => {
                        flow.covenant_text = None;
                        flow.covenant_pending = false;
                        flow.fill_covenant = Some(String::new());
                    }
                }
                if !covenant.estate_owner_id.is_nil()
                    && let Some(avatars) = avatars.as_mut()
                {
                    avatars.request_name(AgentKey::from(covenant.estate_owner_id));
                }
                flow.covenant = Some(covenant.clone());
            }
            SlSessionEvent::EstateCovenantAssetReceived { data, .. } if flow.covenant_pending => {
                flow.covenant_pending = false;
                let text = sl_notecard::Notecard::read_text(data).unwrap_or_else(|_error| {
                    warn!("buy land: the covenant notecard does not decode");
                    String::new()
                });
                flow.fill_covenant = Some(text.clone());
                flow.covenant_text = Some(text);
            }
            SlSessionEvent::TransferFailed {
                item: None, status, ..
            } if flow.covenant_pending => {
                warn!(
                    ?status,
                    "buy land: the grid refused the covenant's notecard"
                );
                flow.covenant_pending = false;
                flow.covenant_unavailable = true;
            }
            SlSessionEvent::EconomyHelper(EconomyReply::PreflightBuyLand(outcome))
                if flow.in_flight == Some(LandCall::Preflight) =>
            {
                flow.in_flight = None;
                match outcome {
                    HelperOutcome::Ok(prep) => {
                        flow.error = None;
                        flow.preflight = Some(prep.clone());
                        let cash_buy = flow.parcel.as_ref().and_then(|parcel| {
                            facts
                                .buyer(parcel, flow.for_group)
                                .map(|buyer| assess(&ParcelTerms::of(parcel), &buyer).cash_buy)
                        });
                        if let Some(cash_buy) = cash_buy {
                            flow.offer_shortfall(cash_buy);
                        }
                    }
                    HelperOutcome::Failed(failure) => {
                        flow.preflight = None;
                        flow.error = Some(failure.clone());
                    }
                }
            }
            SlSessionEvent::EconomyHelper(EconomyReply::CurrencyQuote(outcome))
                if flow.currency.in_flight == Some(InFlight::Quote) =>
            {
                match outcome {
                    HelperOutcome::Ok(quote) => {
                        let typed = flow.currency.user_entered;
                        flow.currency.quoted(quote);
                        if !typed || !flow.currency.user_entered {
                            flow.fill_amount = Some(amount_text(quote.currency_buy));
                        }
                    }
                    HelperOutcome::Failed(failure) => {
                        // The reference's mCurrency.hasError → tellUserError.
                        flow.currency.in_flight = None;
                        flow.error = Some(failure.clone());
                        flow.quote_failed = true;
                    }
                }
            }
            SlSessionEvent::EconomyHelper(EconomyReply::BuyLandPrep(outcome))
                if flow.in_flight == Some(LandCall::Buy) =>
            {
                flow.in_flight = None;
                match outcome {
                    HelperOutcome::Ok(()) => {
                        send_parcel_buy(&flow, &facts, &mut wire);
                        flow.reset();
                        if let Some(widgets) = widgets.as_deref() {
                            set_shown(&mut panels, widgets.handle.root, false);
                        }
                    }
                    HelperOutcome::Failed(failure) => {
                        flow.processing = false;
                        flow.error = Some(failure.clone());
                    }
                }
            }
            _other => {}
        }
    }
}

/// Send the `ParcelBuy` (`setupParcelBuy` and `sendParcelBuy`).
fn send_parcel_buy(flow: &BuyLandFlow, facts: &LandFacts, wire: &mut MessageWriter<SlCommand>) {
    let (Some(parcel), Some(circuit)) = (flow.parcel.as_ref(), facts.identity.circuit_id) else {
        return;
    };
    let Some(buyer) = facts.buyer(parcel, flow.for_group) else {
        return;
    };
    let assessment = assess(&ParcelTerms::of(parcel), &buyer);
    wire.write(SlCommand(Command::BuyParcel {
        local_id: ScopedParcelId::new(circuit, parcel.local_id),
        price: i32::try_from(assessment.price).unwrap_or(i32::MAX),
        area: i32::try_from(assessment.actual_area).unwrap_or(i32::MAX),
        group_id: buyer.active_group,
        is_group_owned: flow.for_group,
        remove_contribution: flow.remove_contribution,
    }));
    wire.write(SlCommand(Command::RequestMoneyBalance));
}

/// Put the covenant's text into its field.
fn fill_covenant_field(
    mut flow: ResMut<BuyLandFlow>,
    widgets: Option<Res<BuyLandWidgets>>,
    mut fields: Query<&mut EditableText>,
    mut font_cx: ResMut<FontCx>,
    mut layout_cx: ResMut<LayoutCx>,
) {
    let Some(widgets) = widgets else {
        return;
    };
    let Some(text) = flow.fill_covenant.take() else {
        return;
    };
    if let Ok(mut field) = fields.get_mut(widgets.covenant_field) {
        set_editor_text(&mut field, &text, &mut font_cx, &mut layout_cx);
    }
}

/// Put the amount to buy into its field.
fn fill_amount_field(
    mut flow: ResMut<BuyLandFlow>,
    widgets: Option<Res<BuyLandWidgets>>,
    mut fields: Query<&mut EditableText>,
    mut font_cx: ResMut<FontCx>,
    mut layout_cx: ResMut<LayoutCx>,
) {
    let Some(widgets) = widgets else {
        return;
    };
    let Some(text) = flow.fill_amount.take() else {
        return;
    };
    if let Ok(mut field) = fields.get_mut(widgets.currency_amount) {
        set_editor_text(&mut field, &text, &mut font_cx, &mut layout_cx);
    }
}

/// Read what the buyer typed into the amount field (`currencyKey`).
fn read_land_amount(
    mut flow: ResMut<BuyLandFlow>,
    widgets: Option<Res<BuyLandWidgets>>,
    fields: Query<&EditableText>,
    time: Res<Time<Real>>,
) {
    let Some(widgets) = widgets else {
        return;
    };
    if !flow.shown
        || flow.fill_amount.is_some()
        || flow.processing
        || flow.in_flight == Some(LandCall::Buy)
    {
        return;
    }
    let Ok(field) = fields.get(widgets.currency_amount) else {
        return;
    };
    let text = field.value().to_string();
    let value = text.trim().parse::<i32>().unwrap_or(0);
    if value != flow.currency.amount {
        flow.currency.typed(value, time.elapsed_secs_f64());
        if std::mem::take(&mut flow.quote_failed) {
            flow.error = None;
        }
    }
}

/// Ask for a quote once a typed amount has rested (`considerUpdateCurrency`).
fn ask_land_quote(
    mut flow: ResMut<BuyLandFlow>,
    time: Res<Time<Real>>,
    locale: Option<Res<UiLocale>>,
    mut wire: MessageWriter<SlCommand>,
) {
    if !flow.shown {
        return;
    }
    if flow.currency.quote_due(time.elapsed_secs_f64()) {
        wire.write(SlCommand(Command::EconomyHelper(
            EconomyCall::CurrencyQuote {
                language: language(locale.as_deref()),
                amount: flow.currency.amount,
            },
        )));
    }
}

/// What the window shows.
#[derive(Debug, Clone, PartialEq, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the reference's refreshUI shows and hides each section on its own flag"
)]
struct LandView {
    /// Region: name (rating).
    region: String,
    /// Type.
    region_type: String,
    /// Estate.
    estate: String,
    /// Estate owner.
    estate_owner: String,
    /// May be resold.
    resellable: String,
    /// May be joined.
    changeable: String,
    /// Whether the covenant must be agreed to.
    covenant_needed: bool,
    /// Whether the agree box is ticked.
    agreed: bool,
    /// The parcel's location.
    parcel: String,
    /// Its size.
    size: String,
    /// Its price.
    price: String,
    /// What buying will do.
    action: String,
    /// The error line, when shown.
    error: Option<String>,
    /// Whether Go to website shows.
    error_web: bool,
    /// The steps, when shown.
    steps: Option<LandSteps>,
    /// The contribution caption, when the box shows.
    remove_contribution: Option<(String, bool)>,
    /// Whether Purchase may be pressed.
    can_buy: bool,
}

/// The three steps' texts.
#[derive(Debug, Clone, PartialEq, Default)]
struct LandSteps {
    /// The account action.
    account_action: String,
    /// The account reason.
    account_reason: String,
    /// The levels, when an upgrade is needed.
    levels: Option<Vec<String>>,
    /// The land use action.
    land_use_action: String,
    /// The land use reason.
    land_use_reason: String,
    /// The payment.
    purchase_action: String,
    /// What the balance covers.
    currency_reason: String,
    /// The L$ to buy, when the balance falls short: the caption and the
    /// estimate beside the amount field.
    currency_buy: Option<(String, String)>,
    /// The balance after.
    currency_balance: String,
}

/// What drawing reads, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct LandDraw<'w, 's> {
    /// The facts.
    facts: LandFacts<'w, 's>,
    /// The strings.
    translator: Translator<'w>,
    /// The money symbol.
    currency: Res<'w, GridCurrency>,
    /// Avatar names.
    avatars: Option<ResMut<'w, AvatarState>>,
}

impl LandDraw<'_, '_> {
    /// A name for an owner, asking for it when unknown.
    fn owner_name(&mut self, owner: OwnerKey) -> String {
        match owner {
            OwnerKey::Agent(agent) => {
                let shown = self
                    .avatars
                    .as_deref()
                    .and_then(|avatars| avatars.shown_name_of(agent))
                    .map(str::to_owned);
                if shown.is_none()
                    && let Some(avatars) = self.avatars.as_mut()
                {
                    avatars.request_name(agent);
                }
                shown.unwrap_or_else(|| self.translator.get("buy-land-name-loading"))
            }
            OwnerKey::Group(group) => self
                .facts
                .groups
                .as_deref()
                .and_then(|groups| groups.group_name(group))
                .map_or_else(
                    || self.translator.get("buy-land-name-loading"),
                    str::to_owned,
                ),
        }
    }

    /// The covenant half of the view (`updateCovenantInfo`).
    fn covenant_view(&mut self, flow: &BuyLandFlow, view: &mut LandView) {
        let unknown = self.translator.get("buy-land-unknown");
        let (identity, _limits, flags) = self.facts.region.single().ok().unzip3();
        let identity = identity.flatten().map(|identity| &identity.0);
        let rating_key = match identity.map(|identity| identity.maturity) {
            Some(sl_client_bevy::Maturity::Pg) => "buy-land-rating-pg",
            Some(sl_client_bevy::Maturity::Mature) => "buy-land-rating-mature",
            Some(sl_client_bevy::Maturity::Adult) => "buy-land-rating-adult",
            _unknown => "buy-land-rating-unknown",
        };
        let name = identity
            .and_then(|identity| identity.sim_name.as_ref())
            .map_or_else(|| unknown.clone(), ToString::to_string);
        let product = identity
            .map(|identity| identity.product_name.clone())
            .filter(|product| !product.is_empty())
            .unwrap_or_else(|| unknown.clone());
        let flags = flags
            .flatten()
            .map_or_else(RegionFlags::default, |flags| flags.0);
        let rating = self.translator.get(rating_key);
        view.region = self.translator.format(
            "buy-land-region",
            &TransArgs::new().text("name", &name).text("rating", &rating),
        );
        view.region_type = self.translator.format(
            "buy-land-region-type",
            &TransArgs::new().text("product", &product),
        );
        let estate = flow
            .covenant
            .as_ref()
            .map_or_else(|| unknown.clone(), |covenant| covenant.estate_name.clone());
        view.estate = self
            .translator
            .format("buy-land-estate", &TransArgs::new().text("name", &estate));
        let owner = flow
            .covenant
            .as_ref()
            .filter(|covenant| !covenant.estate_owner_id.is_nil())
            .map_or_else(
                || unknown.clone(),
                |covenant| {
                    self.owner_name(OwnerKey::Agent(AgentKey::from(covenant.estate_owner_id)))
                },
            );
        view.estate_owner = self.translator.format(
            "buy-land-estate-owner",
            &TransArgs::new().text("name", &owner),
        );
        view.resellable = self
            .translator
            .get(if flags.contains(RegionFlags::BLOCK_LAND_RESELL) {
                "buy-land-can-not-resell"
            } else {
                "buy-land-can-resell"
            });
        view.changeable =
            self.translator
                .get(if flags.contains(RegionFlags::ALLOW_PARCEL_CHANGES) {
                    "buy-land-can-change"
                } else {
                    "buy-land-can-not-change"
                });
        view.covenant_needed = !flow.covenant_agreed_for_buyer();
        view.agreed = flow.agreed();
    }

    /// The parcel half of the view (`refreshUI`).
    fn parcel_view(&mut self, flow: &BuyLandFlow, view: &mut LandView) {
        let symbol = self.currency.symbol().to_owned();
        let Some(parcel) = flow.parcel.clone() else {
            view.parcel = self.translator.get(if flow.pending_sequence.is_some() {
                "buy-land-loading"
            } else {
                "buy-land-no-parcel-selected"
            });
            view.action = self.translator.get("buy-land-not-for-sale");
            view.error = Some(self.translator.get("buy-land-no-land-selected"));
            return;
        };
        let Some(buyer) = self.facts.buyer(&parcel, flow.for_group) else {
            return;
        };
        let assessment = assess(&ParcelTerms::of(&parcel), &buyer);
        let region_name = self
            .facts
            .region
            .single()
            .ok()
            .and_then(|(identity, _limits, _flags)| identity)
            .and_then(|identity| identity.0.sim_name.as_ref())
            .map_or_else(String::new, ToString::to_string);
        let (x, y) = centre(&parcel);
        view.parcel = format!("{region_name} {},{}", whole(x), whole(y));
        view.size = self.translator.format(
            "buy-land-meters-supports-object",
            &TransArgs::new()
                .int("area", assessment.actual_area)
                .int("objects", assessment.supported_objects),
        );
        if assessment.for_sale {
            let per_metre = if assessment.actual_area > 0 {
                to_f64(assessment.price) / to_f64(assessment.actual_area)
            } else {
                0.0
            };
            view.price = self.translator.format(
                "buy-land-info-price",
                &TransArgs::new()
                    .text("symbol", &symbol)
                    .int("price", assessment.price)
                    .text("persqm", &format!("{per_metre:.1}"))
                    .text(
                        "objects",
                        &self.translator.get(if assessment.sold_with_objects {
                            "buy-land-sold-with-objects"
                        } else {
                            "buy-land-sold-without-objects"
                        }),
                    ),
            );
        }
        let error = flow.error.as_ref().map(|failure| {
            format!(
                "{}{}",
                self.translator.get("buy-land-fetching-error"),
                failure.error_message
            )
        });
        let can_buy = assessment.cannot_buy.is_none() && error.is_none() && !flow.processing;
        view.action = self.translator.get(if can_buy {
            if flow.for_group {
                "buy-land-buying-for-group"
            } else {
                "buy-land-buying-will"
            }
        } else if error.is_some() {
            "buy-land-cannot-buy-now"
        } else {
            "buy-land-not-for-sale"
        });
        view.error_web = flow
            .error
            .as_ref()
            .is_some_and(|failure| !failure.error_uri.is_empty());
        let site_valid = flow.preflight.is_some();
        if !can_buy || !site_valid {
            view.error = Some(if flow.processing {
                self.translator.get("buy-land-processing")
            } else if let Some(error) = error {
                error
            } else if let Some(reason) = assessment.cannot_buy {
                self.translator.get(reason.key())
            } else {
                self.translator.get("buy-land-waiting")
            });
            return;
        }
        let Some(prep) = flow.preflight.as_ref() else {
            return;
        };
        let seller = if assessment.is_claim {
            "Linden Lab".to_owned()
        } else {
            self.owner_name(parcel.owner)
        };
        view.steps = Some(self.steps(flow, prep, &parcel, &assessment, &buyer, &seller));
        let final_balance = final_balance(buyer.balance, flow.currency_buy(), assessment.price);
        let contribution = parcel.group.map_or(0, |group| {
            self.facts
                .groups
                .as_deref()
                .map_or(0, |groups| i64::from(groups.contribution_to(group).0))
        });
        let minimum = minimum_contribution(assessment.billable_area);
        if assessment.group_land && contribution > 0 {
            view.remove_contribution = Some((
                self.translator.format(
                    "buy-land-remove-contribution",
                    &TransArgs::new().int("area", minimum),
                ),
                contribution >= minimum,
            ));
        }
        view.can_buy = final_balance >= 0
            && flow.in_flight.is_none()
            && flow.currency_settled()
            && flow.agreed();
    }

    /// The three steps (`refreshUI`'s sections one to three).
    fn steps(
        &self,
        flow: &BuyLandFlow,
        prep: &LandPrep,
        parcel: &ParcelInfo,
        assessment: &Assessment,
        buyer: &BuyerFacts,
        seller: &str,
    ) -> LandSteps {
        let symbol = self.currency.symbol();
        let money = |amount: i64| format!("{symbol} {amount}");
        let committed = self
            .facts
            .balance
            .square_meters_committed()
            .map_or(0, |area| i64::from(area.0));
        let mut land_use_reason = if flow.for_group {
            let group = self
                .facts
                .groups
                .as_deref()
                .and_then(|groups| {
                    buyer
                        .active_group
                        .and_then(|group| groups.group_name(group))
                })
                .unwrap_or_default()
                .to_owned();
            self.translator.format(
                "buy-land-insufficient-land-credits",
                &TransArgs::new().text("group", &group),
            )
        } else {
            self.translator.format(
                "buy-land-land-holdings",
                &TransArgs::new().int("area", committed),
            )
        };
        let area_line = if assessment.billable_area == assessment.actual_area {
            self.translator.format(
                "buy-land-parcel-meters",
                &TransArgs::new().int("area", assessment.actual_area),
            )
        } else if assessment.billable_area > assessment.actual_area {
            self.translator.format(
                "buy-land-premium-land",
                &TransArgs::new().int("area", assessment.billable_area),
            )
        } else {
            self.translator.format(
                "buy-land-discounted-land",
                &TransArgs::new().int("area", assessment.billable_area),
            )
        };
        land_use_reason.push(' ');
        land_use_reason.push_str(&area_line);
        let have_enough = buyer.balance >= assessment.price;
        let final_balance = final_balance(buyer.balance, flow.currency_buy(), assessment.price);
        // The estimate of the amount shown: none while a typed amount waits
        // for its quote.
        let estimate = if flow.currency_settled() {
            flow.currency.estimate.as_ref().and_then(Estimate::shown)
        } else {
            None
        };
        let _parcel = parcel;
        LandSteps {
            account_action: prep.membership.action.clone(),
            account_reason: self.translator.get(if prep.membership.upgrade {
                "buy-land-must-upgrade"
            } else {
                "buy-land-cant-own-land"
            }),
            levels: prep.membership.upgrade.then(|| {
                prep.membership
                    .levels
                    .iter()
                    .map(|level| level.description.clone())
                    .collect()
            }),
            land_use_action: prep.land_use.action.clone(),
            land_use_reason,
            purchase_action: self.translator.format(
                "buy-land-pay-to-for-land",
                &TransArgs::new()
                    .text("amount", &money(assessment.price))
                    .text("seller", seller),
            ),
            currency_reason: if have_enough {
                self.translator.format(
                    "buy-land-have-enough",
                    &TransArgs::new().text("amount", &money(buyer.balance)),
                )
            } else {
                self.translator.format(
                    "buy-land-not-enough",
                    &TransArgs::new().text("amount", &money(buyer.balance)).text(
                        "needed",
                        &money(assessment.price.saturating_sub(buyer.balance)),
                    ),
                )
            },
            currency_buy: (!have_enough).then(|| {
                (
                    self.translator.format(
                        "buy-land-currency-action",
                        &TransArgs::new().text("symbol", symbol),
                    ),
                    match estimate {
                        Some(estimate) if flow.currency.amount > 0 => self.translator.format(
                            "buy-land-currency-estimate",
                            &TransArgs::new().text("estimate", &estimate),
                        ),
                        Some(_none_to_buy) => String::new(),
                        None => self.translator.get("buy-land-currency-estimating"),
                    },
                )
            }),
            currency_balance: if final_balance >= 0 {
                self.translator.format(
                    "buy-land-balance-left",
                    &TransArgs::new().text("amount", &money(final_balance)),
                )
            } else {
                self.translator.format(
                    "buy-land-balance-needed",
                    &TransArgs::new().text(
                        "amount",
                        &money(assessment.price.saturating_sub(buyer.balance)),
                    ),
                )
            },
        }
    }
}

/// Draw the window from the flow.
#[expect(
    clippy::too_many_arguments,
    reason = "a draw system reads the flow and writes every node kind it shows"
)]
fn draw_buy_land(
    mut flow: ResMut<BuyLandFlow>,
    widgets: Option<Res<BuyLandWidgets>>,
    mut draw: LandDraw,
    mut texts: Query<&mut Text>,
    mut nodes: Query<&mut Node>,
    mut combos: MessageWriter<SetComboOptions>,
    mut commands: Commands,
    mut drawn: Local<Option<LandView>>,
) {
    let Some(widgets) = widgets else {
        return;
    };
    if !flow.shown {
        *drawn = None;
        return;
    }
    let mut view = LandView::default();
    draw.covenant_view(&flow, &mut view);
    draw.parcel_view(&flow, &mut view);
    if drawn.as_ref() == Some(&view) {
        return;
    }
    set_text(&mut texts, widgets.region, &view.region);
    set_text(&mut texts, widgets.region_type, &view.region_type);
    set_text(&mut texts, widgets.estate, &view.estate);
    set_text(&mut texts, widgets.estate_owner, &view.estate_owner);
    set_text(&mut texts, widgets.resellable, &view.resellable);
    set_text(&mut texts, widgets.changeable, &view.changeable);
    set_display(&mut nodes, widgets.covenant_label, view.covenant_needed);
    if view.agreed {
        commands.entity(widgets.agree).insert(Checked);
    } else {
        commands.entity(widgets.agree).remove::<Checked>();
    }
    set_enabled(&mut commands, widgets.agree, view.covenant_needed);
    set_text(&mut texts, widgets.parcel, &view.parcel);
    set_text(&mut texts, widgets.size, &view.size);
    set_text(&mut texts, widgets.price, &view.price);
    set_text(&mut texts, widgets.action, &view.action);
    set_display(&mut nodes, widgets.error, view.error.is_some());
    if let Some(error) = &view.error {
        set_text(&mut texts, widgets.error, error);
    }
    set_display(&mut nodes, widgets.error_web, view.error_web);
    let steps = view.steps.clone().unwrap_or_default();
    for (entity, text) in [
        (widgets.account_action, &steps.account_action),
        (widgets.account_reason, &steps.account_reason),
        (widgets.land_use_action, &steps.land_use_action),
        (widgets.land_use_reason, &steps.land_use_reason),
        (widgets.purchase_action, &steps.purchase_action),
        (widgets.currency_reason, &steps.currency_reason),
        (widgets.currency_balance, &steps.currency_balance),
    ] {
        set_display(&mut nodes, entity, view.steps.is_some());
        set_text(&mut texts, entity, text);
    }
    set_display(
        &mut nodes,
        widgets.currency_buy,
        steps.currency_buy.is_some(),
    );
    if let Some((caption, estimate)) = &steps.currency_buy {
        set_text(&mut texts, widgets.currency_label, caption);
        set_text(&mut texts, widgets.currency_estimate, estimate);
    }
    set_display(&mut nodes, widgets.level, steps.levels.is_some());
    if let Some(levels) = &steps.levels
        && *levels != flow.levels_shown
    {
        flow.levels_shown.clone_from(levels);
        combos.write(SetComboOptions::new(widgets.level, levels.clone()));
    }
    set_display(
        &mut nodes,
        widgets.remove_contribution,
        view.remove_contribution.is_some(),
    );
    if let Some((caption, enabled)) = &view.remove_contribution {
        set_text(&mut texts, widgets.remove_contribution_label, caption);
        set_enabled(&mut commands, widgets.remove_contribution, *enabled);
        if !*enabled {
            flow.remove_contribution = false;
        }
        if flow.remove_contribution {
            commands.entity(widgets.remove_contribution).insert(Checked);
        } else {
            commands
                .entity(widgets.remove_contribution)
                .remove::<Checked>();
        }
    }
    set_enabled(&mut commands, widgets.buy, view.can_buy);
    *drawn = Some(view);
}

/// What a press reads and writes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct LandAct<'w, 's> {
    /// The facts.
    facts: LandFacts<'w, 's>,
    /// The strings.
    translator: Translator<'w>,
    /// The money symbol.
    currency: Res<'w, GridCurrency>,
    /// The language.
    locale: Option<Res<'w, UiLocale>>,
    /// The notices.
    notices: MessageWriter<'w, ShowNotification>,
    /// The wire.
    wire: MessageWriter<'w, SlCommand>,
    /// The window.
    widgets: Option<Res<'w, BuyLandWidgets>>,
    /// The windows' open state.
    panels: Query<'w, 's, &'static mut UiPanelShown>,
    /// The membership level chosen.
    combos: Query<'w, 's, &'static ComboSelection>,
    /// Avatar names, for the seller.
    avatars: Option<Res<'w, AvatarState>>,
}

impl LandAct<'_, '_> {
    /// Close the window.
    fn close(&mut self, flow: &mut BuyLandFlow) {
        flow.reset();
        if let Some(widgets) = self.widgets.as_deref() {
            set_shown(&mut self.panels, widgets.handle.root, false);
        }
    }

    /// The membership level chosen, by index.
    fn level_choice(&self) -> usize {
        self.widgets
            .as_deref()
            .and_then(|widgets| self.combos.get(widgets.level).ok())
            .map_or(0, |selection| selection.active)
    }

    /// The confirmation's action text (`startBuyPreConfirm`).
    fn action_text(&self, flow: &BuyLandFlow, prep: &LandPrep, assessment: &Assessment) -> String {
        let symbol = self.currency.symbol();
        let mut action = String::new();
        if prep.membership.upgrade {
            action.push_str(&prep.membership.action);
            action.push('\n');
            if let Some(level) = prep.membership.levels.get(self.level_choice()) {
                action.push_str(" * ");
                action.push_str(&level.description);
                action.push('\n');
            }
        }
        if prep.land_use.upgrade {
            action.push_str(&prep.land_use.action);
            action.push('\n');
        }
        if flow.currency_buy() > 0 {
            let estimate = flow
                .currency
                .estimate
                .as_ref()
                .and_then(Estimate::shown)
                .unwrap_or_default();
            action.push_str(
                &self.translator.format(
                    "buy-land-buy-for-us",
                    &TransArgs::new()
                        .text("amount", &format!("{symbol} {}", flow.currency_buy()))
                        .text("estimate", &estimate),
                ),
            );
            action.push(' ');
        }
        let seller = match flow.parcel.as_ref().map(|parcel| parcel.owner) {
            _ if assessment.is_claim => "Linden Lab".to_owned(),
            Some(OwnerKey::Agent(agent)) => self
                .avatars
                .as_deref()
                .and_then(|avatars| avatars.shown_name_of(agent))
                .map(str::to_owned)
                .unwrap_or_default(),
            Some(OwnerKey::Group(group)) => self
                .facts
                .groups
                .as_deref()
                .and_then(|groups| groups.group_name(group))
                .map(str::to_owned)
                .unwrap_or_default(),
            None => String::new(),
        };
        action.push_str(
            &self.translator.format(
                "buy-land-pay-to-for-land",
                &TransArgs::new()
                    .text("amount", &format!("{symbol} {}", assessment.price))
                    .text("seller", &seller),
            ),
        );
        action
    }

    /// Buy, after the confirmation (`runWebSitePrep`).
    fn run_prep(&mut self, flow: &mut BuyLandFlow, password: Option<String>) {
        let (Some(parcel), Some(prep)) = (flow.parcel.clone(), flow.preflight.clone()) else {
            return;
        };
        let Some(buyer) = self.facts.buyer(&parcel, flow.for_group) else {
            return;
        };
        let assessment = assess(&ParcelTerms::of(&parcel), &buyer);
        if assessment.cannot_buy.is_some() {
            return;
        }
        if needs_no_helper(&prep, flow.currency_buy()) {
            send_parcel_buy(flow, &self.facts, &mut self.wire);
            self.close(flow);
            return;
        }
        let level_id = if prep.membership.upgrade {
            prep.membership
                .levels
                .get(self.level_choice())
                .map(|level| level.id.clone())
        } else {
            None
        }
        .or_else(|| Some(NO_LEVEL_CHANGE.to_owned()));
        flow.in_flight = Some(LandCall::Buy);
        flow.processing = true;
        self.wire.write(SlCommand(Command::EconomyHelper(
            EconomyCall::BuyLandPrep {
                language: language(self.locale.as_deref()),
                billable_area: if flow.for_group {
                    0
                } else {
                    i32::try_from(assessment.billable_area).unwrap_or(i32::MAX)
                },
                currency_buy: flow.currency.amount.max(0),
                level_id,
                estimated_cost: flow
                    .currency
                    .estimate
                    .as_ref()
                    .and_then(|estimate| estimate.usd_cents),
                estimated_local_cost: flow
                    .currency
                    .estimate
                    .as_ref()
                    .and_then(|estimate| estimate.local.clone()),
                confirm: Some(prep.confirm.clone()),
                password: password.filter(|password| !password.is_empty()),
            },
        )));
    }
}

/// Act on Purchase, Cancel and Go to website.
fn handle_land_presses(
    mut presses: MessageReader<BuyLandPress>,
    mut flow: ResMut<BuyLandFlow>,
    mut act: LandAct,
) {
    for press in presses.read() {
        if !flow.shown {
            continue;
        }
        match press {
            BuyLandPress::Cancel => {
                if flow.in_flight.is_some() {
                    act.notices.write(ShowNotification::new(CANNOT_CLOSE));
                } else {
                    act.close(&mut flow);
                }
            }
            BuyLandPress::ErrorWeb => {
                let uri = flow
                    .error
                    .as_ref()
                    .map(|failure| failure.error_uri.clone())
                    .unwrap_or_default();
                match ExternalUrl::parse(&uri) {
                    Ok(url) => open_in_system_browser(&url),
                    Err(error) => {
                        warn!("buy land: the helper's page {uri} cannot be opened: {error}");
                    }
                }
                act.close(&mut flow);
            }
            BuyLandPress::Buy => {
                let (Some(parcel), Some(prep)) = (flow.parcel.clone(), flow.preflight.clone())
                else {
                    continue;
                };
                let Some(buyer) = act.facts.buyer(&parcel, flow.for_group) else {
                    continue;
                };
                let assessment = assess(&ParcelTerms::of(&parcel), &buyer);
                let final_balance =
                    final_balance(buyer.balance, flow.currency_buy(), assessment.price);
                if assessment.cannot_buy.is_some()
                    || flow.error.is_some()
                    || flow.in_flight.is_some()
                    || !flow.currency_settled()
                    || flow.processing
                    || final_balance < 0
                    || !flow.agreed()
                {
                    continue;
                }
                let action = act.action_text(&flow, &prep, &assessment);
                match prep.confirm.as_str() {
                    "click" => {
                        flow.awaiting_confirm = true;
                        act.notices.write(
                            ShowNotification::new(CONFIRM_PURCHASE.name()).arg("ACTION", action),
                        );
                    }
                    "password" => {
                        flow.awaiting_confirm = true;
                        act.notices.write(
                            ShowNotification::new(CONFIRM_PURCHASE_PASSWORD.name())
                                .arg("ACTION", action),
                        );
                    }
                    _none => act.run_prep(&mut flow, None),
                }
            }
        }
    }
}

/// The confirmations' answers.
fn answer_land_confirmations(
    mut responses: MessageReader<NotificationResponse>,
    mut flow: ResMut<BuyLandFlow>,
    mut act: LandAct,
) {
    for response in responses.read() {
        if !(response.is_for(CONFIRM_PURCHASE) || response.is_for(CONFIRM_PURCHASE_PASSWORD))
            || !std::mem::take(&mut flow.awaiting_confirm)
            || !flow.shown
        {
            continue;
        }
        if response.answer(CONFIRM_PURCHASE) == Some(OkCancel::Ok) {
            act.run_prep(&mut flow, None);
        } else if response.answer(CONFIRM_PURCHASE_PASSWORD)
            == Some(ConfirmPurchaseCancel::ConfirmPurchase)
        {
            act.run_prep(&mut flow, response.input.clone());
        }
    }
}

/// A close while the helper is asked is refused (`canClose`); any other
/// close forgets the purchase.
fn guard_land_close(
    mut flow: ResMut<BuyLandFlow>,
    widgets: Option<Res<BuyLandWidgets>>,
    mut panels: Query<&mut UiPanelShown>,
    mut notices: MessageWriter<ShowNotification>,
) {
    let Some(widgets) = widgets else {
        return;
    };
    if !flow.shown || panels.get(widgets.handle.root).is_ok_and(|shown| shown.0) {
        return;
    }
    if flow.in_flight.is_some() {
        set_shown(&mut panels, widgets.handle.root, true);
        notices.write(ShowNotification::new(CANNOT_CLOSE));
    } else {
        flow.reset();
    }
}

// ---------------------------------------------------------------------------
// The window
// ---------------------------------------------------------------------------

/// The window's [`FloaterSpec`] (`floater_buy_land.xml`: 740 × 484, not
/// minimizable).
#[must_use]
pub fn buy_land_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: BUY_LAND_FLOATER_ID,
        title: "Buy Land".to_owned(),
        position: Vec2::new(260.0, 120.0),
        default_size: Some(Vec2::new(740.0, 484.0)),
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

/// Startup: the window.
fn spawn_buy_land_window(mut commands: Commands, root: Res<UiRoot>) {
    let handle = spawn_floater(&mut commands, root.0, buy_land_floater_spec());
    commands
        .entity(handle.title_text)
        .insert(Translated::new("buy-land-title"));
    let widgets = spawn_buy_land_content(&mut commands, handle, FONT_SIZE, true);
    commands.insert_resource(widgets);
}

/// A wrapped text line.
fn spawn_line(
    commands: &mut Commands,
    parent: Entity,
    text: &str,
    translate: bool,
    font_size: f32,
    name: &'static str,
) -> Entity {
    let line = spawn_text(commands, parent, text, translate, font_size, name);
    commands.entity(line).insert(Node {
        max_width: Val::Percent(100.0),
        ..default()
    });
    line
}

/// Spawn the window's controls. Shared with its specimen; `translate` is
/// false there.
#[expect(
    clippy::too_many_lines,
    reason = "one spawn per control of the reference's two-pane layout"
)]
fn spawn_buy_land_content(
    commands: &mut Commands,
    handle: FloaterHandle,
    font_size: f32,
    translate: bool,
) -> BuyLandWidgets {
    let pick = |key: &str, literal: &str| -> String {
        if translate {
            key.to_owned()
        } else {
            literal.to_owned()
        }
    };
    let panes = commands
        .spawn((
            Node {
                width: Val::Px(730.0),
                padding: UiRect::all(Val::Px(8.0)),
                align_items: AlignItems::FlexStart,
                ..row(Val::Px(12.0))
            },
            Name::new("buy-land-panes"),
            ChildOf(handle.content),
        ))
        .id();
    let left = commands
        .spawn((
            Node {
                width: Val::Px(290.0),
                ..column(Val::Px(4.0))
            },
            Name::new("buy-land-covenant-pane"),
            ChildOf(panes),
        ))
        .id();
    let right = commands
        .spawn((
            Node {
                width: Val::Px(410.0),
                ..column(Val::Px(5.0))
            },
            Name::new("buy-land-purchase-pane"),
            ChildOf(panes),
        ))
        .id();
    let literal = |text: &str| {
        if translate {
            String::new()
        } else {
            text.to_owned()
        }
    };
    let region = spawn_line(
        commands,
        left,
        &literal("Region: Sandbox (General)"),
        false,
        font_size,
        "buy-land-region",
    );
    let region_type = spawn_line(
        commands,
        left,
        &literal("Type: Mainland / Homestead"),
        false,
        font_size,
        "buy-land-region-type",
    );
    let estate = spawn_line(
        commands,
        left,
        &literal("Estate: Mainland"),
        false,
        font_size,
        "buy-land-estate",
    );
    let estate_owner = spawn_line(
        commands,
        left,
        &literal("Estate Owner: Governor Linden"),
        false,
        font_size,
        "buy-land-estate-owner",
    );
    spawn_line(
        commands,
        left,
        &pick("buy-land-purchased-land", "Purchased land in this region:"),
        translate,
        font_size,
        "buy-land-purchased-land",
    );
    let resellable = spawn_line(
        commands,
        left,
        &literal("May be resold."),
        false,
        font_size,
        "buy-land-resellable",
    );
    let changeable = spawn_line(
        commands,
        left,
        &literal("May be joined or subdivided."),
        false,
        font_size,
        "buy-land-changeable",
    );
    let covenant_label = spawn_line(
        commands,
        left,
        &pick(
            "buy-land-covenant-text",
            "You must agree to the Estate Covenant:",
        ),
        translate,
        font_size,
        "buy-land-covenant-label",
    );
    let covenant_field = spawn_text_input(
        commands,
        left,
        &TextInputSpec {
            initial: if translate {
                String::new()
            } else {
                "No building above 50 m.".to_owned()
            },
            tab_index: 0,
            font_size,
            visible_lines: 12.0,
            read_only: true,
            name_key: Some("buy-land-covenant-name"),
            ..TextInputSpec::new("buy-land-covenant", TextInputKind::Multiline)
        },
    );
    let agree = spawn_checkbox(
        commands,
        left,
        &CheckboxSpec {
            element: "buy-land-agree",
            label: pick("buy-land-agree", "I Agree to the Covenant Defined Above."),
            tab_index: 1,
            font_size,
            translate_label: translate,
        },
    )
    .checkbox;
    commands.entity(agree).observe(
        |change: On<ValueChange<bool>>, flow: Option<ResMut<BuyLandFlow>>| {
            if let Some(mut flow) = flow {
                flow.agrees = change.value;
            }
        },
    );
    let parcel = spawn_line(
        commands,
        right,
        &literal("Sandbox 128,128"),
        false,
        font_size,
        "buy-land-parcel",
    );
    let size = spawn_line(
        commands,
        right,
        &literal("1024 m² supports 351 objects"),
        false,
        font_size,
        "buy-land-size",
    );
    let price = spawn_line(
        commands,
        right,
        &literal("L$ 1500 (L$ 1.5/m²) sold with objects"),
        false,
        font_size,
        "buy-land-price",
    );
    let action = spawn_line(
        commands,
        right,
        &literal("Buying this land will:"),
        false,
        font_size + 1.0,
        "buy-land-action",
    );
    let error = spawn_line(commands, right, "", false, font_size, "buy-land-error");
    let error_web = spawn_land_button(
        commands,
        right,
        if translate {
            UiLabel::key("buy-land-error-web")
        } else {
            UiLabel::Literal("Go to website".to_owned())
        },
        "buy-land-button:error-web",
        BuyLandPress::ErrorWeb,
        2,
        font_size,
    );
    let account_action = spawn_line(
        commands,
        right,
        &literal("Your account can own land."),
        false,
        font_size,
        "buy-land-account-action",
    );
    let account_reason = spawn_line(
        commands,
        right,
        "",
        false,
        font_size,
        "buy-land-account-reason",
    );
    let level = spawn_named_combo(
        commands,
        right,
        &ComboSpec {
            element: "buy-land-level",
            labels: &[String::new()],
            active: 0,
            tab_index: 3,
            font_size,
            translate_labels: false,
        },
        "buy-land-level-name",
    );
    let land_use_action = spawn_line(
        commands,
        right,
        "",
        false,
        font_size,
        "buy-land-land-use-action",
    );
    let land_use_reason = spawn_line(
        commands,
        right,
        &literal("You hold 512 m² of land. This parcel is 1024 m²"),
        false,
        font_size,
        "buy-land-land-use-reason",
    );
    let purchase_action = spawn_line(
        commands,
        right,
        &literal("Pay L$ 1500 to Resident for this land"),
        false,
        font_size,
        "buy-land-purchase-action",
    );
    let currency_reason = spawn_line(
        commands,
        right,
        &literal("You have only L$ 1000, and need L$ 500 more."),
        false,
        font_size,
        "buy-land-currency-reason",
    );
    // Buy additional L$ [amount] for approx. …: the amount may be typed, and
    // is quoted by the helper as Buy L$'s is (`currency_action`,
    // `currency_amt`, `currency_est`).
    let currency_buy = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                max_width: Val::Percent(100.0),
                ..row(Val::Px(6.0))
            },
            Name::new("buy-land-currency-buy"),
            ChildOf(right),
        ))
        .id();
    let currency_label = spawn_text(
        commands,
        currency_buy,
        &literal("Buy additional L$"),
        false,
        font_size,
        "buy-land-currency-action",
    );
    let currency_amount = spawn_text_input(
        commands,
        currency_buy,
        &TextInputSpec {
            initial: literal("500"),
            tab_index: 4,
            font_size,
            width_glyphs: 8.0,
            max_characters: Some(AMOUNT_MAX_CHARACTERS),
            name_key: Some("buy-land-currency-amount-name"),
            ..TextInputSpec::new(
                "buy-land-currency-amount",
                TextInputKind::NonNegativeInteger,
            )
        },
    );
    let currency_estimate = spawn_line(
        commands,
        currency_buy,
        &literal("for approx. US$ 2.00"),
        false,
        font_size,
        "buy-land-currency-estimate",
    );
    commands.entity(currency_estimate).insert(Node {
        flex_shrink: 1.0,
        min_width: Val::Px(0.0),
        ..default()
    });
    let currency_balance = spawn_line(
        commands,
        right,
        &literal("After the purchase, you will have L$ 0 left."),
        false,
        font_size,
        "buy-land-currency-balance",
    );
    let remove = spawn_checkbox(
        commands,
        right,
        &CheckboxSpec {
            element: "buy-land-remove-contribution",
            label: if translate {
                String::new()
            } else {
                "Remove 931 m² of contribution from group.".to_owned()
            },
            tab_index: 5,
            font_size,
            translate_label: false,
        },
    );
    commands.entity(remove.checkbox).observe(
        |change: On<ValueChange<bool>>, flow: Option<ResMut<BuyLandFlow>>| {
            if let Some(mut flow) = flow {
                flow.remove_contribution = change.value;
            }
        },
    );
    let buttons = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                justify_content: JustifyContent::FlexEnd,
                ..row(Val::Px(6.0))
            },
            Name::new("buy-land-buttons"),
            ChildOf(right),
        ))
        .id();
    let buy = spawn_land_button(
        commands,
        buttons,
        if translate {
            UiLabel::key("buy-land-purchase")
        } else {
            UiLabel::Literal("Purchase".to_owned())
        },
        "buy-land-button:purchase",
        BuyLandPress::Buy,
        6,
        font_size,
    );
    spawn_land_button(
        commands,
        buttons,
        if translate {
            UiLabel::key("buy-land-cancel")
        } else {
            UiLabel::Literal("Cancel".to_owned())
        },
        "buy-land-button:cancel",
        BuyLandPress::Cancel,
        7,
        font_size,
    );
    BuyLandWidgets {
        handle,
        region,
        region_type,
        estate,
        estate_owner,
        resellable,
        changeable,
        covenant_label,
        covenant_field,
        agree,
        parcel,
        size,
        price,
        action,
        error,
        error_web,
        account_action,
        account_reason,
        level,
        land_use_action,
        land_use_reason,
        purchase_action,
        currency_reason,
        currency_buy,
        currency_amount,
        currency_label,
        currency_estimate,
        currency_balance,
        remove_contribution: remove.checkbox,
        remove_contribution_label: remove.label,
        buy,
    }
}

/// A window button that writes `press`.
fn spawn_land_button(
    commands: &mut Commands,
    parent: Entity,
    label: UiLabel,
    name: &'static str,
    press: BuyLandPress,
    tab_index: i32,
    font_size: f32,
) -> Entity {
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
        move |_activate: On<Activate>, presses: Option<ResMut<Messages<BuyLandPress>>>| {
            // Absent only in the gallery, whose specimen buys nothing.
            if let Some(mut presses) = presses {
                presses.write(press);
            } else {
                warn!("buy land: no purchase flow to take the press");
            }
        },
    );
    spawned.button
}

/// The window's specimen: a parcel for sale with the steps shown.
pub fn spawn_buy_land_specimen(commands: &mut Commands, parent: Entity, cx: ElementCx) -> Entity {
    spawn_buy_land_content(commands, specimen_handle(parent), cx.font_size, false);
    parent
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::Uuid;

    /// The buyer.
    fn me() -> AgentKey {
        AgentKey::from(Uuid::from_u128(1))
    }

    /// Someone else.
    fn seller() -> AgentKey {
        AgentKey::from(Uuid::from_u128(2))
    }

    /// The buyer's facts with `balance`.
    fn facts(balance: i64) -> BuyerFacts {
        BuyerFacts {
            agent: me(),
            active_group: None,
            for_group: false,
            can_deed_for_active_group: false,
            authorized_group_powers: false,
            balance,
            billable_factor: 1.0,
            max_tasks: Some(15_000),
            claim_price_per_meter: 1,
        }
    }

    /// A 1024 m² parcel the seller offers at `price`.
    fn offered(price: u64) -> ParcelTerms {
        ParcelTerms {
            owner: OwnerKey::Agent(seller()),
            area: 1024,
            max_prims: 351,
            prim_bonus: 1.0,
            for_sale: true,
            sell_with_objects: true,
            sale_price: Some(price),
            auth_buyer: None,
        }
    }

    /// A claim of public land costs the region's price per metre.
    #[test]
    fn public_land_is_claimed_at_the_metre_price() {
        let public = ParcelTerms {
            owner: OwnerKey::Agent(AgentKey::from(Uuid::nil())),
            for_sale: false,
            ..offered(0)
        };
        let assessment = assess(&public, &facts(0));
        assert!(assessment.is_claim);
        assert_eq!(assessment.price, 1024);
        assert_eq!(assessment.cannot_buy, None);
        let empty = ParcelTerms { area: 0, ..public };
        assert_eq!(
            assess(&empty, &facts(0)).cannot_buy,
            Some(CannotBuy::NoPublicLand)
        );
    }

    /// A parcel for sale at a price is bought, with the L$ it is short by.
    #[test]
    fn a_parcel_for_sale_may_be_bought() {
        let assessment = assess(&offered(1500), &facts(1000));
        assert_eq!(assessment.cannot_buy, None);
        assert_eq!(assessment.price, 1500);
        assert_eq!(assessment.cash_buy, 500);
        assert_eq!(assessment.supported_objects, 351);
        assert!(assessment.sold_with_objects);
    }

    /// The refusals, in the reference's order.
    #[test]
    fn the_refusals_follow_the_reference() {
        let mut not_for_sale = offered(1500);
        not_for_sale.for_sale = false;
        assert_eq!(
            assess(&not_for_sale, &facts(0)).cannot_buy,
            Some(CannotBuy::NotForSale)
        );
        assert_eq!(
            assess(&offered(0), &facts(0)).cannot_buy,
            Some(CannotBuy::NotForSale),
            "a free parcel is for sale only to a named buyer"
        );
        let mut mine = offered(10);
        mine.owner = OwnerKey::Agent(me());
        assert_eq!(
            assess(&mine, &facts(0)).cannot_buy,
            Some(CannotBuy::YouAlreadyOwn)
        );
        let mut to_other = offered(10);
        to_other.auth_buyer = Some(AgentKey::from(Uuid::from_u128(3)));
        assert_eq!(
            assess(&to_other, &facts(0)).cannot_buy,
            Some(CannotBuy::SetToSellToOther)
        );
        assert_eq!(
            assess(
                &to_other,
                &BuyerFacts {
                    authorized_group_powers: true,
                    ..facts(0)
                }
            )
            .cannot_buy,
            None,
            "a sale to a group whose land powers the agent holds"
        );
        let mut free_to_me = offered(0);
        free_to_me.auth_buyer = Some(me());
        assert_eq!(assess(&free_to_me, &facts(0)).cannot_buy, None);
        assert_eq!(
            assess(
                &offered(10),
                &BuyerFacts {
                    for_group: true,
                    ..facts(0)
                }
            )
            .cannot_buy,
            Some(CannotBuy::NoGroupPermission)
        );
    }

    /// The billable area follows the region's factor, and the contribution
    /// that covers it is the reference's ceiling over 1.1.
    #[test]
    fn premium_land_bills_more() {
        let assessment = assess(
            &offered(10),
            &BuyerFacts {
                billable_factor: 1.5,
                ..facts(100)
            },
        );
        assert_eq!(assessment.billable_area, 1536);
        assert_eq!(minimum_contribution(1024), 931);
        assert_eq!(minimum_contribution(0), 0);
    }

    /// No upgrade, nothing to buy and no password: the ParcelBuy alone.
    #[test]
    fn a_plain_purchase_needs_no_helper() {
        let prep = LandPrep {
            confirm: "click".to_owned(),
            ..LandPrep::default()
        };
        assert!(needs_no_helper(&prep, 0));
        assert!(!needs_no_helper(&prep, 5));
        assert!(!needs_no_helper(
            &LandPrep {
                confirm: "password".to_owned(),
                ..LandPrep::default()
            },
            0
        ));
    }

    /// The shortfall is offered with the preflight's estimate until the buyer
    /// types an amount, which then waits for its own quote; a typed amount is
    /// not overwritten by a later shortfall.
    #[test]
    fn the_amount_to_buy_is_the_shortfall_until_typed() {
        let mut flow = BuyLandFlow {
            preflight: Some(LandPrep {
                estimated_cost: Some(200),
                ..LandPrep::default()
            }),
            ..BuyLandFlow::default()
        };
        flow.offer_shortfall(500);
        assert_eq!(flow.currency_buy(), 500);
        assert!(flow.currency_settled(), "the preflight's estimate stands");
        assert_eq!(
            flow.currency.estimate.as_ref().and_then(Estimate::shown),
            Some("US$ 2.00".to_owned())
        );
        assert_eq!(flow.fill_amount.as_deref(), Some("500"));
        flow.fill_amount = None;
        flow.currency.typed(800, 10.0);
        assert!(!flow.currency_settled(), "a typed amount is quoted first");
        assert!(!flow.currency.quote_due(11.0));
        assert!(flow.currency.quote_due(12.5));
        flow.offer_shortfall(500);
        assert_eq!(flow.currency_buy(), 800, "the typed amount stays");
        assert_eq!(final_balance(1000, flow.currency_buy(), 1500), 300);
        assert_eq!(amount_text(0), "");
    }
}
