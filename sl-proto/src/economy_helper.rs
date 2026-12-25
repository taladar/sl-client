//! The grid's **economy helper** calls: the XML-RPC `currency.php`
//! (`getCurrencyQuote`, `buyCurrency`) and `landtool.php`
//! (`preflightBuyLandPrep`, `buyLandPrep`) scripts the reference viewer's
//! Buy L$ and Buy Land windows talk to (`LLCurrencyUIManager`,
//! `LLFloaterBuyLandUI`).
//!
//! These are neither LLUDP nor a capability: plain XML-RPC POSTs to a helper
//! base the grid names in one of three places (a region's `currency-base-uri`,
//! the grid's `get_grid_info` `economy` entry, Second Life's built-in helper —
//! [`economy_helper_uri`]). The session builds the request body
//! ([`Session::economy_request`](crate::Session::economy_request)) from the
//! agent and session ids it holds; a runtime resolves the helper base (asking
//! for the grid's info when no region named one), POSTs, and turns the reply
//! into an [`Event::EconomyHelper`] with [`economy_reply_event`], or a
//! transport failure into one with [`economy_failure_event`], so every call
//! the viewer makes is answered.

use sl_wire::{
    BuyCurrencyRequest, CURRENCY_HELPER_PATH, CurrencyQuote, CurrencyQuoteRequest, HelperFailure,
    HelperOutcome, LAND_TOOL_HELPER_PATH, LandPrep, LandPrepRequest, ViewerVersionInfo,
    build_buy_currency_request, build_buy_land_prep_request, build_currency_quote_request,
    build_preflight_land_prep_request, economy_helper_uri, helper_script_url,
    parse_buy_currency_response, parse_buy_land_prep_response, parse_currency_quote_response,
    parse_preflight_land_prep_response,
};

use crate::Event;

/// One economy helper call, as a runtime command carries it
/// ([`Command::EconomyHelper`](crate::Command::EconomyHelper)): what the user
/// asked for, without the ids the session adds.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EconomyCall {
    /// `getCurrencyQuote`: what buying `amount` L$ would cost.
    CurrencyQuote {
        /// The viewer's language (`language`), e.g. `en`.
        language: String,
        /// The L$ to quote (`currencyBuy`).
        amount: i32,
    },
    /// `buyCurrency`: buy `amount` L$ at the quote that was shown.
    BuyCurrency {
        /// The viewer's language.
        language: String,
        /// The L$ to buy.
        amount: i32,
        /// The quote's `confirm` token (`none`, `click` or `password`).
        confirm: String,
        /// The quote's US-cent estimate, echoed back.
        estimated_cost: Option<i32>,
        /// The quote's local-currency estimate, echoed back.
        estimated_local_cost: Option<String>,
        /// The account password, when the quote's `confirm` asked for one.
        password: Option<String>,
    },
    /// `preflightBuyLandPrep`: what buying a parcel would need (membership,
    /// land-use fee, L$).
    PreflightBuyLand {
        /// The viewer's language.
        language: String,
        /// The parcel's billable square metres (0 for a group buy).
        billable_area: i32,
        /// The L$ the purchase also needs bought.
        currency_buy: i32,
    },
    /// `buyLandPrep`: commit what the preflight said.
    BuyLandPrep {
        /// The viewer's language.
        language: String,
        /// The parcel's billable square metres (0 for a group buy).
        billable_area: i32,
        /// The L$ the purchase also needs bought.
        currency_buy: i32,
        /// The membership level chosen, if the preflight offered any.
        level_id: Option<String>,
        /// The preflight's US-cent estimate, echoed back.
        estimated_cost: Option<i32>,
        /// The preflight's local-currency estimate, echoed back.
        estimated_local_cost: Option<String>,
        /// The preflight's `confirm` token.
        confirm: Option<String>,
        /// The account password, when the preflight asked for one.
        password: Option<String>,
    },
}

impl EconomyCall {
    /// Which call this is.
    #[must_use]
    pub const fn kind(&self) -> EconomyCallKind {
        match self {
            Self::CurrencyQuote { .. } => EconomyCallKind::CurrencyQuote,
            Self::BuyCurrency { .. } => EconomyCallKind::BuyCurrency,
            Self::PreflightBuyLand { .. } => EconomyCallKind::PreflightBuyLand,
            Self::BuyLandPrep { .. } => EconomyCallKind::BuyLandPrep,
        }
    }
}

