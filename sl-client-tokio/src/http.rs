//! Generic LLSD-over-HTTP capability helpers (GET/PUT/PATCH/DELETE).

use reqwest::Client as ReqwestClient;
use sl_proto::{
    AVATAR_PICKER_SEARCH_TAG, AgentKey, CAP_CHAT_SESSION_REQUEST, CAP_GET_METADATA,
    CAP_GROUP_API_V1, CAP_HOME_LOCATION, CAP_LAND_RESOURCES, CAP_LSL_SYNTAX, CAP_MODIFY_REGION,
    CAP_REGION_SCHEDULE, CAP_REMOTE_PARCEL_REQUEST, CAP_REQUEST_TASK_INVENTORY,
    CAP_SEARCH_STAT_REQUEST, CAP_SERVER_RELEASE_NOTES, CAP_UPLOAD_AGENT_PROFILE_IMAGE,
    ChatSessionKind, ChatSessionReply, ChatSessionRequestPurpose, ClassifiedKey,
    EXPERIENCE_QUERY_TAG, InventoryKey, LAND_RESOURCE_DETAIL_TAG, LAND_RESOURCE_SUMMARY_TAG, Llsd,
    MODIFY_REGION_WRITE_TAG, ObjectKey, ParcelKey, ProfileImage, RemoteParcelRequest,
    TASK_INVENTORY_FAILED_TAG, TASK_INVENTORY_UNCHANGED_TAG, build_get_metadata_request,
    build_land_resources_request, build_remote_parcel_request, parse_land_resources_reply,
    parse_llsd_xml, profile_image_upload_body, profile_image_upload_outcome,
    server_release_notes_answer, server_release_notes_failure, stamp_get_metadata_reply,
    stamp_remote_parcel_request, stamp_search_stat_answer, stamp_task_inventory_cap_reply,
    task_inventory_cap_url, task_inventory_failed_body, task_inventory_unchanged_body,
};
use std::collections::HashMap;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::caps::{deliver, report_caps_failure};
use sl_client_common::lsl_syntax_cache::LslSyntaxCache;
use sl_client_common::retry::{MAX_TRANSIENT_RETRIES, is_transient_status, transient_backoff};

/// POSTs `body` to a capability URL and ignores the *reply*: the shared body of
/// every fire-and-forget capability call, where the simulator answers with an
/// HTTP status and nothing else.
///
/// `what` names the request family for the log. Because there is no event to
/// carry an outcome, a transport failure or a rejecting status is logged here
/// rather than discarded — that line is the only trace such a call leaves. The
/// capability URL is deliberately **not** logged: it carries the region's
/// per-session cap token.
pub(crate) async fn post_llsd_oneway(
    cap_url: &str,
    body: String,
    http: &ReqwestClient,
    what: &str,
) {
    match http
        .post(cap_url)
        .header("Content-Type", "application/llsd+xml")
        .body(body)
        .send()
        .await
    {
        Ok(response) if response.status().is_success() => {}
        Ok(response) => {
            tracing::warn!(status = %response.status(), "{what} was rejected");
        }
        Err(error) => tracing::warn!("{what} could not be sent: {error}"),
    }
}

/// How long one `ServerReleaseNotes` GET may take, the timeout of the
/// runtime's shared capability client.
const RELEASE_NOTES_TIMEOUT: core::time::Duration = core::time::Duration::from_secs(60);

/// GETs the `ServerReleaseNotes` capability with redirects **off**, as the
/// reference viewer asks (`LLFloaterAbout::fetchServerReleaseNotesCoro`), and
/// forwards what the redirect named to `caps_tx` tagged
/// [`CAP_SERVER_RELEASE_NOTES`]: the status and the `Location:` header in
/// [`server_release_notes_answer`], or, when no attempt got an answer, why in
/// [`server_release_notes_failure`]. A transient status is retried with the
/// shared backoff, as every capability GET is. Mirrors the bevy
/// `run_server_release_notes`.
pub(crate) async fn get_server_release_notes(url: String, caps_tx: mpsc::Sender<(String, Llsd)>) {
    let http = match crate::http_proxy::client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(RELEASE_NOTES_TIMEOUT)
        .build()
    {
        Ok(http) => http,
        Err(error) => {
            let reason = format!("could not build the HTTP client: {error}");
            deliver(
                &caps_tx,
                (
                    CAP_SERVER_RELEASE_NOTES.to_owned(),
                    server_release_notes_failure(&reason),
                ),
            )
            .await;
            return;
        }
    };
    let mut reason = String::from("no attempt was made");
    for attempt in 0..=MAX_TRANSIENT_RETRIES {
        match http.get(&url).send().await {
            Ok(response) if is_transient_status(response.status()) => {
                tracing::debug!(
                    capability = CAP_SERVER_RELEASE_NOTES,
                    status = %response.status(),
                    attempt,
                    "a CAPS GET answered a transient status"
                );
                reason = format!("the region kept answering {}", response.status());
            }
            Ok(response) => {
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|value| value.to_str().ok());
                let answer = server_release_notes_answer(response.status().as_u16(), location);
                deliver(&caps_tx, (CAP_SERVER_RELEASE_NOTES.to_owned(), answer)).await;
                return;
            }
            Err(error) => {
                tracing::debug!(capability = CAP_SERVER_RELEASE_NOTES, %error, attempt, "a CAPS GET failed");
                reason = format!("the request failed: {error}");
            }
        }
        if attempt < MAX_TRANSIENT_RETRIES {
            tokio::time::sleep(transient_backoff(attempt)).await;
        }
    }
    tracing::warn!(capability = CAP_SERVER_RELEASE_NOTES, %reason, "a CAPS GET failed every attempt");
    deliver(
        &caps_tx,
        (
            CAP_SERVER_RELEASE_NOTES.to_owned(),
            server_release_notes_failure(&reason),
        ),
    )
    .await;
}

