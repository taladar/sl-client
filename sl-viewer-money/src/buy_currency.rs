//! **Buy L$**: the reference's two currency windows and the routing in front
//! of them (`llbuycurrencyhtml.cpp`, `llfloaterbuycurrency.cpp`,
//! `llfloaterbuycurrencyhtml.cpp`, `llcurrencyuimanager.cpp`).
//!
//! A request ([`OpenBuyCurrency`]: the status bar's *BUY L$*, Avatar ▸ Buy L$,
//! a payment or purchase the balance does not cover) is routed as the reference
//! routes it ([`route`]):
//!
//! - On an OpenSim grid, with `BuyCurrencyHTML` off, without the web engine,
//!   or when Second Life's packs page answered `501`, the **legacy window**:
//!   on Second Life only once the agent's profile shows payment info on file
//!   (`LLFetchAvatarPaymentInfo`), else the payment-method page opens in the
//!   system browser.
//! - Otherwise the **packs page** (`BuyCurrencyPacksURL`, with the shortfall)
//!   in an embedded browser: straight away when the add-payment probe answered
//!   `200`, else after the same payment-info check. A page that fails to load
//!   falls back to the legacy window with the same target; reaching a
//!   `done=success` address or closing the window asks for the balance.
//!
//! The legacy window talks to the grid's economy helper (`currency.php`,
//! [`EconomyCall`]): two seconds after the amount last changed it asks for a
//! quote, shows the estimate, and **Buy now** confirms as the quote's
//! `confirm` token says (`ConfirmPurchase`, `ConfirmPurchasePassword`, or not
//! at all) before buying. A success says `BuyLindenDollarSuccess` and closes;
//! a failure says `CouldNotBuyCurrency` (on OpenSim `CouldNotBuyCurrencyOS`,
//! whose OK opens the helper's page) and closes.
//!
//! A region whose `OpenSimExtras` name a currency helper other than the last
//! one raises `CurrencyURIOverrideReceived` (Firestorm's
//! `LFSimFeatureHandler`) unless it is the grid's own; the session already
//! prefers that helper.
//!
//! # Where we depart from the reference, on purpose
//!
//! - **The grid's own helper is no third party.** Stock OpenSim names its
//!   grid's `economy` helper as every region's `currency-base-uri`, which the
//!   reference announces as a third-party portal on each login. Here the
//!   grid's `get_grid_info` is read (off the main thread) and only a helper
//!   other than its `economy` entry, or than the login address where it has
//!   none, raises the notice.
//! - **No `secondlife:///app/buycurrencyhtml/…` links.** The packs page's
//!   close and open-legacy links are not routed; the window's own close
//!   button and the load-failure fallback cover both.
//! - **A page that fails is told by its load error**, not by an HTTP status
//!   of 400 or more, which the embedded engine does not report.
//! - **No payment and currency links** in the legacy window; the exchange
//!   rate note is shown where the reference shows both.
//!
//! Reference (Firestorm, read-only): `llbuycurrencyhtml.cpp`,
//! `llfloaterbuycurrency.cpp`, `llfloaterbuycurrencyhtml.cpp`,
//! `llcurrencyuimanager.cpp`, `llconfirmationmanager.cpp`,
//! `floater_buy_currency.xml`, `floater_buy_currency_html.xml`.

use std::sync::{Arc, Mutex, PoisonError};

use bevy::prelude::*;
use bevy::text::{EditableText, FontCx, LayoutCx};
use bevy::ui_widgets::Activate;
use sl_client_bevy::{
    Command, CurrencyQuote, EconomyCall, EconomyReply, HelperFailure, HelperOutcome, SlCommand,
    SlEvent, SlIdentity, SlSessionEvent,
};
use sl_settings::SettingValue;
use sl_viewer_intents::{CurrencyShortfall, OpenBuyCurrency};
use sl_viewer_kit::agent_balance::AgentBalance;
use sl_viewer_kit::grid_currency::GridCurrency;
use sl_viewer_media::browser_widget::{
    BrowserView, BrowserViewSpec, SurfaceTrust, ValidatedMediaUrl, spawn_browser_view,
};
use sl_viewer_media::media_engine::{MediaEngine, MediaSurfaces};
use sl_viewer_notifications::{
    ConfirmPurchaseCancel, NotificationResponse, OkCancel, ShowNotification, TemplateRef,
};
use sl_viewer_platform::system_browser::{ExternalUrl, open_in_system_browser};
use sl_viewer_settings::ViewerSettings;
use sl_viewer_ui_core::i18n::{TransArgs, Translated, Translator, UiLocale};
use sl_viewer_ui_core::skin_palette::SkinPalette;
use sl_viewer_ui_core::ui::{UiPanelShown, UiRoot, UiScaffoldSystems, column, row};
use sl_viewer_ui_core::ui_element::ElementCx;
use sl_viewer_ui_core::ui_spawn::{self, ButtonKind, ButtonSpec, UiLabel};
use sl_viewer_ui_core::ui_text::set_editor_text;
use sl_viewer_ui_widgets::floater::{
    FloaterCaps, FloaterCommand, FloaterHandle, FloaterOp, FloaterSpec, spawn_floater,
};
use sl_viewer_ui_widgets::ui_text_input::{TextInputKind, TextInputSpec, spawn_text_input};

use crate::pay::{set_display, set_enabled, set_shown, set_text, spawn_text, specimen_handle};

/// The legacy Buy L$ window's stable id (`floater_buy_currency.xml`).
pub const BUY_CURRENCY_FLOATER_ID: &str = "buy-currency";

/// The packs page window's stable id (`floater_buy_currency_html.xml`).
pub const BUY_CURRENCY_HTML_FLOATER_ID: &str = "buy-currency-html";

/// Whether Second Life's packs page is used (the reference's, on).
pub const SETTING_BUY_CURRENCY_HTML: &str = "BuyCurrencyHTML";

/// The packs page (`[LANGUAGE]`, `[SHORTFALL]` substituted).
pub const SETTING_PACKS_URL: &str = "BuyCurrencyPacksURL";

/// The probe that says the packs page takes residents without payment info.
pub const SETTING_ADD_PAYMENT_URL: &str = "BuyCurrencyAddPaymentURL";

/// The page that adds a payment method.
pub const SETTING_PAYMENT_METHOD_URL: &str = "PaymentMethodURL";

/// The reference's packs page.
const DEFAULT_PACKS_URL: &str =
    "https://accounts.secondlife.com/packs/floater?lang=[LANGUAGE]&shortfall=[SHORTFALL]";

/// The reference's add-payment probe.
const DEFAULT_ADD_PAYMENT_URL: &str =
    "https://accounts.secondlife.com/packs/floater/add-payment-enabled";

/// The reference's payment-method page.
const DEFAULT_PAYMENT_METHOD_URL: &str =
    "https://secondlife.com/my/lindex/buy.php?associate_for_viewer=1";

/// The settings section the currency settings are kept under.
const MONEY_SECTION: &[&str] = &["money"];

/// The seconds after the last change of the amount before a quote is asked
/// (`CURRENCY_ESTIMATE_FREQUENCY`).
pub const ESTIMATE_DELAY_SECONDS: f64 = 2.0;

/// The profile-flags bit for "payment info on file" (`AVATAR_IDENTIFIED`).
const FLAG_IDENTIFIED: u32 = 1 << 2;

/// The profile-flags bit for "payment info used" (`AVATAR_TRANSACTED`).
const FLAG_TRANSACTED: u32 = 1 << 3;

/// The windows' text size, in logical pixels.
const FONT_SIZE: f32 = 13.0;

/// The longest amount the field takes (Buy Land's too).
pub(crate) const AMOUNT_MAX_CHARACTERS: usize = 9;

/// The confirmation of a `click` quote.
const CONFIRM_PURCHASE: TemplateRef<OkCancel> = TemplateRef::new("ConfirmPurchase");

/// The confirmation of a `password` quote.
const CONFIRM_PURCHASE_PASSWORD: TemplateRef<ConfirmPurchaseCancel> =
    TemplateRef::new("ConfirmPurchasePassword");

/// A failed currency call on Second Life.
const COULD_NOT_BUY_CURRENCY: &str = "CouldNotBuyCurrency";

/// A failed currency call on OpenSim, offering the helper's page.
const COULD_NOT_BUY_CURRENCY_OS: TemplateRef<OkCancel> = TemplateRef::new("CouldNotBuyCurrencyOS");

/// A purchase made.
const BUY_LINDEN_DOLLAR_SUCCESS: &str = "BuyLindenDollarSuccess";