/// Which economy helper call a request or reply belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EconomyCallKind {
    /// `getCurrencyQuote`.
    CurrencyQuote,
    /// `buyCurrency`.
    BuyCurrency,
    /// `preflightBuyLandPrep`.
    PreflightBuyLand,
    /// `buyLandPrep`.
    BuyLandPrep,
}

impl EconomyCallKind {
    /// The helper script the call goes to.
    #[must_use]
    pub const fn script(self) -> &'static str {
        match self {
            Self::CurrencyQuote | Self::BuyCurrency => CURRENCY_HELPER_PATH,
            Self::PreflightBuyLand | Self::BuyLandPrep => LAND_TOOL_HELPER_PATH,
        }
    }
}

/// The answer to one economy helper call ([`Event::EconomyHelper`]).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EconomyReply {
    /// A `getCurrencyQuote` answer.
    CurrencyQuote(HelperOutcome<CurrencyQuote>),
    /// A `buyCurrency` answer.
    BuyCurrency(HelperOutcome<()>),
    /// A `preflightBuyLandPrep` answer.
    PreflightBuyLand(HelperOutcome<LandPrep>),
    /// A `buyLandPrep` answer.
    BuyLandPrep(HelperOutcome<()>),
}

impl EconomyReply {
    /// Which call this answers.
    #[must_use]
    pub const fn kind(&self) -> EconomyCallKind {
        match self {
            Self::CurrencyQuote(_) => EconomyCallKind::CurrencyQuote,
            Self::BuyCurrency(_) => EconomyCallKind::BuyCurrency,
            Self::PreflightBuyLand(_) => EconomyCallKind::PreflightBuyLand,
            Self::BuyLandPrep(_) => EconomyCallKind::BuyLandPrep,
        }
    }

    /// The failure, if the call failed.
    #[must_use]
    pub const fn failure(&self) -> Option<&HelperFailure> {
        match self {
            Self::CurrencyQuote(HelperOutcome::Failed(failure))
            | Self::BuyCurrency(HelperOutcome::Failed(failure))
            | Self::PreflightBuyLand(HelperOutcome::Failed(failure))
            | Self::BuyLandPrep(HelperOutcome::Failed(failure)) => Some(failure),
            Self::CurrencyQuote(HelperOutcome::Ok(_))
            | Self::BuyCurrency(HelperOutcome::Ok(()))
            | Self::PreflightBuyLand(HelperOutcome::Ok(_))
            | Self::BuyLandPrep(HelperOutcome::Ok(())) => None,
        }
    }
}

/// A built economy helper request for a runtime to POST.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EconomyHttpRequest {
    /// Which call it is.
    pub kind: EconomyCallKind,
    /// The current region's `currency-base-uri`, which wins over everything.
    pub region_helper: Option<url::Url>,
    /// The login URI, for the grid's `get_grid_info` and Second Life's
    /// built-in helper.
    pub login_uri: url::Url,
    /// The XML-RPC body.
    pub body: String,
    /// The `User-Agent` to send.
    pub user_agent: String,
}

impl EconomyHttpRequest {
    /// Whether the runtime has to read the grid's `get_grid_info` before it
    /// knows where to POST: no region named a helper.
    #[must_use]
    pub const fn needs_grid_info(&self) -> bool {
        self.region_helper.is_none()
    }

    /// The URL to POST to, given the grid's `get_grid_info` helper entry (if
    /// it was read): [`economy_helper_uri`]'s precedence, then the call's
    /// script. `None` when nothing names a helper (a stock OpenSim grid with
    /// no money module).
    #[must_use]
    pub fn url(&self, grid_info_helper: Option<&url::Url>) -> Option<url::Url> {
        let (base, _source) = economy_helper_uri(
            &self.login_uri,
            self.region_helper.as_ref(),
            grid_info_helper,
        )?;
        helper_script_url(&base, self.kind.script()).ok()
    }
}

/// Why the session could not build an economy request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum EconomyRequestError {
    /// The session is not logged in: it has no agent or session id to send.
    #[error("not logged in")]
    NotLoggedIn,
}