/// Answers a friendship offer that was kept over the `AcceptFriendship`
/// (`accept`: a POST with an empty LLSD body) or `DeclineFriendship` (a DELETE)
/// capability, at `url` from [`sl_proto::friendship_answer_url`]. The grid
/// answers `{ "success": bool }`; there is no event to carry it, so a failed
/// request, a rejecting status or `success` false is logged — the reference
/// viewer warns the same way. The URL is not logged: it carries the region's
/// per-session cap token.
pub(crate) async fn answer_friendship(url: String, accept: bool, http: ReqwestClient) {
    let request = if accept {
        http.post(&url)
            .header("Content-Type", "application/llsd+xml")
            .body(Llsd::Undef.to_llsd_xml())
    } else {
        http.delete(&url)
    };
    let what = if accept {
        "the AcceptFriendship request"
    } else {
        "the DeclineFriendship request"
    };
    report_answer(what, request).await;
}

/// POSTs `{group}` to the `AcceptGroupInvite` or `DeclineGroupInvite`
/// capability `url`, the answer to a group invitation that was kept, and logs
/// an answer the grid did not take.
pub(crate) async fn answer_group_invitation(
    url: String,
    body: String,
    accept: bool,
    http: ReqwestClient,
) {
    let what = if accept {
        "the AcceptGroupInvite request"
    } else {
        "the DeclineGroupInvite request"
    };
    let request = http
        .post(&url)
        .header("Content-Type", "application/llsd+xml")
        .body(body);
    report_answer(what, request).await;
}

/// Sends `request`, an answer to an offer or an invitation, and logs it where
/// the grid did not answer `{ success: true }`.
async fn report_answer(what: &str, request: reqwest::RequestBuilder) {
    match request
        .header("Accept", "application/llsd+xml")
        .send()
        .await
    {
        Ok(response) if response.status().is_success() => {
            let text = response.text().await.unwrap_or_default();
            let success = parse_llsd_xml(&text)
                .ok()
                .and_then(|reply| reply.get("success").and_then(Llsd::as_bool));
            if success != Some(true) {
                tracing::warn!("{what} was not taken: {text}");
            }
        }
        Ok(response) => tracing::warn!(status = %response.status(), "{what} was rejected"),
        Err(error) => tracing::warn!("{what} could not be sent: {error}"),
    }
}

/// Changes a group's ban list over the `GroupAPIv1` capability `url` (the
/// group's `?group_id=` URL) where `change` is a POST body, then reads the
/// list and forwards it over `caps_tx` tagged [`CAP_GROUP_API_V1`], as the
/// reference re-reads it after a change.
pub(crate) async fn group_bans(
    url: String,
    change: Option<String>,
    http: ReqwestClient,
    caps_tx: mpsc::Sender<(String, Llsd)>,
) {
    if let Some(body) = change {
        match http
            .post(&url)
            .header("Content-Type", "application/llsd+xml")
            .header("Accept", "application/llsd+xml")
            .body(body)
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => {}
            Ok(response) => {
                tracing::warn!(status = %response.status(), "a group ban change was rejected");
            }
            Err(error) => tracing::warn!("a group ban change could not be sent: {error}"),
        }
    }
    match http
        .get(&url)
        .header("Accept", "application/llsd+xml")
        .send()
        .await
    {
        Ok(response) if response.status().is_success() => {
            let text = response.text().await.unwrap_or_default();
            match parse_llsd_xml(&text) {
                Ok(llsd) => deliver(&caps_tx, (CAP_GROUP_API_V1.to_owned(), llsd)).await,
                Err(error) => tracing::warn!("a group's ban list did not parse: {error}"),
            }
        }
        Ok(response) => {
            tracing::warn!(status = %response.status(), "a group's ban list was refused");
        }
        Err(error) => tracing::warn!("a group's ban list could not be read: {error}"),
    }
}

/// POSTs `body` to the `cap` capability URL, ignoring the reply as the
/// reference viewer does, but reporting a POST that could not be sent or was
/// rejected as a failure of `cap` (over `caps_tx`), so an edit the grid
/// refused is not mistaken for one it took.
pub(crate) async fn post_caps_reporting(
    cap_url: String,
    body: String,
    cap: &'static str,
    http: ReqwestClient,
    caps_tx: mpsc::Sender<(String, Llsd)>,
) {
    match http
        .post(&cap_url)
        .header("Content-Type", "application/llsd+xml")
        .body(body)
        .send()
        .await
    {
        Ok(response) if response.status().is_success() => {}
        Ok(response) => {
            tracing::warn!(status = %response.status(), "the {cap} POST was rejected");
            report_caps_failure(&caps_tx, cap).await;
        }
        Err(error) => {
            tracing::warn!("the {cap} POST could not be sent: {error}");
            report_caps_failure(&caps_tx, cap).await;
        }
    }
}

/// POSTs `body` to a capability URL and ignores the reply — a fire-and-forget
/// capability call where the simulator returns only an HTTP status (e.g. the
/// `SendUserReport` abuse-report cap). There is no event.
pub(crate) async fn post_caps_oneway(cap_url: String, body: String, http: ReqwestClient) {
    post_llsd_oneway(&cap_url, body, &http, "a fire-and-forget capability POST").await;
}

/// Who posts a `ChatSessionRequest`, for which session, and which request it
/// is — what travels with the POST to its reply and into its log lines.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ChatSessionPost {
    /// The agent posting, named in a refusal's log line: a process can run
    /// several clients, and the line is otherwise anonymous.
    pub(crate) agent: AgentKey,
    /// The session the request is for; the reply names none of its own.
    pub(crate) session: ChatSessionKind,
    /// Which request it is.
    pub(crate) purpose: ChatSessionRequestPurpose,
}