/// The notice a region's own currency helper raises.
const CURRENCY_URI_OVERRIDE: &str = "CurrencyURIOverrideReceived";

// ---------------------------------------------------------------------------
// The rules, pure
// ---------------------------------------------------------------------------

/// Where a request to buy L$ goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuyRoute {
    /// The legacy window, straight away (OpenSim).
    Legacy,
    /// The legacy window once payment info on file is confirmed (Second
    /// Life).
    LegacyAfterPaymentCheck,
    /// The packs page, straight away.
    Html,
    /// The packs page once payment info on file is confirmed.
    HtmlAfterPaymentCheck,
}

/// What the routing knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the reference's routing reads five independent flags"
)]
pub struct RouteFacts {
    /// Whether the grid is an OpenSim one.
    pub opensim: bool,
    /// The `BuyCurrencyHTML` setting.
    pub html_setting: bool,
    /// Whether the packs page did not answer `501`.
    pub web_floater_enabled: bool,
    /// Whether the add-payment probe answered `200`.
    pub add_payment_enabled: bool,
    /// Whether the web engine runs.
    pub web_engine: bool,
}

/// Route a request (`LLBuyCurrencyHTML::routeCurrencyRequest`, and
/// `LLFloaterBuyCurrency::buyCurrency`'s OpenSim branch).
#[must_use]
pub const fn route(facts: RouteFacts) -> BuyRoute {
    if facts.opensim {
        return BuyRoute::Legacy;
    }
    if !facts.html_setting || !facts.web_floater_enabled || !facts.web_engine {
        return BuyRoute::LegacyAfterPaymentCheck;
    }
    if facts.add_payment_enabled {
        BuyRoute::Html
    } else {
        BuyRoute::HtmlAfterPaymentCheck
    }
}

/// Whether a profile shows payment info on file
/// (`LLAvatarPropertiesProcessor::hasPaymentInfoOnFile`): a caption (a
/// special account), or the identified or transacted flag.
#[must_use]
pub const fn has_payment_info(caption: &str, flags: u32) -> bool {
    !caption.is_empty() || flags & (FLAG_IDENTIFIED | FLAG_TRANSACTED) != 0
}

/// The packs page for a shortfall (`LLFloaterBuyCurrencyHTML::buildURL`):
/// the language substituted, the shortfall too when there is one, and the
/// `&shortfall=[SHORTFALL]` part dropped when there is none.
#[must_use]
pub fn packs_url(template: &str, language: &str, shortfall: i64) -> String {
    let with_language = template.replace("[LANGUAGE]", language);
    if shortfall > 0 {
        with_language.replace("[SHORTFALL]", &shortfall.to_string())
    } else {
        with_language.replace("&shortfall=[SHORTFALL]", "")
    }
}

/// What a page address tells the packs window: a finished purchase.
#[must_use]
pub fn purchase_done(url: &str) -> bool {
    url.contains("done=success")
}

/// The L$ still missing for a target (`LLFloaterBuyCurrencyUI::target`).
#[must_use]
pub fn required_amount(price: i64, balance: i64) -> i64 {
    price.saturating_sub(balance).max(0)
}

/// A quote's estimate.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Estimate {
    /// The US-cent estimate (`estimatedCost`).
    pub usd_cents: Option<i32>,
    /// The local-currency estimate (`estimatedLocalCost`), already formatted.
    pub local: Option<String>,
}

impl Estimate {
    /// The estimate as shown (`getLocalEstimate`): the local text, else the
    /// US dollars as `US$ 1.99`.
    #[must_use]
    pub fn shown(&self) -> Option<String> {
        if let Some(local) = &self.local {
            return Some(local.clone());
        }
        self.usd_cents.map(|cents| {
            let dollars = cents / 100;
            let rest = (cents % 100).abs();
            format!("US$ {dollars}.{rest:02}")
        })
    }
}

/// What a helper call is in flight for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InFlight {
    /// A quote.
    Quote,
    /// A purchase.
    Buy,
}

/// The legacy window's currency state (`LLCurrencyUIManager::Impl`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CurrencyState {
    /// The L$ to buy (`mUserCurrencyBuy`).
    pub amount: i32,
    /// Whether the user typed it (a quote does not overwrite it then).
    pub user_entered: bool,
    /// Whether the amount changed since the last quote.
    pub changed: bool,
    /// When the amount last changed, in seconds.
    pub changed_at: f64,
    /// The estimate, once quoted.
    pub estimate: Option<Estimate>,
    /// The quote's confirm token.
    pub confirm: String,
    /// The call in flight.
    pub in_flight: Option<InFlight>,
}

impl CurrencyState {
    /// Set the amount from outside (`setAmount`): not typed, quoted again.
    pub const fn set_amount(&mut self, amount: i32, now: f64) {
        self.amount = amount;
        self.user_entered = false;
        self.changed = true;
        self.changed_at = now;
    }

    /// The user typed `value` (`currencyKey`).
    pub fn typed(&mut self, value: i32, now: f64) {
        self.user_entered = true;
        self.changed_at = now;
        if self.amount == value {
            return;
        }
        self.amount = value;
        self.estimate = None;
        self.changed = true;
    }

    /// Whether a quote is due now (`considerUpdateCurrency`); when it is, the
    /// state moves on as if it were asked: for an amount of zero the estimate
    /// is the zero one at once and `false` is returned, nothing to ask.
    pub fn quote_due(&mut self, now: f64) -> bool {
        if !self.changed
            || self.in_flight.is_some()
            || now - self.changed_at < ESTIMATE_DELAY_SECONDS
        {
            return false;
        }
        self.changed = false;
        self.estimate = None;
        if self.amount == 0 {
            self.estimate = Some(Estimate::default());
            return false;
        }
        self.in_flight = Some(InFlight::Quote);
        true
    }

    /// Fold a quote in (`finishCurrencyInfo`).
    pub fn quoted(&mut self, quote: &CurrencyQuote) {
        self.in_flight = None;
        self.estimate = Some(Estimate {
            usd_cents: quote.estimated_cost,
            local: quote.estimated_local_cost.clone(),
        });
        if quote.currency_buy != self.amount {
            self.amount = quote.currency_buy;
            self.user_entered = false;
        }
        self.confirm.clone_from(&quote.confirm);
    }

    /// Whether **Buy now** may be pressed (`canBuy`).
    #[must_use]
    pub const fn can_buy(&self) -> bool {
        self.in_flight.is_none() && self.estimate.is_some() && self.amount > 0
    }

    /// Whether a purchase is in flight (`buying`).
    #[must_use]
    pub fn buying(&self) -> bool {
        self.in_flight == Some(InFlight::Buy)
    }

    /// The purchase call for the quote shown, with `password` when the
    /// confirmation asked for one (`startCurrencyBuy`); the estimate is
    /// cleared as the reference clears it.
    pub fn buy_call(&mut self, language: &str, password: Option<String>) -> EconomyCall {
        let estimate = self.estimate.take().unwrap_or_default();
        self.changed = false;
        self.in_flight = Some(InFlight::Buy);
        EconomyCall::BuyCurrency {
            language: language.to_owned(),
            amount: self.amount,
            confirm: self.confirm.clone(),
            estimated_cost: estimate.usd_cents,
            estimated_local_cost: estimate.local,
            password: password.filter(|password| !password.is_empty()),
        }
    }
}

/// How **Buy now** is confirmed (`LLConfirmationManager::confirm`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirmation {
    /// `ConfirmPurchase`.
    Click,
    /// `ConfirmPurchasePassword`.
    Password,
    /// Not at all.
    None,
}

/// The confirmation a quote's token asks.
#[must_use]
pub fn confirmation_for(token: &str) -> Confirmation {
    match token {
        "click" => Confirmation::Click,
        "password" => Confirmation::Password,
        _ => Confirmation::None,
    }
}

// ---------------------------------------------------------------------------
// The state
// ---------------------------------------------------------------------------

/// What the Second Life probes found (`checkFeatureFlag`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct ProbeAnswer {
    /// The packs page did not answer `501`.
    web_floater_enabled: bool,
    /// The add-payment probe answered `200`.
    add_payment_enabled: bool,
}

