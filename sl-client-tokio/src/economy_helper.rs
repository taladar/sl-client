//! The grid's economy helper calls: the XML-RPC `currency.php` /
//! `landtool.php` POSTs behind Buy L$ and Buy Land.
//!
//! Like the marketplace requests these are no capability and no LLSD: each
//! call POSTs the body the session built and forwards the fully-formed
//! [`Event`] from `sl-proto`'s `economy_reply_event` / `economy_failure_event`.
//! When no region named a helper, the grid's `get_grid_info` is read first,
//! for its `economy` entry.

use crate::caps::deliver;
use reqwest::Client as ReqwestClient;
use sl_proto::{
    EconomyCall, EconomyHttpRequest, Event, NO_ECONOMY_HELPER, Session, economy_failure_event,
    economy_reply_event, parse_grid_info_xml,
};
use sl_wire::GRID_INFO_PATH;
use tokio::sync::mpsc;

/// Dispatch one economy helper call: build it from the session and POST it
/// on its own task, or answer at once with its failure when the session
/// cannot build it.
pub(crate) fn dispatch_economy_call(
    session: &Session,
    call: &EconomyCall,
    http: &ReqwestClient,
    events: &mpsc::Sender<Event>,
) {
    let events = events.clone();
    match session.economy_request(call) {
        Ok(request) => {
            let http = http.clone();
            tokio::spawn(async move {
                deliver(&events, perform_economy_call(&request, &http).await).await;
            });
        }
        Err(error) => {
            let event = economy_failure_event(call.kind(), error.to_string());
            tokio::spawn(async move {
                deliver(&events, event).await;
            });
        }
    }
}

/// The grid's `economy` entry from its `get_grid_info`, if it can be read.
async fn grid_info_helper(login_uri: &url::Url, http: &ReqwestClient) -> Option<url::Url> {
    let mut base = login_uri.clone();
    if !base.path().ends_with('/') {
        let path = format!("{}/", base.path());
        base.set_path(&path);
    }
    let url = base.join(GRID_INFO_PATH).ok()?;
    let response = http.get(url).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let body = response.text().await.ok()?;
    parse_grid_info_xml(&body).ok()?.helper_uri()
}

/// Find the helper, POST, and map the outcome to an event.
async fn perform_economy_call(request: &EconomyHttpRequest, http: &ReqwestClient) -> Event {
    let grid_helper = if request.needs_grid_info() {
        grid_info_helper(&request.login_uri, http).await
    } else {
        None
    };
    let Some(url) = request.url(grid_helper.as_ref()) else {
        return economy_failure_event(request.kind, NO_ECONOMY_HELPER.to_owned());
    };
    let sent = http
        .post(url)
        .header("Content-Type", "text/xml")
        .header("User-Agent", &request.user_agent)
        .body(request.body.clone())
        .send()
        .await;
    match sent {
        Ok(response) => {
            let status = response.status().as_u16();
            match response.text().await {
                Ok(body) => economy_reply_event(request.kind, status, &body),
                Err(error) => economy_failure_event(
                    request.kind,
                    format!("failed to read the helper's answer: {error}"),
                ),
            }
        }
        Err(error) => {
            economy_failure_event(request.kind, format!("the helper request failed: {error}"))
        }
    }
}