/// POSTs a `ChatSessionRequest` `body` to the cap URL and hands the LLSD reply
/// back over `replies_tx` as a [`ChatSessionReply`] carrying the request's
/// `session`, the session it was posted for, and `purpose`, which request it
/// was. The reply names no session of its own — the reference keeps the id in
/// the coroutine that posted — so the session travels with the request, typed,
/// never in the body. A failed POST or a reply that is not LLSD is reported
/// over `caps_tx` as a failure of [`CAP_CHAT_SESSION_REQUEST`].
pub(crate) async fn post_chat_session_request(
    cap_url: String,
    body: String,
    request: ChatSessionPost,
    http: ReqwestClient,
    caps_tx: mpsc::Sender<(String, Llsd)>,
    replies_tx: mpsc::Sender<ChatSessionReply>,
) {
    let ChatSessionPost {
        agent,
        session,
        purpose,
    } = request;
    let Ok(response) = http
        .post(&cap_url)
        .header("Content-Type", "application/llsd+xml")
        .body(body)
        .send()
        .await
    else {
        report_caps_failure(&caps_tx, CAP_CHAT_SESSION_REQUEST).await;
        return;
    };
    let status = response.status();
    let Ok(text) = response.text().await else {
        report_caps_failure(&caps_tx, CAP_CHAT_SESSION_REQUEST).await;
        return;
    };
    if !status.is_success() {
        tracing::warn!(
            capability = CAP_CHAT_SESSION_REQUEST,
            %agent,
            ?session,
            ?purpose,
            %status,
            body = text.chars().take(200).collect::<String>(),
            "ChatSessionRequest refused the request"
        );
    }
    // A refusal is handed back whatever its body, so that a request whose
    // failure matters (a voice join) learns of it; its body, already logged
    // above, is often plain text rather than LLSD.
    let reply = match parse_llsd_xml(&text) {
        Ok(reply) => reply,
        Err(_not_llsd) if !status.is_success() => Llsd::Undef,
        Err(_not_llsd) => {
            tracing::warn!(
                capability = CAP_CHAT_SESSION_REQUEST,
                %agent,
                ?session,
                ?purpose,
                %status,
                body = text.chars().take(200).collect::<String>(),
                "ChatSessionRequest answered with something that is not LLSD"
            );
            report_caps_failure(&caps_tx, CAP_CHAT_SESSION_REQUEST).await;
            return;
        }
    };
    deliver(
        &replies_tx,
        ChatSessionReply {
            session,
            purpose,
            status: status.as_u16(),
            body: reply,
        },
    )
    .await;
}

/// GETs `url` and parses the LLSD-XML reply, retrying a **transient** answer
/// with the shared exponential backoff and returning `None` once every attempt
/// has failed. Shared by every one-shot capability GET.
///
/// `cap` names the capability for the log lines. The URL is deliberately **not**
/// logged: it carries the region's per-session cap token.
///
/// The retry is not a theoretical robustness knob. OpenSim's
/// `SimulatorFeaturesModule` answers `503 Service Unavailable` (plus
/// `Retry-After`) for as long as the requesting agent has no `ScenePresence` in
/// the scene — and both runtimes fire that GET the moment the capability map
/// lands, which is the same instant the deferred `CompleteAgentMovement` is
/// released. A one-shot fetch therefore loses that race on *every* login, which
/// is why the local grid never surfaced its feature flags (and so never fired
/// the `LSLSyntax` fetch keyed off them). The reference viewer retries the same
/// way: `LLViewerRegionImpl::requestSimulatorFeatureCoro` re-issues the GET on
/// any non-success status, up to 30 attempts.
///
/// A status that is *not* transient (a `404`, a `500`) is a real rejection, so
/// it fails the fetch immediately rather than spending the whole budget on an
/// answer that will not change.
pub(crate) async fn get_llsd(url: &str, cap: &str, http: &ReqwestClient) -> Option<Llsd> {
    for attempt in 0..=MAX_TRANSIENT_RETRIES {
        match http
            .get(url)
            .header("Accept", "application/llsd+xml")
            .send()
            .await
        {
            Ok(response) if is_transient_status(response.status()) => {
                tracing::debug!(
                    capability = cap,
                    status = %response.status(),
                    attempt,
                    "a CAPS GET answered a transient status"
                );
            }
            Ok(response) if !response.status().is_success() => {
                tracing::warn!(
                    capability = cap,
                    status = %response.status(),
                    "a CAPS GET was rejected"
                );
                return None;
            }
            Ok(response) => {
                let text = match response.text().await {
                    Ok(text) => text,
                    Err(error) => {
                        tracing::warn!(capability = cap, %error, "a CAPS GET reply could not be read");
                        return None;
                    }
                };
                return match parse_llsd_xml(&text) {
                    Ok(llsd) => Some(llsd),
                    Err(error) => {
                        tracing::warn!(capability = cap, %error, "a CAPS GET reply did not parse");
                        None
                    }
                };
            }
            Err(error) => {
                tracing::debug!(capability = cap, %error, attempt, "a CAPS GET failed");
            }
        }
        if attempt < MAX_TRANSIENT_RETRIES {
            tokio::time::sleep(transient_backoff(attempt)).await;
        }
    }
    tracing::warn!(capability = cap, "a CAPS GET failed every attempt");
    None
}

/// GETs an experience capability URL and forwards its LLSD reply to `caps_tx`
/// tagged `cap`, for the session to decode in
/// [`Session::handle_caps_event`](sl_proto::Session::handle_caps_event) into the
/// matching experience event.
pub(crate) async fn get_caps_llsd(
    url: String,
    cap: &'static str,
    http: ReqwestClient,
    caps_tx: mpsc::Sender<(String, Llsd)>,
) {
    match get_llsd(&url, cap, &http).await {
        Some(llsd) => {
            deliver(&caps_tx, (cap.to_owned(), llsd)).await;
        }
        None => report_caps_failure(&caps_tx, cap).await,
    }
}

/// POSTs a `RegionSchedule` write and, once the grid has taken it, reads the
/// schedule back over the same capability — the write's answer is not the
/// schedule. A refused write is reported as a failure of the capability.
/// Mirrors the bevy `SetRegionSchedule` arm.
pub(crate) async fn set_region_schedule(
    url: String,
    body: String,
    http: ReqwestClient,
    caps_tx: mpsc::Sender<(String, Llsd)>,
) {
    if crate::voice::post_cap_llsd(&url, body, CAP_REGION_SCHEDULE, &http)
        .await
        .is_some()
    {
        get_caps_llsd(url, CAP_REGION_SCHEDULE, http, caps_tx).await;
    } else {
        report_caps_failure(&caps_tx, CAP_REGION_SCHEDULE).await;
    }
}