/// The routing's state.
#[derive(Resource, Debug, Default)]
pub struct BuyCurrencyRouting {
    /// The probes' answer once it came.
    probed: Option<ProbeAnswer>,
    /// Where the probe thread leaves its answer.
    probe_slot: Option<Arc<Mutex<Option<ProbeAnswer>>>>,
    /// A request waiting for the agent's profile: the target and whether it
    /// goes to the packs page.
    awaiting_payment_info: Option<(Option<CurrencyShortfall>, bool)>,
    /// The last region's own currency helper (`currency-base-uri`), the
    /// reference's `mHelperUriOverride`.
    helper_override: Option<String>,
    /// The grid's own helper (its `get_grid_info` `economy` entry) once read:
    grid_helper: Option<GridHelper>,
    /// Where the grid-info thread leaves the grid's helper.
    grid_helper_slot: Option<GridHelperSlot>,
    /// A newly named region helper waiting for the grid's to be judged
    /// against.
    override_to_judge: Option<String>,
}

/// The grid's own helper ([`own_helper`]): none when the login address is not
/// known or the grid could not be asked at all.
#[derive(Debug, Clone, PartialEq, Eq)]
struct GridHelper(Option<String>);

/// Where the grid-info thread leaves the grid's own helper.
type GridHelperSlot = Arc<Mutex<Option<GridHelper>>>;

/// Whether a region's `currency-base-uri` is news: one is named and it is not
/// the one the last region named (`LFSimFeatureHandler::setSupportedFeatures`).
/// A region naming none leaves the last one standing, as the reference's
/// does.
#[must_use]
pub fn helper_override_is_new(last: Option<&str>, named: Option<&str>) -> bool {
    named.is_some_and(|named| last != Some(named))
}

/// Whether a region's helper is a third party's: not the grid's own
/// `economy` helper (a trailing slash aside). Stock OpenSim names the grid's
/// own helper in every region, which the reference announces as a
/// third-party portal on every login; here only a helper of someone else's
/// is.
#[must_use]
pub fn helper_is_foreign(named: &str, grid: Option<&str>) -> bool {
    grid.is_none_or(|grid| named.trim_end_matches('/') != grid.trim_end_matches('/'))
}

/// The grid's own helper: the one its `get_grid_info` names, or else its own
/// server, the login address. A standalone OpenSim with no `economy` set names
/// none there, while its money module still announces the server itself as
/// every region's helper.
fn own_helper(economy: Option<String>, login_uri: &str) -> String {
    economy.unwrap_or_else(|| login_uri.to_owned())
}

/// What an open window is for: a shortfall to meet, or a plain purchase.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OpenTarget(Option<CurrencyShortfall>);

/// The legacy window's purchase.
#[derive(Resource, Debug, Default)]
pub struct BuyCurrencyFlow {
    /// What the window is for, if shown.
    shown: Option<OpenTarget>,
    /// The currency state.
    state: CurrencyState,
    /// A text to put in the amount field.
    fill: Option<String>,
    /// The packs window's target, for its fallback.
    html_target: Option<OpenTarget>,
    /// The packs window's last address seen.
    html_url: String,
    /// The OpenSim failure's page, while its notice is up.
    error_link: Option<String>,
    /// Whether this window raised the purchase confirmation now up (Buy
    /// Land raises the same templates).
    awaiting_confirm: bool,
}

/// The legacy window's controls.
#[derive(Debug, Clone, Copy)]
struct LegacyWidgets {
    /// The window.
    handle: FloaterHandle,
    /// "You need more L$" / "Buy L$".
    heading: Entity,
    /// The target row.
    target_row: Entity,
    /// What it is for.
    target_label: Entity,
    /// Its price.
    target_price: Entity,
    /// The balance.
    balance: Entity,
    /// The required row.
    required_row: Entity,
    /// The L$ required.
    required: Entity,
    /// The amount field.
    amount_field: Entity,
    /// The estimate line.
    estimate: Entity,
    /// The new balance.
    total: Entity,
    /// "Contacting LindeX…".
    contacting: Entity,
    /// The repurchase warning.
    repurchase: Entity,
    /// The exchange-rate note.
    exchange_note: Entity,
    /// Buy now.
    buy: Entity,
}

/// The packs window's controls.
#[derive(Debug, Clone, Copy)]
struct HtmlWidgets {
    /// The window.
    handle: FloaterHandle,
    /// The browser view, once spawned.
    view: Option<Entity>,
}

/// Both windows.
#[derive(Resource, Debug, Clone, Copy)]
struct BuyCurrencyWindows {
    /// The legacy window.
    legacy: LegacyWidgets,
    /// The packs window.
    html: HtmlWidgets,
}

/// A press on the legacy window.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuyCurrencyPress {
    /// Buy now.
    Buy,
    /// Cancel.
    Cancel,
}

/// Registers Buy L$: the routing, both windows and the helper calls.
#[derive(Debug, Clone, Copy, Default)]
pub struct BuyCurrencyPlugin;

impl Plugin for BuyCurrencyPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<BuyCurrencyRouting>()
            .init_resource::<BuyCurrencyFlow>()
            .init_resource::<AgentBalance>()
            .init_resource::<GridCurrency>()
            .add_message::<OpenBuyCurrency>()
            .add_message::<BuyCurrencyPress>()
            .add_message::<ShowNotification>()
            .add_message::<NotificationResponse>()
            .add_message::<FloaterCommand>()
            .add_systems(
                Startup,
                spawn_buy_currency_windows.after(UiScaffoldSystems::SpawnRoot),
            )
            .add_systems(
                Update,
                (
                    start_probes,
                    collect_probes,
                    collect_grid_helper,
                    route_requests,
                    answer_payment_check,
                    watch_html_window,
                    read_typed_amount,
                    ask_for_quotes,
                    ingest_currency_replies,
                    fill_currency_field,
                    draw_legacy_window,
                    handle_currency_presses,
                    answer_currency_notices,
                    close_hidden_currency_window,
                )
                    .chain(),
            );
    }
}

/// Register the currency settings.
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        MONEY_SECTION,
        SETTING_BUY_CURRENCY_HTML,
        SettingValue::Bool(true),
        "setting-desc-BuyCurrencyHTML",
    );
    for (name, default, description) in [
        (
            SETTING_PACKS_URL,
            DEFAULT_PACKS_URL,
            "setting-desc-BuyCurrencyPacksURL",
        ),
        (
            SETTING_ADD_PAYMENT_URL,
            DEFAULT_ADD_PAYMENT_URL,
            "setting-desc-BuyCurrencyAddPaymentURL",
        ),
        (
            SETTING_PAYMENT_METHOD_URL,
            DEFAULT_PAYMENT_METHOD_URL,
            "setting-desc-PaymentMethodURL",
        ),
    ] {
        settings.register_in(
            MONEY_SECTION,
            name,
            SettingValue::String(default.to_owned()),
            description,
        );
    }
}

/// A string setting, or its default.
fn string_setting(settings: Option<&ViewerSettings>, name: &str, default: &str) -> String {
    settings
        .and_then(|settings| settings.store().get_str(name).ok().map(str::to_owned))
        .unwrap_or_else(|| default.to_owned())
}

/// The language the helper and the packs page are asked in.
fn language(locale: Option<&UiLocale>) -> String {
    locale.map_or_else(
        || "en".to_owned(),
        |locale| locale.lang.language.as_str().to_owned(),
    )
}

// ---------------------------------------------------------------------------
// The probes
// ---------------------------------------------------------------------------

/// On the first Second Life region, probe the packs page and the add-payment
/// URL once, off the main thread. A region that names a currency helper other
/// than the last one, and other than the grid's own, raises
/// `CurrencyURIOverrideReceived`.
fn start_probes(
    mut events: MessageReader<SlEvent>,
    mut routing: ResMut<BuyCurrencyRouting>,
    (settings, locale): (Option<Res<ViewerSettings>>, Option<Res<UiLocale>>),
    identity: Option<Res<SlIdentity>>,
    mut notices: MessageWriter<ShowNotification>,
) {
    for event in events.read() {
        let SlSessionEvent::SimulatorFeatures(features) = &event.0 else {
            continue;
        };
        let named = features
            .open_sim_extras
            .as_ref()
            .and_then(|extras| extras.currency_base_uri.as_ref())
            .map(|uri| uri.as_str());
        if let Some(named) = named
            && helper_override_is_new(routing.helper_override.as_deref(), Some(named))
        {
            judge_helper_override(&mut routing, named, identity.as_deref(), &mut notices);
        }
        if let Some(named) = named {
            routing.helper_override = Some(named.to_owned());
        }
        if features.open_sim_extras.is_some() || routing.probe_slot.is_some() {
            continue;
        }
        let packs = packs_url(
            &string_setting(settings.as_deref(), SETTING_PACKS_URL, DEFAULT_PACKS_URL),
            &language(locale.as_deref()),
            0,
        );
        let add_payment = string_setting(
            settings.as_deref(),
            SETTING_ADD_PAYMENT_URL,
            DEFAULT_ADD_PAYMENT_URL,
        );
        let slot = Arc::new(Mutex::new(None));
        routing.probe_slot = Some(Arc::clone(&slot));
        let spawned = std::thread::Builder::new()
            .name("buy-currency-probe".to_owned())
            .spawn(move || {
                let answer = run_probes(&packs, &add_payment);
                *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer);
            });
        if let Err(error) = spawned {
            warn!("buy L$: could not start the packs probe: {error}");
        }
    }
}

