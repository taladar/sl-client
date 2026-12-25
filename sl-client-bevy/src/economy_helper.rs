//! The grid's economy helper calls (blocking): the XML-RPC `currency.php` /
//! `landtool.php` POSTs behind Buy L$ and Buy Land.
//!
//! Like the marketplace requests these are no capability and no LLSD, so the
//! answer does not ride the caps channel: the thread POSTs the body the
//! session built and forwards the fully-formed [`SessionEvent`] from
//! `sl-proto`'s `economy_reply_event` / `economy_failure_event` over the
//! outbound channel. When no region named a helper, the grid's
//! `get_grid_info` is read first, for its `economy` entry.

use crate::{EVENT_QUEUE_TIMEOUT, NetOutbound, report};
use crossbeam_channel::Sender;
use sl_proto::Event as SessionEvent;
use sl_proto::{
    EconomyCall, EconomyHttpRequest, NO_ECONOMY_HELPER, Session, economy_failure_event,
    economy_reply_event,
};

/// Dispatch one economy helper call: build it from the session and POST it
/// on its own thread, or answer at once with its failure when the session
/// cannot build it.
pub(crate) fn dispatch_economy_call(
    session: &Session,
    call: &EconomyCall,
    outbound: &Sender<NetOutbound>,
) {
    match session.economy_request(call) {
        Ok(request) => {
            let outbound = outbound.clone();
            crate::log_context::spawn_thread(move || {
                report(
                    &outbound,
                    NetOutbound::Event(perform_economy_call(&request)),
                );
            });
        }
        Err(error) => report(
            outbound,
            NetOutbound::Event(economy_failure_event(call.kind(), error.to_string())),
        ),
    }
}

/// Find the helper, POST, and map the outcome to a session event.
fn perform_economy_call(request: &EconomyHttpRequest) -> SessionEvent {
    let grid_helper = if request.needs_grid_info() {
        match crate::grids::fetch_grid_info(&request.login_uri) {
            Ok(info) => info.helper_uri(),
            Err(error) => {
                tracing::debug!("economy helper: the grid's info could not be read: {error}");
                None
            }
        }
    } else {
        None
    };
    let Some(url) = request.url(grid_helper.as_ref()) else {
        return economy_failure_event(request.kind, NO_ECONOMY_HELPER.to_owned());
    };
    let http = match crate::http_proxy::blocking_client_builder()
        .timeout(EVENT_QUEUE_TIMEOUT)
        .build()
    {
        Ok(http) => http,
        Err(error) => {
            return economy_failure_event(
                request.kind,
                format!("failed to build HTTP client: {error}"),
            );
        }
    };
    let sent = http
        .post(url)
        .header("Content-Type", "text/xml")
        .header("User-Agent", &request.user_agent)
        .body(request.body.clone())
        .send();
    match sent {
        Ok(response) => {
            let status = response.status().as_u16();
            match response.text() {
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