/// POSTs a "Set Home to Here" to the `HomeLocation` capability and forwards
/// the grid's answer — a refusal too, which says only that it was refused; a
/// request with no readable answer is reported as a failure of the
/// capability. Mirrors the bevy `SetStartLocation` arm.
pub(crate) async fn post_home_location(
    url: String,
    body: String,
    http: ReqwestClient,
    caps_tx: mpsc::Sender<(String, Llsd)>,
) {
    match crate::voice::post_cap_llsd_answer(&url, body, CAP_HOME_LOCATION, &http).await {
        Some(answer) => {
            crate::caps::deliver(&caps_tx, (CAP_HOME_LOCATION.to_owned(), answer)).await;
        }
        None => report_caps_failure(&caps_tx, CAP_HOME_LOCATION).await,
    }
}

/// POSTs a `ModifyRegion` write and forwards the grid's answer tagged
/// [`MODIFY_REGION_WRITE_TAG`] — a refusal too, since Second Life says why in
/// an LLSD answer; a write with no readable answer is reported as a failure of
/// the capability. Mirrors the bevy `SetTerrainMaterialOverrides`
/// arm.
pub(crate) async fn set_terrain_material_overrides(
    url: String,
    body: String,
    http: ReqwestClient,
    caps_tx: mpsc::Sender<(String, Llsd)>,
) {
    match crate::voice::post_cap_llsd_answer(&url, body, CAP_MODIFY_REGION, &http).await {
        Some(answer) => {
            crate::caps::deliver(&caps_tx, (MODIFY_REGION_WRITE_TAG.to_owned(), answer)).await;
        }
        None => report_caps_failure(&caps_tx, CAP_MODIFY_REGION).await,
    }
}

/// GETs the `ExperienceQuery` capability and forwards its reply to `caps_tx`
/// tagged [`EXPERIENCE_QUERY_TAG`], stamping the queried `parcel_id` into the
/// reply map — the answer names only experiences, so without the stamp it could
/// not be told from one about a parcel the agent has already walked off.
/// Mirrors the bevy `run_experience_query`.
pub(crate) async fn get_experience_query(
    url: String,
    parcel_id: i32,
    http: ReqwestClient,
    caps_tx: mpsc::Sender<(String, Llsd)>,
) {
    let Some(reply) = get_llsd(&url, EXPERIENCE_QUERY_TAG, &http).await else {
        report_caps_failure(&caps_tx, EXPERIENCE_QUERY_TAG).await;
        return;
    };
    let mut map = match reply {
        Llsd::Map(map) => map,
        _other => HashMap::new(),
    };
    let _previous = map.insert("parcelid".to_owned(), Llsd::Integer(parcel_id));
    deliver(&caps_tx, (EXPERIENCE_QUERY_TAG.to_owned(), Llsd::Map(map))).await;
}

/// GETs the `AvatarPickerSearch` capability and forwards its reply to `caps_tx`
/// tagged [`AVATAR_PICKER_SEARCH_TAG`], stamping the caller's `query_id` into
/// the reply map — the HTTP path carries no `QueryID` of its own, so without the
/// stamp the answer could not be routed back to the search that asked. Mirrors
/// the bevy `run_avatar_picker_search`.
pub(crate) async fn get_avatar_picker_search(
    url: String,
    query_id: Uuid,
    http: ReqwestClient,
    caps_tx: mpsc::Sender<(String, Llsd)>,
) {
    let Some(reply) = get_llsd(&url, AVATAR_PICKER_SEARCH_TAG, &http).await else {
        report_caps_failure(&caps_tx, AVATAR_PICKER_SEARCH_TAG).await;
        return;
    };
    let mut map = match reply {
        Llsd::Map(map) => map,
        _other => HashMap::new(),
    };
    let _previous = map.insert("query-id".to_owned(), Llsd::Uuid(query_id));
    deliver(
        &caps_tx,
        (AVATAR_PICKER_SEARCH_TAG.to_owned(), Llsd::Map(map)),
    )
    .await;
}

/// POSTs the `RemoteParcelRequest` capability and forwards its reply to
/// `caps_tx` tagged [`CAP_REMOTE_PARCEL_REQUEST`], stamping the `request` it
/// answers into the reply map.
///
/// The grid answers a bare `{ parcel_id }`, which names neither the location nor
/// the region asked about; two resolves in flight would be indistinguishable,
/// and handing a caller the wrong parcel is worse than handing it none. The
/// capability is a per-request POST, so this task **holds** the question across
/// it and
/// [`stamp_remote_parcel_request`] writes it back into the answer — the same
/// trick `get_avatar_picker_search` plays with its query id. Mirrors the bevy
/// `run_remote_parcel_request`.
pub(crate) async fn post_remote_parcel_request(
    cap_url: String,
    request: RemoteParcelRequest,
    http: ReqwestClient,
    caps_tx: mpsc::Sender<(String, Llsd)>,
) {
    let body =
        build_remote_parcel_request(request.location, request.region_id, request.region_handle);
    let Ok(response) = http
        .post(&cap_url)
        .header("Content-Type", "application/llsd+xml")
        .body(body)
        .send()
        .await
    else {
        report_caps_failure(&caps_tx, CAP_REMOTE_PARCEL_REQUEST).await;
        return;
    };
    let Ok(text) = response.text().await else {
        report_caps_failure(&caps_tx, CAP_REMOTE_PARCEL_REQUEST).await;
        return;
    };
    let Ok(reply) = parse_llsd_xml(&text) else {
        report_caps_failure(&caps_tx, CAP_REMOTE_PARCEL_REQUEST).await;
        return;
    };
    deliver(
        &caps_tx,
        (
            CAP_REMOTE_PARCEL_REQUEST.to_owned(),
            stamp_remote_parcel_request(reply, &request),
        ),
    )
    .await;
}