/// The probes themselves (`checkFeatureFlag_coro`, `checkAddPaymentFlag_coro`).
fn run_probes(packs: &str, add_payment: &str) -> ProbeAnswer {
    let status = |url: &str, follow: bool| -> Option<u16> {
        let mut builder = sl_client_bevy::http_proxy::blocking_client_builder()
            .timeout(std::time::Duration::from_secs(30));
        if !follow {
            builder = builder.redirect(reqwest::redirect::Policy::none());
        }
        match builder.build().and_then(|http| http.get(url).send()) {
            Ok(response) => Some(response.status().as_u16()),
            Err(error) => {
                info!("buy L$: probing {url} failed: {error}");
                None
            }
        }
    };
    let packs_status = status(packs, true);
    let add_payment_status = status(add_payment, false);
    let answer = ProbeAnswer {
        web_floater_enabled: packs_status != Some(501),
        add_payment_enabled: add_payment_status == Some(200),
    };
    info!(
        "buy L$: packs page {packs_status:?}, add-payment probe {add_payment_status:?}: {answer:?}"
    );
    answer
}

/// Announce a newly named region helper (`CurrencyURIOverrideReceived`) when
/// it is not the grid's own, reading the grid's `get_grid_info` off the main
/// thread first if it has not been read yet.
fn judge_helper_override(
    routing: &mut BuyCurrencyRouting,
    named: &str,
    identity: Option<&SlIdentity>,
    notices: &mut MessageWriter<ShowNotification>,
) {
    if let Some(grid) = &routing.grid_helper {
        if helper_is_foreign(named, grid.0.as_deref()) {
            notices.write(ShowNotification::new(CURRENCY_URI_OVERRIDE));
        }
        return;
    }
    routing.override_to_judge = Some(named.to_owned());
    if routing.grid_helper_slot.is_some() {
        return;
    }
    let slot: GridHelperSlot = Arc::new(Mutex::new(None));
    routing.grid_helper_slot = Some(Arc::clone(&slot));
    let Some(login_uri) = identity.and_then(|identity| identity.login_uri.clone()) else {
        *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(GridHelper(None));
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("currency-helper-grid-info".to_owned())
        .spawn(move || {
            let economy = match sl_client_bevy::grids::fetch_grid_info(&login_uri) {
                Ok(info) => info.helper_uri().map(String::from),
                Err(error) => {
                    warn!("buy L$: the grid's info could not be read: {error}");
                    None
                }
            };
            let own = own_helper(economy, login_uri.as_str());
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(GridHelper(Some(own)));
        });
    if let Err(error) = spawned {
        warn!("buy L$: could not start the grid-info read: {error}");
        if let Some(slot) = &routing.grid_helper_slot {
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(GridHelper(None));
        }
    }
}

/// Take the grid's own helper once read, and judge the region helper that
/// waited for it.
fn collect_grid_helper(
    mut routing: ResMut<BuyCurrencyRouting>,
    mut notices: MessageWriter<ShowNotification>,
) {
    if routing.grid_helper.is_some() {
        return;
    }
    let answer = routing
        .grid_helper_slot
        .as_ref()
        .and_then(|slot| slot.lock().unwrap_or_else(PoisonError::into_inner).clone());
    let Some(grid) = answer else {
        return;
    };
    if let Some(named) = routing.override_to_judge.take()
        && helper_is_foreign(&named, grid.0.as_deref())
    {
        notices.write(ShowNotification::new(CURRENCY_URI_OVERRIDE));
    }
    routing.grid_helper = Some(grid);
}

/// Take the probes' answer once it is there.
fn collect_probes(mut routing: ResMut<BuyCurrencyRouting>) {
    if routing.probed.is_some() {
        return;
    }
    let answer = routing
        .probe_slot
        .as_ref()
        .and_then(|slot| *slot.lock().unwrap_or_else(PoisonError::into_inner));
    if answer.is_some() {
        routing.probed = answer;
    }
}

// ---------------------------------------------------------------------------
// The routing
// ---------------------------------------------------------------------------

/// What opening a window reads and writes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct CurrencyOpen<'w, 's> {
    /// The windows.
    windows: Option<Res<'w, BuyCurrencyWindows>>,
    /// The windows' open state.
    panels: Query<'w, 's, &'static mut UiPanelShown>,
    /// Raises a window.
    floaters: MessageWriter<'w, FloaterCommand>,
    /// The balance.
    balance: Res<'w, AgentBalance>,
    /// The settings.
    settings: Option<Res<'w, ViewerSettings>>,
    /// The language.
    locale: Option<Res<'w, UiLocale>>,
    /// The time.
    time: Res<'w, Time<Real>>,
    /// The packs page's view.
    views: Query<'w, 's, &'static mut BrowserView>,
    /// The engine's surfaces.
    surfaces: Option<NonSend<'w, MediaSurfaces>>,
    /// Spawns the view.
    commands: Commands<'w, 's>,
}

impl CurrencyOpen<'_, '_> {
    /// Show the legacy window for `target` (`noTarget` / `target`).
    fn legacy(&mut self, flow: &mut BuyCurrencyFlow, target: Option<CurrencyShortfall>) {
        let now = self.time.elapsed_secs_f64();
        flow.state = CurrencyState::default();
        flow.state.set_amount(0, now);
        flow.fill = Some(String::new());
        flow.shown = Some(OpenTarget(target));
        let Some(windows) = self.windows.as_deref() else {
            return;
        };
        let root = windows.legacy.handle.root;
        set_shown(&mut self.panels, root, true);
        self.floaters.write(FloaterCommand {
            floater: root,
            op: FloaterOp::BringToFront,
        });
    }

    /// Show the packs page for `target` (`openWebFloater`).
    fn html(&mut self, flow: &mut BuyCurrencyFlow, target: Option<CurrencyShortfall>) {
        let shortfall = target.as_ref().map_or(0, |target| {
            target
                .price
                .saturating_sub(self.balance.linden_dollars().unwrap_or(0))
        });
        let url = packs_url(
            &string_setting(
                self.settings.as_deref(),
                SETTING_PACKS_URL,
                DEFAULT_PACKS_URL,
            ),
            &language(self.locale.as_deref()),
            shortfall,
        );
        flow.html_target = Some(OpenTarget(target));
        flow.html_url.clear();
        let Some(mut windows) = self.windows.as_deref().copied() else {
            return;
        };
        let validated = match ValidatedMediaUrl::parse(&url) {
            Ok(validated) => validated,
            Err(error) => {
                warn!("buy L$: the packs page {url} cannot be shown ({error})");
                let target = flow.html_target.take().and_then(|target| target.0);
                self.legacy(flow, target);
                return;
            }
        };
        match windows
            .html
            .view
            .and_then(|view| self.views.get_mut(view).ok())
        {
            Some(mut view) => match view.surface {
                Some(id) => {
                    if let Some(slot) = self
                        .surfaces
                        .as_deref()
                        .and_then(|surfaces| surfaces.get(id))
                    {
                        slot.surface.navigate(&validated);
                    }
                }
                None => view.initial_url = validated,
            },
            None => {
                windows.html.view = Some(spawn_browser_view(
                    &mut self.commands,
                    windows.html.handle.content,
                    &BrowserViewSpec {
                        initial_url: validated,
                        trust: SurfaceTrust::Viewer,
                        tab_index: 0,
                        fixed_height: None,
                    },
                ));
                self.commands.insert_resource(windows);
            }
        }
        let root = windows.html.handle.root;
        set_shown(&mut self.panels, root, true);
        self.floaters.write(FloaterCommand {
            floater: root,
            op: FloaterOp::BringToFront,
        });
    }
}