/// The viewer version a currency request carries, read from the login's
/// `version` (`major.minor.patch.build`; a missing part is zero / empty).
#[must_use]
pub fn viewer_version_info(channel: &str, version: &str) -> ViewerVersionInfo {
    let mut parts = version.split('.');
    let mut number = || {
        parts
            .next()
            .and_then(|part| part.trim().parse::<i32>().ok())
            .unwrap_or(0)
    };
    let major = number();
    let minor = number();
    let patch = number();
    let build = version.split('.').nth(3).unwrap_or_default().to_owned();
    ViewerVersionInfo {
        channel: channel.to_owned(),
        major,
        minor,
        patch,
        build,
    }
}

/// The XML-RPC body of `call` for the given ids and viewer.
#[must_use]
pub fn economy_request_body(
    call: &EconomyCall,
    agent_id: uuid::Uuid,
    secure_session_id: uuid::Uuid,
    viewer: &ViewerVersionInfo,
) -> String {
    match call {
        EconomyCall::CurrencyQuote { language, amount } => {
            build_currency_quote_request(&CurrencyQuoteRequest {
                agent_id,
                secure_session_id,
                language: language.clone(),
                currency_buy: *amount,
                viewer: viewer.clone(),
            })
        }
        EconomyCall::BuyCurrency {
            language,
            amount,
            confirm,
            estimated_cost,
            estimated_local_cost,
            password,
        } => build_buy_currency_request(&BuyCurrencyRequest {
            agent_id,
            secure_session_id,
            language: language.clone(),
            currency_buy: *amount,
            confirm: confirm.clone(),
            estimated_cost: *estimated_cost,
            estimated_local_cost: estimated_local_cost.clone(),
            password: password.clone(),
            viewer: viewer.clone(),
        }),
        EconomyCall::PreflightBuyLand {
            language,
            billable_area,
            currency_buy,
        } => build_preflight_land_prep_request(&LandPrepRequest {
            agent_id,
            secure_session_id,
            language: language.clone(),
            billable_area: *billable_area,
            currency_buy: *currency_buy,
            level_id: None,
            estimated_cost: None,
            estimated_local_cost: None,
            confirm: None,
            password: None,
        }),
        EconomyCall::BuyLandPrep {
            language,
            billable_area,
            currency_buy,
            level_id,
            estimated_cost,
            estimated_local_cost,
            confirm,
            password,
        } => build_buy_land_prep_request(&LandPrepRequest {
            agent_id,
            secure_session_id,
            language: language.clone(),
            billable_area: *billable_area,
            currency_buy: *currency_buy,
            level_id: level_id.clone(),
            estimated_cost: *estimated_cost,
            estimated_local_cost: estimated_local_cost.clone(),
            confirm: confirm.clone(),
            password: password.clone(),
        }),
    }
}

/// The event for a helper's HTTP answer: the parsed reply on a 2xx whose body
/// parses, otherwise a failure naming what went wrong (the reference's
/// `LLXMLRPCTransaction` status message).
#[must_use]
pub fn economy_reply_event(kind: EconomyCallKind, status: u16, body: &str) -> Event {
    if !(200..300).contains(&status) {
        return economy_failure_event(kind, format!("the helper answered HTTP {status}"));
    }
    let parsed = match kind {
        EconomyCallKind::CurrencyQuote => {
            parse_currency_quote_response(body).map(EconomyReply::CurrencyQuote)
        }
        EconomyCallKind::BuyCurrency => {
            parse_buy_currency_response(body).map(EconomyReply::BuyCurrency)
        }
        EconomyCallKind::PreflightBuyLand => {
            parse_preflight_land_prep_response(body).map(EconomyReply::PreflightBuyLand)
        }
        EconomyCallKind::BuyLandPrep => {
            parse_buy_land_prep_response(body).map(EconomyReply::BuyLandPrep)
        }
    };
    match parsed {
        Ok(reply) => Event::EconomyHelper(reply),
        Err(error) => economy_failure_event(kind, format!("unreadable helper answer: {error}")),
    }
}