/// GETs the `LSLSyntax` capability, caches the raw document under syntax `id`,
/// and forwards its parsed LLSD to `caps_tx` tagged [`CAP_LSL_SYNTAX`] for
/// [`Session::handle_caps_event`](sl_proto::Session::handle_caps_event) to decode
/// into [`Event::LslSyntax`](sl_proto::Event::LslSyntax).
///
/// The raw XML is cached only when it declares the schema version this client
/// supports (`llsd-lsl-syntax-version == 2`), so a document of an unknown version
/// — which the session will reject anyway — is never persisted. The parsed LLSD
/// is forwarded regardless; the session owns the version gate and logs the
/// rejection, keeping one decode path for both the fresh-fetch and cache-hit
/// cases.
pub(crate) async fn fetch_lsl_syntax(
    url: String,
    id: Uuid,
    cache: LslSyntaxCache,
    http: ReqwestClient,
    caps_tx: mpsc::Sender<(String, Llsd)>,
) {
    let Ok(response) = http
        .get(&url)
        .header("Accept", "application/llsd+xml")
        .send()
        .await
    else {
        report_caps_failure(&caps_tx, CAP_LSL_SYNTAX).await;
        return;
    };
    let Ok(text) = response.text().await else {
        report_caps_failure(&caps_tx, CAP_LSL_SYNTAX).await;
        return;
    };
    let Ok(llsd) = parse_llsd_xml(&text) else {
        report_caps_failure(&caps_tx, CAP_LSL_SYNTAX).await;
        return;
    };
    // Persist only a supported-version document (a cheap version-key check, not a
    // full decode — the session does that): caching an unsupported one would just
    // reproduce a reject on the next restart.
    if llsd
        .field_i32("llsd-lsl-syntax-version", "llsd-lsl-syntax-version")
        .ok()
        .flatten()
        == Some(sl_proto::LSL_SYNTAX_VERSION)
    {
        cache.store(id, &text);
    }
    deliver(&caps_tx, (CAP_LSL_SYNTAX.to_owned(), llsd)).await;
}

/// Drives the two-step `LandResources` flow: POSTs `{ parcel_id }` to the
/// `LandResources` capability, forwards the follow-up-URL reply tagged
/// [`CAP_LAND_RESOURCES`], then GETs the `ScriptResourceSummary` and (when
/// present) `ScriptResourceDetails` follow-up URLs, forwarding each tagged
/// [`LAND_RESOURCE_SUMMARY_TAG`] / [`LAND_RESOURCE_DETAIL_TAG`] for the session to
/// decode into [`Event::LandResourcesUrls`](sl_proto::Event::LandResourcesUrls),
/// [`Event::LandResourceSummary`](sl_proto::Event::LandResourceSummary), and
/// [`Event::LandResourceDetail`](sl_proto::Event::LandResourceDetail).
pub(crate) async fn fetch_land_resources(
    cap_url: String,
    parcel_id: ParcelKey,
    http: ReqwestClient,
    caps_tx: mpsc::Sender<(String, Llsd)>,
) {
    let body = build_land_resources_request(parcel_id);
    let Ok(response) = http
        .post(&cap_url)
        .header("Content-Type", "application/llsd+xml")
        .body(body)
        .send()
        .await
    else {
        report_caps_failure(&caps_tx, CAP_LAND_RESOURCES).await;
        return;
    };
    let Ok(text) = response.text().await else {
        report_caps_failure(&caps_tx, CAP_LAND_RESOURCES).await;
        return;
    };
    let Ok(reply) = parse_llsd_xml(&text) else {
        report_caps_failure(&caps_tx, CAP_LAND_RESOURCES).await;
        return;
    };
    let Ok(urls) = parse_land_resources_reply(&reply) else {
        report_caps_failure(&caps_tx, CAP_LAND_RESOURCES).await;
        return;
    };
    deliver(&caps_tx, (CAP_LAND_RESOURCES.to_owned(), reply)).await;

    if let Some(summary) = urls.script_resource_summary {
        get_caps_llsd(
            summary.to_string(),
            LAND_RESOURCE_SUMMARY_TAG,
            http.clone(),
            caps_tx.clone(),
        )
        .await;
    }
    if let Some(detail_url) = urls.script_resource_details {
        get_caps_llsd(
            detail_url.to_string(),
            LAND_RESOURCE_DETAIL_TAG,
            http,
            caps_tx,
        )
        .await;
    }
}

/// PUTs `body` to an experience capability URL (the `Allow`/`Block` preference
/// set) and forwards the LLSD reply to `caps_tx` tagged `cap`.
pub(crate) async fn put_caps_llsd(
    cap_url: String,
    body: String,
    cap: &'static str,
    http: ReqwestClient,
    caps_tx: mpsc::Sender<(String, Llsd)>,
) {
    let Ok(response) = http
        .put(&cap_url)
        .header("Content-Type", "application/llsd+xml")
        .body(body)
        .send()
        .await
    else {
        report_caps_failure(&caps_tx, cap).await;
        return;
    };
    let Ok(text) = response.text().await else {
        report_caps_failure(&caps_tx, cap).await;
        return;
    };
    match parse_llsd_xml(&text) {
        Ok(llsd) => {
            deliver(&caps_tx, (cap.to_owned(), llsd)).await;
        }
        Err(_error) => report_caps_failure(&caps_tx, cap).await,
    }
}

/// Forwards the reply of an `ExtEnvironment` PUT or DELETE (read from
/// `reply_rx`, where the request's own helper delivered it) to `caps_tx` — or,
/// when the grid took the change without saying what the land has now, GETs
/// `refetch_url` and forwards that instead. OpenSim answers a set with a bare
/// `{success: true}`; a caller is owed the stored settings on either grid.
pub(crate) async fn settle_environment_change(
    mut reply_rx: mpsc::Receiver<(String, Llsd)>,
    refetch_url: String,
    http: ReqwestClient,
    caps_tx: mpsc::Sender<(String, Llsd)>,
) {
    while let Some((message, body)) = reply_rx.recv().await {
        if message == sl_proto::CAP_EXT_ENVIRONMENT
            && sl_proto::environment_reply_needs_refetch(&body)
        {
            get_caps_llsd(
                refetch_url.clone(),
                sl_proto::CAP_EXT_ENVIRONMENT,
                http.clone(),
                caps_tx.clone(),
            )
            .await;
        } else {
            deliver(&caps_tx, (message, body)).await;
        }
    }
}

/// Sends an HTTP PATCH of `body` to an AIS3 inventory capability URL (a folder /
/// item update or move) and forwards the LLSD reply to `caps_tx` tagged `cap`.
pub(crate) async fn patch_caps_llsd(
    cap_url: String,
    body: String,
    cap: &'static str,
    http: ReqwestClient,
    caps_tx: mpsc::Sender<(String, Llsd)>,
) {
    let Ok(response) = http
        .patch(&cap_url)
        .header("Content-Type", "application/llsd+xml")
        .body(body)
        .send()
        .await
    else {
        report_caps_failure(&caps_tx, cap).await;
        return;
    };
    let Ok(text) = response.text().await else {
        report_caps_failure(&caps_tx, cap).await;
        return;
    };
    match parse_llsd_xml(&text) {
        Ok(llsd) => {
            deliver(&caps_tx, (cap.to_owned(), llsd)).await;
        }
        Err(_error) => report_caps_failure(&caps_tx, cap).await,
    }
}