/// Route each request to buy L$.
#[expect(
    clippy::too_many_arguments,
    reason = "the routing reads the request, both states, the grid, the engine and the agent"
)]
fn route_requests(
    mut requests: MessageReader<OpenBuyCurrency>,
    mut routing: ResMut<BuyCurrencyRouting>,
    mut flow: ResMut<BuyCurrencyFlow>,
    currency: Res<GridCurrency>,
    engine: Option<NonSend<MediaEngine>>,
    identity: Res<SlIdentity>,
    mut wire: MessageWriter<SlCommand>,
    mut open: CurrencyOpen,
) {
    for request in requests.read() {
        let probed = routing.probed.unwrap_or_default();
        let facts = RouteFacts {
            opensim: currency.is_opensim(),
            html_setting: open.settings.as_ref().is_none_or(|settings| {
                settings
                    .store()
                    .get_bool(SETTING_BUY_CURRENCY_HTML)
                    .unwrap_or(true)
            }),
            web_floater_enabled: probed.web_floater_enabled,
            add_payment_enabled: probed.add_payment_enabled,
            web_engine: engine.as_ref().is_some_and(|engine| engine.has_web()),
        };
        let target = request.shortfall.clone();
        match route(facts) {
            BuyRoute::Legacy => open.legacy(&mut flow, target),
            BuyRoute::Html => open.html(&mut flow, target),
            BuyRoute::LegacyAfterPaymentCheck | BuyRoute::HtmlAfterPaymentCheck => {
                let Some(me) = identity.agent_id else {
                    continue;
                };
                routing.awaiting_payment_info =
                    Some((target, route(facts) == BuyRoute::HtmlAfterPaymentCheck));
                wire.write(SlCommand(Command::RequestAvatarProperties(me)));
            }
        }
    }
}

/// The agent's own profile answers the payment-info check
/// (`LLFetchAvatarPaymentInfo::processProperties`).
fn answer_payment_check(
    mut events: MessageReader<SlEvent>,
    mut routing: ResMut<BuyCurrencyRouting>,
    mut flow: ResMut<BuyCurrencyFlow>,
    identity: Res<SlIdentity>,
    mut open: CurrencyOpen,
) {
    for event in events.read() {
        let SlSessionEvent::AvatarProperties(properties) = &event.0 else {
            continue;
        };
        if Some(properties.avatar_id) != identity.agent_id {
            continue;
        }
        let Some((target, html)) = routing.awaiting_payment_info.take() else {
            continue;
        };
        if !has_payment_info(&properties.charter_member, properties.flags) {
            open_payment_method_page(open.settings.as_deref());
        } else if html {
            open.html(&mut flow, target);
        } else {
            open.legacy(&mut flow, target);
        }
    }
}

/// Open the payment-method page in the system browser
/// (`openPaymentMethodPage`).
fn open_payment_method_page(settings: Option<&ViewerSettings>) {
    let url = string_setting(
        settings,
        SETTING_PAYMENT_METHOD_URL,
        DEFAULT_PAYMENT_METHOD_URL,
    );
    info!("buy L$: no payment info on file, opening the payment method page");
    match ExternalUrl::parse(&url) {
        Ok(url) => open_in_system_browser(&url),
        Err(error) => warn!("buy L$: the payment method page {url} cannot be opened: {error}"),
    }
}

/// Watch the packs page: a finished purchase asks for the balance, a failed
/// load falls back to the legacy window (`handleMediaEvent`), and closing
/// asks for the balance (`onClose`).
fn watch_html_window(
    mut flow: ResMut<BuyCurrencyFlow>,
    mut wire: MessageWriter<SlCommand>,
    mut open: CurrencyOpen,
) {
    let Some(windows) = open.windows.as_deref().copied() else {
        return;
    };
    if flow.html_target.is_none() {
        return;
    }
    let shown = open
        .panels
        .get(windows.html.handle.root)
        .is_ok_and(|shown| shown.0);
    if !shown {
        flow.html_target = None;
        wire.write(SlCommand(Command::RequestMoneyBalance));
        return;
    }
    let Some(status) = windows
        .html
        .view
        .and_then(|view| open.views.get(view).ok())
        .and_then(|view| view.surface)
        .and_then(|id| {
            open.surfaces
                .as_deref()
                .and_then(|surfaces| surfaces.get(id))
        })
        .map(|slot| slot.surface.status())
    else {
        return;
    };
    if status.loading {
        return;
    }
    if status.url != flow.html_url {
        flow.html_url.clone_from(&status.url);
        if purchase_done(&status.url) {
            wire.write(SlCommand(Command::RequestMoneyBalance));
        }
    }
    if let Some(error) = &status.load_error {
        warn!("buy L$: the packs page failed to load ({error}); using the legacy window");
        set_shown(&mut open.panels, windows.html.handle.root, false);
        let target = flow.html_target.take().and_then(|target| target.0);
        open.legacy(&mut flow, target);
    }
}

// ---------------------------------------------------------------------------
// The legacy window
// ---------------------------------------------------------------------------

/// Read what the user typed into the amount field.
fn read_typed_amount(
    mut flow: ResMut<BuyCurrencyFlow>,
    windows: Option<Res<BuyCurrencyWindows>>,
    fields: Query<&EditableText>,
    time: Res<Time<Real>>,
) {
    let Some(windows) = windows else {
        return;
    };
    if flow.shown.is_none() || flow.fill.is_some() || flow.state.buying() {
        return;
    }
    let Ok(field) = fields.get(windows.legacy.amount_field) else {
        return;
    };
    let text = field.value().to_string();
    let value = text.trim().parse::<i32>().unwrap_or(0);
    let shown = if flow.state.amount == 0 && !flow.state.user_entered {
        String::new()
    } else {
        flow.state.amount.to_string()
    };
    if text.trim() != shown {
        flow.state.typed(value, time.elapsed_secs_f64());
    }
}

/// Ask for a quote once the amount has rested.
fn ask_for_quotes(
    mut flow: ResMut<BuyCurrencyFlow>,
    time: Res<Time<Real>>,
    locale: Option<Res<UiLocale>>,
    mut wire: MessageWriter<SlCommand>,
) {
    if flow.shown.is_none() {
        return;
    }
    if flow.state.quote_due(time.elapsed_secs_f64()) {
        wire.write(SlCommand(Command::EconomyHelper(
            EconomyCall::CurrencyQuote {
                language: language(locale.as_deref()),
                amount: flow.state.amount,
            },
        )));
    }
}

/// What a failure raises, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct CurrencyClose<'w, 's> {
    /// The windows.
    windows: Option<Res<'w, BuyCurrencyWindows>>,
    /// The windows' open state.
    panels: Query<'w, 's, &'static mut UiPanelShown>,
    /// The notices.
    notices: MessageWriter<'w, ShowNotification>,
    /// The strings.
    translator: Translator<'w>,
    /// Which grid family.
    currency: Res<'w, GridCurrency>,
}

impl CurrencyClose<'_, '_> {
    /// Close the legacy window.
    fn close(&mut self, flow: &mut BuyCurrencyFlow) {
        flow.shown = None;
        flow.state = CurrencyState::default();
        if let Some(windows) = self.windows.as_deref() {
            set_shown(&mut self.panels, windows.legacy.handle.root, false);
        }
    }

    /// Say a failure and close (`updateUI`'s error branch).
    fn fail(&mut self, flow: &mut BuyCurrencyFlow, failure: &HelperFailure) {
        let title = self.translator.get("buy-currency-cannot-buy");
        if self.currency.is_opensim() {
            flow.error_link = Some(failure.error_uri.clone());
            self.notices.write(
                ShowNotification::new(COULD_NOT_BUY_CURRENCY_OS.name())
                    .arg("TITLE", title)
                    .arg("MESSAGE", failure.error_message.clone())
                    .arg("LINK", failure.error_uri.clone()),
            );
        } else {
            self.notices.write(
                ShowNotification::new(COULD_NOT_BUY_CURRENCY)
                    .arg("TITLE", title)
                    .arg("MESSAGE", failure.error_message.clone()),
            );
        }
        self.close(flow);
    }
}