/// The event for a call that got no answer: a failure with `message` and no
/// page to offer.
#[must_use]
pub const fn economy_failure_event(kind: EconomyCallKind, message: String) -> Event {
    let failure = HelperFailure {
        error_message: message,
        error_uri: String::new(),
    };
    Event::EconomyHelper(match kind {
        EconomyCallKind::CurrencyQuote => {
            EconomyReply::CurrencyQuote(HelperOutcome::Failed(failure))
        }
        EconomyCallKind::BuyCurrency => EconomyReply::BuyCurrency(HelperOutcome::Failed(failure)),
        EconomyCallKind::PreflightBuyLand => {
            EconomyReply::PreflightBuyLand(HelperOutcome::Failed(failure))
        }
        EconomyCallKind::BuyLandPrep => EconomyReply::BuyLandPrep(HelperOutcome::Failed(failure)),
    })
}

/// The failure message for a grid that names no economy helper anywhere.
pub const NO_ECONOMY_HELPER: &str = "this grid names no economy helper";

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use sl_wire::{build_currency_quote_response, parse_currency_quote_request};

    /// The test-error type.
    type TestError = Box<dyn core::error::Error>;

    /// The version string splits into its numbers and keeps the build text.
    #[test]
    fn the_version_splits_like_the_references() {
        assert_eq!(
            viewer_version_info("Chan", "7.1.12.987654321"),
            ViewerVersionInfo {
                channel: "Chan".to_owned(),
                major: 7,
                minor: 1,
                patch: 12,
                build: "987654321".to_owned(),
            }
        );
        assert_eq!(viewer_version_info("C", "2").minor, 0);
    }

    /// A quote body carries the ids and the amount.
    #[test]
    fn a_quote_body_carries_the_ids() -> Result<(), TestError> {
        let agent = uuid::Uuid::from_u128(1);
        let secure = uuid::Uuid::from_u128(2);
        let body = economy_request_body(
            &EconomyCall::CurrencyQuote {
                language: "en".to_owned(),
                amount: 500,
            },
            agent,
            secure,
            &viewer_version_info("C", "1.2.3.4"),
        );
        let parsed = parse_currency_quote_request(&body)?;
        assert_eq!(parsed.agent_id, agent);
        assert_eq!(parsed.secure_session_id, secure);
        assert_eq!(parsed.currency_buy, 500);
        Ok(())
    }

    /// The region's helper wins; Second Life's is the fallback; an unknown
    /// grid with nothing named has none.
    #[test]
    fn the_url_follows_the_helper_precedence() -> Result<(), TestError> {
        let mut request = EconomyHttpRequest {
            kind: EconomyCallKind::CurrencyQuote,
            region_helper: Some(url::Url::parse("http://money.example/helper")?),
            login_uri: url::Url::parse("http://127.0.0.1:9000/")?,
            body: String::new(),
            user_agent: String::new(),
        };
        assert_eq!(
            request.url(None).map(String::from).as_deref(),
            Some("http://money.example/helper/currency.php")
        );
        request.region_helper = None;
        assert!(request.needs_grid_info());
        assert_eq!(request.url(None), None);
        let grid = url::Url::parse("http://grid.example/")?;
        assert_eq!(
            request.url(Some(&grid)).map(String::from).as_deref(),
            Some("http://grid.example/currency.php")
        );
        Ok(())
    }

    /// A 2xx answer parses; any other status and an unreadable body are
    /// failures of the right call.
    #[test]
    fn replies_and_failures_name_their_call() {
        let body = build_currency_quote_response(&HelperOutcome::Ok(CurrencyQuote {
            currency_buy: 500,
            estimated_cost: Some(199),
            estimated_local_cost: None,
            confirm: "click".to_owned(),
        }));
        assert!(matches!(
            economy_reply_event(EconomyCallKind::CurrencyQuote, 200, &body),
            Event::EconomyHelper(EconomyReply::CurrencyQuote(HelperOutcome::Ok(quote)))
                if quote.currency_buy == 500
        ));
        assert!(matches!(
            economy_reply_event(EconomyCallKind::BuyCurrency, 502, ""),
            Event::EconomyHelper(EconomyReply::BuyCurrency(HelperOutcome::Failed(_)))
        ));
        assert!(matches!(
            economy_reply_event(EconomyCallKind::PreflightBuyLand, 200, "<garbage"),
            Event::EconomyHelper(EconomyReply::PreflightBuyLand(HelperOutcome::Failed(_)))
        ));
    }
}