/// Sends an HTTP DELETE to an experience capability URL (the `Forget`
/// preference) and forwards the LLSD reply to `caps_tx` tagged `cap`.
pub(crate) async fn delete_caps_llsd(
    cap_url: String,
    cap: &'static str,
    http: ReqwestClient,
    caps_tx: mpsc::Sender<(String, Llsd)>,
) {
    let Ok(response) = http
        .delete(&cap_url)
        .header("Accept", "application/llsd+xml")
        .send()
        .await
    else {
        report_caps_failure(&caps_tx, cap).await;
        return;
    };
    let Ok(text) = response.text().await else {
        report_caps_failure(&caps_tx, cap).await;
        return;
    };
    match parse_llsd_xml(&text) {
        Ok(llsd) => {
            deliver(&caps_tx, (cap.to_owned(), llsd)).await;
        }
        Err(_error) => report_caps_failure(&caps_tx, cap).await,
    }
}

/// Sends the AIS3 `COPY` of a Library folder (`LibraryAPIv3`) to `cap_url`,
/// naming the agent's folder `destination` in the `Destination` header, and
/// forwards the LLSD reply to `caps_tx` tagged `reply_tag`: the copy is the
/// agent's own, so its reply is filed as an `InventoryAPIv3` answer rather
/// than as a Library one. A failure is reported against `cap`. Mirrors the
/// bevy `run_copy_caps_llsd`.
pub(crate) async fn copy_caps_llsd(
    cap_url: String,
    destination: String,
    cap: &'static str,
    reply_tag: &'static str,
    http: ReqwestClient,
    caps_tx: mpsc::Sender<(String, Llsd)>,
) {
    let Ok(method) = reqwest::Method::from_bytes(b"COPY") else {
        report_caps_failure(&caps_tx, cap).await;
        return;
    };
    let response = match http
        .request(method, &cap_url)
        .header("Accept", "application/llsd+xml")
        .header("Destination", destination)
        .send()
        .await
    {
        Ok(response) => response,
        Err(error) => {
            tracing::warn!(capability = cap, %error, "an AIS3 COPY could not be sent");
            report_caps_failure(&caps_tx, cap).await;
            return;
        }
    };
    let status = response.status();
    let Ok(text) = response.text().await else {
        report_caps_failure(&caps_tx, cap).await;
        return;
    };
    if !status.is_success() {
        tracing::warn!(capability = cap, %status, body = %text, "an AIS3 COPY was refused");
        report_caps_failure(&caps_tx, cap).await;
        return;
    }
    match parse_llsd_xml(&text) {
        Ok(llsd) => {
            deliver(&caps_tx, (reply_tag.to_owned(), llsd)).await;
        }
        Err(_error) => report_caps_failure(&caps_tx, cap).await,
    }
}

/// GETs a prim's contents over the `RequestTaskInventory` capability and
/// forwards the listing to `caps_tx` tagged [`CAP_REQUEST_TASK_INVENTORY`],
/// stamped with the prim asked about (the answer does not name it). A `304`,
/// the grid's "the listing you hold is current", is forwarded under
/// [`TASK_INVENTORY_UNCHANGED_TAG`] with the serial the request named.
/// Mirrors the bevy `run_task_inventory`.
///
/// A transient status is retried with the shared backoff, as every one-shot
/// capability GET is; any other failure is forwarded under
/// [`TASK_INVENTORY_FAILED_TAG`], on which the session reads the prim over UDP
/// instead.
pub(crate) async fn get_task_inventory(
    base: String,
    task: ObjectKey,
    held_serial: Option<i16>,
    http: ReqwestClient,
    caps_tx: mpsc::Sender<(String, Llsd)>,
) {
    let url = task_inventory_cap_url(&base, task, held_serial);
    for attempt in 0..=MAX_TRANSIENT_RETRIES {
        match http
            .get(&url)
            .header("Accept", "application/llsd+xml")
            .send()
            .await
        {
            Ok(response) if response.status() == reqwest::StatusCode::NOT_MODIFIED => {
                if let Some(serial) = held_serial {
                    let body = task_inventory_unchanged_body(task, serial);
                    deliver(&caps_tx, (TASK_INVENTORY_UNCHANGED_TAG.to_owned(), body)).await;
                    return;
                }
                tracing::warn!("a task inventory GET that named no serial was answered 304");
                break;
            }
            Ok(response) if is_transient_status(response.status()) => {
                tracing::debug!(
                    status = %response.status(),
                    attempt,
                    "a task inventory GET answered a transient status"
                );
            }
            Ok(response) if !response.status().is_success() => {
                tracing::warn!(status = %response.status(), "a task inventory GET was rejected");
                break;
            }
            Ok(response) => {
                let listing = match response.text().await {
                    Ok(text) => parse_llsd_xml(&text).ok(),
                    Err(_) => None,
                };
                if let Some(listing) = listing {
                    let stamped = stamp_task_inventory_cap_reply(listing, task);
                    deliver(&caps_tx, (CAP_REQUEST_TASK_INVENTORY.to_owned(), stamped)).await;
                    return;
                }
                tracing::warn!("a task inventory GET's answer could not be read");
                break;
            }
            Err(error) => {
                tracing::debug!(%error, attempt, "a task inventory GET failed");
            }
        }
        if attempt < MAX_TRANSIENT_RETRIES {
            tokio::time::sleep(transient_backoff(attempt)).await;
        }
    }
    let failed = task_inventory_failed_body(task, held_serial);
    deliver(&caps_tx, (TASK_INVENTORY_FAILED_TAG.to_owned(), failed)).await;
}