/// Fold the helper's answers in.
fn ingest_currency_replies(
    mut events: MessageReader<SlEvent>,
    mut flow: ResMut<BuyCurrencyFlow>,
    mut close: CurrencyClose,
) {
    for event in events.read() {
        let SlSessionEvent::EconomyHelper(reply) = &event.0 else {
            continue;
        };
        if flow.shown.is_none() {
            continue;
        }
        // Buy Land quotes its own amount through the same helper; a reply
        // is this window's only while it has that call out.
        let ours = match reply {
            EconomyReply::CurrencyQuote(_) => flow.state.in_flight == Some(InFlight::Quote),
            EconomyReply::BuyCurrency(_) => flow.state.in_flight == Some(InFlight::Buy),
            EconomyReply::PreflightBuyLand(_) | EconomyReply::BuyLandPrep(_) => false,
        };
        if !ours {
            continue;
        }
        match reply {
            EconomyReply::CurrencyQuote(HelperOutcome::Ok(quote)) => {
                let typed = flow.state.user_entered;
                flow.state.quoted(quote);
                if !typed || !flow.state.user_entered {
                    flow.fill = Some(quote.currency_buy.to_string());
                }
            }
            EconomyReply::BuyCurrency(HelperOutcome::Ok(())) => {
                close
                    .notices
                    .write(ShowNotification::new(BUY_LINDEN_DOLLAR_SUCCESS));
                close.close(&mut flow);
            }
            EconomyReply::CurrencyQuote(HelperOutcome::Failed(failure))
            | EconomyReply::BuyCurrency(HelperOutcome::Failed(failure)) => {
                close.fail(&mut flow, failure);
            }
            EconomyReply::PreflightBuyLand(_) | EconomyReply::BuyLandPrep(_) => {}
        }
    }
}

/// Put a prefill into the amount field.
fn fill_currency_field(
    mut flow: ResMut<BuyCurrencyFlow>,
    windows: Option<Res<BuyCurrencyWindows>>,
    mut fields: Query<&mut EditableText>,
    mut font_cx: ResMut<FontCx>,
    mut layout_cx: ResMut<LayoutCx>,
) {
    let Some(windows) = windows else {
        return;
    };
    let Some(text) = flow.fill.take() else {
        return;
    };
    if let Ok(mut field) = fields.get_mut(windows.legacy.amount_field)
        && field.value().to_string() != text
    {
        set_editor_text(&mut field, &text, &mut font_cx, &mut layout_cx);
    }
}

/// What the legacy window shows.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LegacyView {
    /// The heading.
    heading: String,
    /// The target's label and price, when there is a target.
    target: Option<(String, String)>,
    /// The balance.
    balance: String,
    /// The L$ required, when there is a target.
    required: Option<String>,
    /// The estimate line.
    estimate: String,
    /// The new balance.
    total: String,
    /// Whether a purchase is in flight.
    contacting: bool,
    /// Whether Buy now may be pressed.
    can_buy: bool,
    /// Whether the exchange-rate note shows.
    exchange_note: bool,
}

/// Draw the legacy window from its state.
#[expect(
    clippy::too_many_arguments,
    reason = "a draw system reads the flow, the money facts and every node kind it writes"
)]
fn draw_legacy_window(
    flow: Res<BuyCurrencyFlow>,
    windows: Option<Res<BuyCurrencyWindows>>,
    balance: Res<AgentBalance>,
    currency: Res<GridCurrency>,
    translator: Translator,
    mut texts: Query<&mut Text>,
    mut nodes: Query<&mut Node>,
    mut commands: Commands,
    mut drawn: Local<Option<LegacyView>>,
) {
    let (Some(windows), Some(OpenTarget(target))) = (windows, flow.shown.as_ref()) else {
        return;
    };
    let symbol = currency.symbol();
    let money = |amount: i64| format!("{symbol} {amount}");
    let balance = balance.linden_dollars().unwrap_or(0);
    let state = &flow.state;
    let view = LegacyView {
        heading: translator.format(
            if target.is_some() {
                "buy-currency-need-more"
            } else {
                "buy-currency-buying"
            },
            &TransArgs::new().text("symbol", symbol),
        ),
        target: target.as_ref().map(|target| {
            (
                if target.message.is_empty() {
                    translator.get("buy-currency-you-need")
                } else {
                    target.message.clone()
                },
                money(target.price),
            )
        }),
        balance: money(balance),
        required: target
            .as_ref()
            .map(|target| money(required_amount(target.price, balance))),
        estimate: if state.amount == 0 {
            translator.format(
                "buy-currency-estimate",
                &TransArgs::new().text("amount", "US$ 0.00"),
            )
        } else {
            match state.estimate.as_ref().and_then(Estimate::shown) {
                Some(shown) => translator.format(
                    "buy-currency-estimate",
                    &TransArgs::new().text("amount", &shown),
                ),
                None => translator.get("buy-currency-estimating"),
            }
        },
        total: money(balance.saturating_add(i64::from(state.amount))),
        contacting: state.buying(),
        can_buy: state.can_buy(),
        exchange_note: state
            .estimate
            .as_ref()
            .is_some_and(|estimate| estimate.local.is_some()),
    };
    if drawn.as_ref() == Some(&view) {
        return;
    }
    let widgets = &windows.legacy;
    set_text(&mut texts, widgets.heading, &view.heading);
    set_display(&mut nodes, widgets.target_row, view.target.is_some());
    set_display(&mut nodes, widgets.required_row, view.required.is_some());
    set_display(&mut nodes, widgets.repurchase, view.target.is_some());
    if let Some((label, price)) = &view.target {
        set_text(&mut texts, widgets.target_label, label);
        set_text(&mut texts, widgets.target_price, price);
    }
    if let Some(required) = &view.required {
        set_text(&mut texts, widgets.required, required);
    }
    set_text(&mut texts, widgets.balance, &view.balance);
    set_text(&mut texts, widgets.estimate, &view.estimate);
    set_text(&mut texts, widgets.total, &view.total);
    set_display(&mut nodes, widgets.contacting, view.contacting);
    set_display(&mut nodes, widgets.exchange_note, view.exchange_note);
    set_enabled(&mut commands, widgets.buy, view.can_buy);
    *drawn = Some(view);
}

/// What a press reads and writes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct CurrencyBuy<'w> {
    /// The language.
    locale: Option<Res<'w, UiLocale>>,
    /// The money symbol.
    currency: Res<'w, GridCurrency>,
    /// The wire.
    wire: MessageWriter<'w, SlCommand>,
}

impl CurrencyBuy<'_> {
    /// Buy the quoted amount (`startCurrencyBuy`), and ask for the balance as
    /// the reference does on Buy now.
    fn buy(&mut self, flow: &mut BuyCurrencyFlow, password: Option<String>) {
        let call = flow
            .state
            .buy_call(&language(self.locale.as_deref()), password);
        self.wire.write(SlCommand(Command::EconomyHelper(call)));
        self.wire.write(SlCommand(Command::RequestMoneyBalance));
    }
}

/// Act on Buy now and Cancel.
fn handle_currency_presses(
    mut presses: MessageReader<BuyCurrencyPress>,
    mut flow: ResMut<BuyCurrencyFlow>,
    mut buy: CurrencyBuy,
    mut close: CurrencyClose,
) {
    for press in presses.read() {
        if flow.shown.is_none() {
            continue;
        }
        match press {
            BuyCurrencyPress::Cancel => {
                if flow.state.buying() {
                    continue;
                }
                close.close(&mut flow);
                buy.wire.write(SlCommand(Command::RequestMoneyBalance));
            }
            BuyCurrencyPress::Buy => {
                if !flow.state.can_buy() {
                    continue;
                }
                let estimate = flow
                    .state
                    .estimate
                    .as_ref()
                    .and_then(Estimate::shown)
                    .unwrap_or_default();
                let action = close.translator.format(
                    "buy-currency-action",
                    &TransArgs::new()
                        .text("symbol", buy.currency.symbol())
                        .int("lindens", i64::from(flow.state.amount))
                        .text("amount", &estimate),
                );
                match confirmation_for(&flow.state.confirm) {
                    Confirmation::Click => {
                        flow.awaiting_confirm = true;
                        close.notices.write(
                            ShowNotification::new(CONFIRM_PURCHASE.name()).arg("ACTION", action),
                        );
                    }
                    Confirmation::Password => {
                        flow.awaiting_confirm = true;
                        close.notices.write(
                            ShowNotification::new(CONFIRM_PURCHASE_PASSWORD.name())
                                .arg("ACTION", action),
                        );
                    }
                    Confirmation::None => buy.buy(&mut flow, None),
                }
            }
        }
    }
}

/// The confirmations' and the OpenSim failure's answers.
fn answer_currency_notices(
    mut responses: MessageReader<NotificationResponse>,
    mut flow: ResMut<BuyCurrencyFlow>,
    mut buy: CurrencyBuy,
) {
    for response in responses.read() {
        if response.is_for(COULD_NOT_BUY_CURRENCY_OS) {
            let link = flow.error_link.take().unwrap_or_default();
            if response.answer(COULD_NOT_BUY_CURRENCY_OS) == Some(OkCancel::Ok) && !link.is_empty()
            {
                match ExternalUrl::parse(&link) {
                    Ok(url) => open_in_system_browser(&url),
                    Err(error) => {
                        warn!("buy L$: the helper's page {link} cannot be opened: {error}");
                    }
                }
            }
            continue;
        }
        if !(response.is_for(CONFIRM_PURCHASE) || response.is_for(CONFIRM_PURCHASE_PASSWORD))
            || !std::mem::take(&mut flow.awaiting_confirm)
        {
            continue;
        }
        if flow.shown.is_none() || !flow.state.can_buy() {
            continue;
        }
        if response.answer(CONFIRM_PURCHASE) == Some(OkCancel::Ok) {
            buy.buy(&mut flow, None);
        } else if response.answer(CONFIRM_PURCHASE_PASSWORD)
            == Some(ConfirmPurchaseCancel::ConfirmPurchase)
        {
            buy.buy(&mut flow, response.input.clone());
        }
    }
}

/// Forget a purchase whose window was closed by its own close button (and
/// ask for the balance, as Cancel does).
fn close_hidden_currency_window(
    mut flow: ResMut<BuyCurrencyFlow>,
    windows: Option<Res<BuyCurrencyWindows>>,
    panels: Query<&UiPanelShown>,
    mut wire: MessageWriter<SlCommand>,
) {
    let Some(windows) = windows else {
        return;
    };
    if flow.shown.is_some()
        && panels
            .get(windows.legacy.handle.root)
            .is_ok_and(|shown| !shown.0)
    {
        flow.shown = None;
        flow.state = CurrencyState::default();
        wire.write(SlCommand(Command::RequestMoneyBalance));
    }
}

// ---------------------------------------------------------------------------
// The windows
// ---------------------------------------------------------------------------

/// The legacy window's [`FloaterSpec`] (`floater_buy_currency.xml`: 350 ×
/// 285, not minimizable).
#[must_use]
pub fn buy_currency_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: BUY_CURRENCY_FLOATER_ID,
        title: "Buy L$".to_owned(),
        position: Vec2::new(380.0, 160.0),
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

/// The packs window's [`FloaterSpec`] (`floater_buy_currency_html.xml`: 340 ×
/// 480, at least 295 × 260, resizable, not minimizable).
#[must_use]
pub fn buy_currency_html_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: BUY_CURRENCY_HTML_FLOATER_ID,
        title: "Buy Currency".to_owned(),
        position: Vec2::new(400.0, 120.0),
        default_size: Some(Vec2::new(340.0, 480.0)),
        min_size: Some(Vec2::new(295.0, 260.0)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: false,
            closable: true,
            dockable: false,
        },
    }
}

/// Startup: both windows.
fn spawn_buy_currency_windows(mut commands: Commands, root: Res<UiRoot>) {
    let legacy = spawn_floater(&mut commands, root.0, buy_currency_floater_spec());
    commands
        .entity(legacy.title_text)
        .insert(Translated::new("buy-currency-title"));
    let legacy = spawn_legacy_content(&mut commands, legacy, FONT_SIZE, true);
    let html = spawn_floater(&mut commands, root.0, buy_currency_html_floater_spec());
    commands
        .entity(html.title_text)
        .insert(Translated::new("buy-currency-html-title"));
    commands.insert_resource(BuyCurrencyWindows {
        legacy,
        html: HtmlWidgets {
            handle: html,
            view: None,
        },
    });
}

/// The node of a text that shrinks and wraps rather than widening its row.
fn wrapping_node() -> Node {
    Node {
        flex_shrink: 1.0,
        min_width: Val::Px(0.0),
        max_width: Val::Percent(100.0),
        ..default()
    }
}

/// A label and a right-aligned value on one row.
fn spawn_value_row(
    commands: &mut Commands,
    parent: Entity,
    label: &str,
    value: &str,
    translate: bool,
    font_size: f32,
    name: &'static str,
) -> (Entity, Entity, Entity) {
    let line = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                justify_content: JustifyContent::SpaceBetween,
                ..row(Val::Px(8.0))
            },
            Name::new(name),
            ChildOf(parent),
        ))
        .id();
    let label = spawn_text(
        commands,
        line,
        label,
        translate,
        font_size,
        "buy-currency-label",
    );
    // The label wraps so a long translation keeps the value in the window.
    commands.entity(label).insert(wrapping_node());
    let value = spawn_text(
        commands,
        line,
        value,
        false,
        font_size,
        "buy-currency-value",
    );
    (line, label, value)
}

/// Spawn the legacy window's controls. Shared with its specimen; `translate`
/// is false there.
fn spawn_legacy_content(
    commands: &mut Commands,
    handle: FloaterHandle,
    font_size: f32,
    translate: bool,
) -> LegacyWidgets {
    let content = commands
        .spawn((
            Node {
                width: Val::Px(330.0),
                padding: UiRect::all(Val::Px(10.0)),
                ..column(Val::Px(6.0))
            },
            Name::new("buy-currency-content"),
            ChildOf(handle.content),
        ))
        .id();
    let text = |key: &str, literal: &str| -> String {
        if translate {
            key.to_owned()
        } else {
            literal.to_owned()
        }
    };
    let heading = spawn_text(
        commands,
        content,
        if translate { "" } else { "You need more L$" },
        false,
        font_size + 3.0,
        "buy-currency-heading",
    );
    let (target_row, target_label, target_price) = spawn_value_row(
        commands,
        content,
        if translate { "" } else { "This object costs" },
        if translate { "" } else { "L$ 120" },
        false,
        font_size,
        "buy-currency-target",
    );
    let (_balance_row, _balance_label, balance) = spawn_value_row(
        commands,
        content,
        &text("buy-currency-balance", "You now have"),
        if translate { "" } else { "L$ 20" },
        translate,
        font_size,
        "buy-currency-balance",
    );
    let (required_row, _required_label, required) = spawn_value_row(
        commands,
        content,
        &text("buy-currency-required", "You should buy at least"),
        if translate { "" } else { "L$ 100" },
        translate,
        font_size,
        "buy-currency-required",
    );
    spawn_text(
        commands,
        content,
        &text("buy-currency-choose", "Choose amount to buy"),
        translate,
        font_size,
        "buy-currency-choose",
    );
    let amount_row = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                ..row(Val::Px(6.0))
            },
            Name::new("buy-currency-amount-row"),
            ChildOf(content),
        ))
        .id();
    let amount_field = spawn_text_input(
        commands,
        amount_row,
        &TextInputSpec {
            initial: if translate {
                String::new()
            } else {
                "100".to_owned()
            },
            tab_index: 0,
            font_size,
            max_characters: Some(AMOUNT_MAX_CHARACTERS),
            name_key: Some("buy-currency-amount-name"),
            ..TextInputSpec::new("buy-currency-amount", TextInputKind::NonNegativeInteger)
        },
    );
    let estimate = spawn_text(
        commands,
        amount_row,
        if translate { "" } else { "Approx. US$ 0.50" },
        false,
        font_size,
        "buy-currency-estimate",
    );
    let (_total_row, _total_label, total) = spawn_value_row(
        commands,
        content,
        &text("buy-currency-total", "Your new balance will be"),
        if translate { "" } else { "L$ 120" },
        translate,
        font_size,
        "buy-currency-total",
    );
    let exchange_note = spawn_text(
        commands,
        content,
        &text(
            "buy-currency-exchange-note",
            "Re-enter amount to see the latest exchange rate.",
        ),
        translate,
        font_size,
        "buy-currency-exchange-note",
    );
    let repurchase = spawn_text(
        commands,
        content,
        &text(
            "buy-currency-repurchase",
            "After you receive your L$, you should try your purchase again.",
        ),
        translate,
        font_size,
        "buy-currency-repurchase",
    );
    let buttons = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                justify_content: JustifyContent::FlexEnd,
                align_items: AlignItems::Center,
                ..row(Val::Px(6.0))
            },
            Name::new("buy-currency-buttons"),
            ChildOf(content),
        ))
        .id();
    let contacting = spawn_text(
        commands,
        buttons,
        &text("buy-currency-contacting", "Contacting LindeX..."),
        translate,
        font_size,
        "buy-currency-contacting",
    );
    commands.entity(contacting).insert(wrapping_node());
    let buy = spawn_currency_button(
        commands,
        buttons,
        if translate {
            UiLabel::key("buy-currency-buy")
        } else {
            UiLabel::Literal("Buy now".to_owned())
        },
        "buy-currency-button:buy",
        BuyCurrencyPress::Buy,
        1,
        font_size,
    );
    spawn_currency_button(
        commands,
        buttons,
        if translate {
            UiLabel::key("buy-currency-cancel")
        } else {
            UiLabel::Literal("Cancel".to_owned())
        },
        "buy-currency-button:cancel",
        BuyCurrencyPress::Cancel,
        2,
        font_size,
    );
    LegacyWidgets {
        handle,
        heading,
        target_row,
        target_label,
        target_price,
        balance,
        required_row,
        required,
        amount_field,
        estimate,
        total,
        contacting,
        repurchase,
        exchange_note,
        buy,
    }
}