/// POSTs a `GetMetadata` request for the script `item` in the prim `task`
/// and forwards the answer to `caps_tx` tagged [`CAP_GET_METADATA`], stamped
/// with the two ids (the answer names neither). Mirrors the bevy
/// `run_script_metadata`.
pub(crate) async fn post_script_metadata(
    cap_url: String,
    task: ObjectKey,
    item: InventoryKey,
    http: ReqwestClient,
    caps_tx: mpsc::Sender<(String, Llsd)>,
) {
    let body = build_get_metadata_request(task, item);
    match crate::voice::post_cap_llsd(&cap_url, body, CAP_GET_METADATA, &http).await {
        Some(reply) => {
            let stamped = stamp_get_metadata_reply(reply, task, item);
            deliver(&caps_tx, (CAP_GET_METADATA.to_owned(), stamped)).await;
        }
        None => report_caps_failure(&caps_tx, CAP_GET_METADATA).await,
    }
}

/// How many times a profile image upload is tried, each time with a fresh
/// uploader, as the reference does (`post_profile_image`).
const PROFILE_IMAGE_ATTEMPTS: u32 = 3;

/// PUTs `body` to an `AgentProfile` URL — the agent's own profile, or its
/// notes about another avatar — and logs an answer the grid did not take.
/// Second Life answers a PUT `200` with no body, so there is nothing to hand
/// back.
pub(crate) async fn put_agent_profile(url: String, body: String, http: ReqwestClient) {
    match http
        .put(&url)
        .header("Content-Type", "application/llsd+xml")
        .header("Accept", "application/llsd+xml")
        .body(body)
        .send()
        .await
    {
        Ok(response) if response.status().is_success() => {}
        Ok(response) => {
            tracing::warn!(status = %response.status(), "a profile write was rejected");
        }
        Err(error) => tracing::warn!("a profile write could not be sent: {error}"),
    }
}

/// POSTs a display-name change to the `SetDisplayName` capability `url`,
/// with the `Accept-Language` the People API words its refusals in. The
/// grid answers over the event queue (`SetDisplayNameReply`), so only a
/// request it did not take is logged here.
pub(crate) async fn set_display_name(url: String, body: String, http: ReqwestClient) {
    match http
        .post(&url)
        .header("Content-Type", "application/llsd+xml")
        .header("Accept", "application/llsd+xml")
        .header("Accept-Language", "en")
        .body(body)
        .send()
        .await
    {
        Ok(response) if response.status().is_success() => {}
        Ok(response) => {
            tracing::warn!(status = %response.status(), "a display-name change was rejected");
        }
        Err(error) => tracing::warn!("a display-name change could not be sent: {error}"),
    }
}

/// Reads `classified`'s click counts over the `SearchStatRequest` capability
/// `url` and forwards the answer, stamped with the classified, over
/// `caps_tx` tagged [`CAP_SEARCH_STAT_REQUEST`].
pub(crate) async fn search_stat(
    url: String,
    classified: ClassifiedKey,
    http: ReqwestClient,
    caps_tx: mpsc::Sender<(String, Llsd)>,
) {
    match http
        .post(&url)
        .header("Content-Type", "application/llsd+xml")
        .header("Accept", "application/llsd+xml")
        .body(sl_proto::search_stat_request_body(classified))
        .send()
        .await
    {
        Ok(response) if response.status().is_success() => {
            let text = response.text().await.unwrap_or_default();
            match parse_llsd_xml(&text) {
                Ok(answer) => {
                    let stamped = stamp_search_stat_answer(answer, classified);
                    deliver(&caps_tx, (CAP_SEARCH_STAT_REQUEST.to_owned(), stamped)).await;
                }
                Err(error) => tracing::warn!("a classified's click counts did not parse: {error}"),
            }
        }
        Ok(response) => {
            tracing::warn!(status = %response.status(), "a classified's click counts were refused");
        }
        Err(error) => tracing::warn!("a classified's click counts could not be read: {error}"),
    }
}

/// Uploads `j2c` as the profile image `image` over the
/// `UploadAgentProfileImage` capability `url` — `None` where the region has
/// none — and hands the outcome over `caps_tx`, tagged
/// [`CAP_UPLOAD_AGENT_PROFILE_IMAGE`]: the new asset, or none (logged) where
/// every attempt failed.
pub(crate) async fn upload_profile_image(
    url: Option<String>,
    image: ProfileImage,
    j2c: Vec<u8>,
    http: ReqwestClient,
    caps_tx: mpsc::Sender<(String, Llsd)>,
) {
    let asset = match url {
        Some(url) => {
            let mut asset = None;
            for attempt in 1..=PROFILE_IMAGE_ATTEMPTS {
                match profile_image_attempt(&url, image, &j2c, &http).await {
                    Ok(new_asset) => {
                        asset = Some(new_asset);
                        break;
                    }
                    Err(why) => tracing::warn!(attempt, "a profile image upload failed: {why}"),
                }
            }
            asset
        }
        None => {
            tracing::warn!("the region has no UploadAgentProfileImage capability");
            None
        }
    };
    deliver(
        &caps_tx,
        (
            CAP_UPLOAD_AGENT_PROFILE_IMAGE.to_owned(),
            profile_image_upload_outcome(image, asset),
        ),
    )
    .await;
}