/// A window button that writes `press`.
fn spawn_currency_button(
    commands: &mut Commands,
    parent: Entity,
    label: UiLabel,
    name: &'static str,
    press: BuyCurrencyPress,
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
        move |_activate: On<Activate>, presses: Option<ResMut<Messages<BuyCurrencyPress>>>| {
            // Absent only in the gallery, whose specimen buys nothing.
            if let Some(mut presses) = presses {
                presses.write(press);
            } else {
                warn!("buy L$: no purchase flow to take the press");
            }
        },
    );
    spawned.button
}

/// The legacy window's specimen: a purchase for a target.
pub fn spawn_buy_currency_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: ElementCx,
) -> Entity {
    spawn_legacy_content(commands, specimen_handle(parent), cx.font_size, false);
    parent
}

/// The packs window's specimen: the browser view on a stand-in page (the
/// real one is Second Life's and needs the network).
pub fn spawn_buy_currency_html_specimen(
    commands: &mut Commands,
    parent: Entity,
    _cx: ElementCx,
) -> Entity {
    let page = ValidatedMediaUrl::viewer_authored(
        "data:text/html,<body style='font-family:sans-serif'><h3>Buy L$</h3>\
         <p>L$ 1000 &mdash; US$ 4.99</p><p>L$ 2500 &mdash; US$ 11.99</p></body>",
    )
    .unwrap_or_else(|_error| ValidatedMediaUrl::blank());
    spawn_browser_view(
        commands,
        parent,
        &BrowserViewSpec {
            initial_url: page,
            trust: SurfaceTrust::Viewer,
            tab_index: 0,
            fixed_height: None,
        },
    );
    parent
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    /// A region's own helper is news only when it differs from the last one
    /// named; a region naming none forgets nothing.
    #[test]
    fn a_new_currency_helper_is_announced_once() {
        let first = "https://money.example/";
        assert!(helper_override_is_new(None, Some(first)));
        assert!(!helper_override_is_new(Some(first), Some(first)));
        assert!(!helper_override_is_new(Some(first), None));
        assert!(!helper_override_is_new(None, None));
        assert!(helper_override_is_new(
            Some(first),
            Some("https://other.example/")
        ));
    }

    /// Only a helper other than the grid's own is a third party's: stock
    /// OpenSim names the grid's own in every region.
    #[test]
    fn the_grids_own_helper_is_not_announced() {
        let grid = Some("http://127.0.0.1:9000/");
        assert!(!helper_is_foreign("http://127.0.0.1:9000/", grid));
        assert!(!helper_is_foreign("http://127.0.0.1:9000", grid));
        assert!(helper_is_foreign("https://money.example/", grid));
        assert!(helper_is_foreign("https://money.example/", None));
    }

    /// A grid that names no helper of its own is its own helper, so a region
    /// naming the grid's server is not announced and one naming another is.
    #[test]
    fn a_grid_naming_no_helper_is_its_own() {
        let login = "http://127.0.0.1:9000/";
        let own = own_helper(None, login);
        assert!(!helper_is_foreign("http://127.0.0.1:9000/", Some(&own)));
        assert!(helper_is_foreign("https://money.example/", Some(&own)));
        let named = own_helper(Some("https://money.example/".to_owned()), login);
        assert!(!helper_is_foreign("https://money.example/", Some(&named)));
        assert!(helper_is_foreign(login, Some(&named)));
    }

    /// OpenSim always gets the legacy window; Second Life the packs page only
    /// with the setting, the engine and a page that did not answer 501.
    #[test]
    fn requests_route_as_the_references() {
        let sl = RouteFacts {
            opensim: false,
            html_setting: true,
            web_floater_enabled: true,
            add_payment_enabled: true,
            web_engine: true,
        };
        assert_eq!(route(sl), BuyRoute::Html);
        assert_eq!(
            route(RouteFacts {
                add_payment_enabled: false,
                ..sl
            }),
            BuyRoute::HtmlAfterPaymentCheck
        );
        for off in [
            RouteFacts {
                html_setting: false,
                ..sl
            },
            RouteFacts {
                web_floater_enabled: false,
                ..sl
            },
            RouteFacts {
                web_engine: false,
                ..sl
            },
        ] {
            assert_eq!(route(off), BuyRoute::LegacyAfterPaymentCheck);
        }
        assert_eq!(
            route(RouteFacts {
                opensim: true,
                ..sl
            }),
            BuyRoute::Legacy
        );
    }

    /// Payment info on file: a caption, or either flag.
    #[test]
    fn payment_info_reads_the_flags_and_the_caption() {
        assert!(!has_payment_info("", 1));
        assert!(has_payment_info("", FLAG_IDENTIFIED));
        assert!(has_payment_info("", FLAG_TRANSACTED));
        assert!(has_payment_info("Linden Lab Employee", 0));
    }

    /// The packs page takes the language and a positive shortfall, and drops
    /// the shortfall part without one.
    #[test]
    fn the_packs_page_is_built_like_the_references() {
        assert_eq!(
            packs_url(DEFAULT_PACKS_URL, "de", 120),
            "https://accounts.secondlife.com/packs/floater?lang=de&shortfall=120"
        );
        assert_eq!(
            packs_url(DEFAULT_PACKS_URL, "en", 0),
            "https://accounts.secondlife.com/packs/floater?lang=en"
        );
        assert!(purchase_done("https://x.example/packs?done=success"));
        assert!(!purchase_done("https://x.example/packs"));
        assert_eq!(required_amount(120, 20), 100);
        assert_eq!(required_amount(10, 20), 0);
    }

    /// A quote is asked two seconds after the last change, never while one
    /// is in flight; an amount of zero is the zero estimate at once.
    #[test]
    fn quotes_wait_for_the_amount_to_rest() {
        let mut state = CurrencyState::default();
        state.set_amount(0, 0.0);
        assert!(!state.quote_due(1.0));
        assert!(!state.quote_due(2.5));
        assert_eq!(state.estimate, Some(Estimate::default()));
        state.typed(500, 3.0);
        assert_eq!(state.estimate, None);
        assert!(!state.quote_due(4.0));
        assert!(state.quote_due(5.0));
        assert_eq!(state.in_flight, Some(InFlight::Quote));
        state.typed(600, 5.5);
        assert!(!state.quote_due(9.0), "a quote is in flight");
    }

    /// A quote fills the estimate and the token, and an amount the site
    /// changed replaces the typed one; Buy now is allowed only then.
    #[test]
    fn a_quote_enables_buying() {
        let mut state = CurrencyState::default();
        state.typed(500, 0.0);
        assert!(state.quote_due(3.0));
        assert!(!state.can_buy());
        state.quoted(&CurrencyQuote {
            currency_buy: 510,
            estimated_cost: Some(205),
            estimated_local_cost: None,
            confirm: "click".to_owned(),
        });
        assert_eq!(state.amount, 510);
        assert!(!state.user_entered);
        assert!(state.can_buy());
        assert_eq!(
            state.estimate.as_ref().and_then(Estimate::shown).as_deref(),
            Some("US$ 2.05")
        );
        assert_eq!(confirmation_for(&state.confirm), Confirmation::Click);
        let call = state.buy_call("en", Some(String::new()));
        assert_eq!(
            call,
            EconomyCall::BuyCurrency {
                language: "en".to_owned(),
                amount: 510,
                confirm: "click".to_owned(),
                estimated_cost: Some(205),
                estimated_local_cost: None,
                password: None,
            }
        );
        assert!(state.buying());
        assert!(!state.can_buy());
    }

    /// The local estimate wins over the US one.
    #[test]
    fn the_local_estimate_wins() {
        let estimate = Estimate {
            usd_cents: Some(100),
            local: Some("0,93 €".to_owned()),
        };
        assert_eq!(estimate.shown().as_deref(), Some("0,93 €"));
        assert_eq!(confirmation_for("password"), Confirmation::Password);
        assert_eq!(confirmation_for("none"), Confirmation::None);
    }
}