/// One attempt at a profile image upload: ask for an uploader, POST the
/// image to it, and read the asset it made.
async fn profile_image_attempt(
    url: &str,
    image: ProfileImage,
    j2c: &[u8],
    http: &ReqwestClient,
) -> Result<Uuid, String> {
    let first = http
        .post(url)
        .header("Content-Type", "application/llsd+xml")
        .header("Accept", "application/llsd+xml")
        .body(profile_image_upload_body(image))
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if !first.status().is_success() {
        return Err(format!("the uploader request answered {}", first.status()));
    }
    let answer = parse_llsd_xml(&first.text().await.map_err(|error| error.to_string())?)
        .map_err(|error| error.to_string())?;
    let uploader = answer
        .get("uploader")
        .and_then(Llsd::as_str)
        .ok_or("the uploader request named no uploader")?
        .to_owned();
    let second = http
        .post(&uploader)
        .header("Content-Type", "application/jp2")
        .header("Accept", "application/llsd+xml")
        .body(j2c.to_vec())
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if !second.status().is_success() {
        return Err(format!("the upload answered {}", second.status()));
    }
    let answer = parse_llsd_xml(&second.text().await.map_err(|error| error.to_string())?)
        .map_err(|error| error.to_string())?;
    if answer.get("state").and_then(Llsd::as_str) != Some("complete") {
        return Err("the upload did not complete".to_owned());
    }
    answer
        .get("new_asset")
        .and_then(|asset| match asset {
            Llsd::Uuid(id) => Some(*id),
            Llsd::String(text) => Uuid::parse_str(text).ok(),
            _ => None,
        })
        .ok_or_else(|| "the upload named no asset".to_owned())
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::expect_used,
        reason = "a failed expectation is the intended failure signal in a unit test"
    )]

    use super::get_llsd;
    use pretty_assertions::assert_eq;
    use sl_client_common::retry::MAX_TRANSIENT_RETRIES;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    /// The capability under test: the one whose one-shot fetch this retry exists
    /// for.
    const CAP: &str = sl_proto::CAP_SIMULATOR_FEATURES;

    /// A minimal `SimulatorFeatures` document the fetch must decode once the
    /// stub stops refusing.
    const FEATURES_BODY: &str = concat!(
        "<?xml version=\"1.0\" ?>",
        "<llsd><map><key>MeshRezEnabled</key><boolean>1</boolean></map></llsd>"
    );

    /// A client that ignores every proxy — the crate's own
    /// `http_proxy::client_builder` reads a process-global the sibling
    /// `proxy_lifecycle` test installs, and these tests must reach the loopback
    /// stub whatever order the harness runs them in — and gives up on a
    /// request after [`REQUEST_TIMEOUT`], so a stub that stops answering fails
    /// the test rather than holding it.
    fn direct_client() -> reqwest::Client {
        untimed_direct_client_builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .expect("a direct client builds")
    }

    /// [`direct_client`]'s builder without the request timeout, for a test on
    /// a paused clock: there the timeout's timer is the next one due whenever
    /// the runtime waits on the loopback socket, so the clock would be
    /// advanced straight to it and every request would time out. That test's
    /// bound is the retry budget it asserts.
    fn untimed_direct_client_builder() -> reqwest::ClientBuilder {
        reqwest::Client::builder().no_proxy()
    }

    /// How long [`direct_client`] waits for one request.
    const REQUEST_TIMEOUT: core::time::Duration = core::time::Duration::from_secs(30);

    /// A stub capability server: it answers `refusals` requests with the
    /// `refusal` status line before serving [`FEATURES_BODY`], counting every
    /// request in `served`. Each answer closes its connection, so one request is
    /// one connection and the count is exact.
    async fn serve_after_refusals(
        listener: TcpListener,
        refusals: usize,
        refusal: &'static str,
        served: Arc<AtomicUsize>,
    ) {
        loop {
            let Ok((mut stream, _peer)) = listener.accept().await else {
                return;
            };
            let seen = served.fetch_add(1, Ordering::SeqCst);
            // One read is enough for a bare GET head; the answer does not depend
            // on it, so a short read is harmless.
            let mut head = [0_u8; 1024];
            let _read = stream.read(&mut head).await;
            let answer = if seen < refusals {
                format!(
                    "HTTP/1.1 {refusal}\r\nContent-Length: 0\r\nRetry-After: 5\r\nConnection: close\r\n\r\n"
                )
            } else {
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/llsd+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{FEATURES_BODY}",
                    FEATURES_BODY.len()
                )
            };
            stream.write_all(answer.as_bytes()).await.ok();
            stream.shutdown().await.ok();
        }
    }

    /// Starts the stub on a loopback port and returns its URL plus the counter
    /// of requests it has answered.
    async fn start_stub(refusals: usize, refusal: &'static str) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a loopback port binds");
        let address = listener.local_addr().expect("the bound port is readable");
        let served = Arc::new(AtomicUsize::new(0));
        let _server = tokio::spawn(serve_after_refusals(
            listener,
            refusals,
            refusal,
            Arc::clone(&served),
        ));
        (format!("http://{address}/cap/features"), served)
    }

    /// The bug this retry exists for: OpenSim answers the `SimulatorFeatures`
    /// GET `503` until the agent has a `ScenePresence`, which is *after* the
    /// runtime fires it. The fetch must keep asking and decode the document the
    /// moment it is served — a one-shot GET loses that race every time.
    #[tokio::test]
    async fn a_transient_refusal_is_retried_until_the_document_arrives() {
        let (url, served) = start_stub(2, "503 Service Unavailable").await;
        let http = direct_client();

        let llsd = get_llsd(&url, CAP, &http)
            .await
            .expect("the document arrives");

        let features = sl_proto::parse_simulator_features(&llsd).expect("the document decodes");
        assert_eq!(
            features.mesh_rez_enabled,
            Some(true),
            "the served flags are decoded"
        );
        assert_eq!(
            served.load(Ordering::SeqCst),
            3,
            "two refusals then the answer"
        );
    }

    /// A rejection that is not transient will not change on the next ask, so it
    /// fails the fetch at once rather than spending the retry budget on it.
    #[tokio::test]
    async fn a_hard_rejection_is_not_retried() {
        let (url, served) = start_stub(1, "404 Not Found").await;
        let http = direct_client();

        assert!(
            get_llsd(&url, CAP, &http).await.is_none(),
            "a 404 fails the fetch"
        );
        assert_eq!(served.load(Ordering::SeqCst), 1, "asked exactly once");
    }

    /// The retry is bounded: an endpoint that refuses forever costs the budget
    /// and no more, then reports failure. Time is paused so the backoffs cost no
    /// wall clock.
    #[tokio::test(start_paused = true)]
    async fn a_permanent_refusal_exhausts_the_budget_and_stops() {
        let (url, served) = start_stub(usize::MAX, "503 Service Unavailable").await;
        let http = untimed_direct_client_builder()
            .build()
            .expect("a direct client builds");

        assert!(
            get_llsd(&url, CAP, &http).await.is_none(),
            "a refusal that never lifts fails the fetch"
        );
        assert_eq!(
            served.load(Ordering::SeqCst),
            usize::try_from(MAX_TRANSIENT_RETRIES).expect("the retry budget fits a usize") + 1,
            "the first ask plus one per retry, and no more"
        );
    }
}
