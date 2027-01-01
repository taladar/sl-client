//! The **SLURL parse & action dispatcher** (`viewer-slurl-parse-dispatch`): the
//! registry that turns a recognised Second Life URL into a viewer action.
//!
//! # The two halves
//!
//! Parsing already lives in [`sl_viewer_platform::url_linkify`] — the shared matcher that turns
//! a run of text into [`LinkTarget`]s, faithful to the reference `LLUrlRegistry`.
//! This module is the **other half**, the reference `LLURLDispatcher` /
//! `LLCommandHandler` family: it takes a parsed [`LinkTarget`] and routes it to a
//! registered handler — open a profile, start an IM, teleport, centre the world
//! map, mute a resident.
//!
//! # Sources
//!
//! A SLURL reaches the dispatcher from several places, all funnelled through the
//! one routing core (`route_target`):
//!
//! - **in-app clicks** — a link the user clicks in chat, a notification, a
//!   profile: the [`crate::linkified_text`] widget emits [`LinkActivated`], which
//!   `dispatch_link_activations` routes (skipping plain web links, which the
//!   widget opens itself — the reference internal/external browser split).
//! - **raw strings** — whoever holds a URL rather than a parsed link raises
//!   [`DispatchSlurl`]: a page the viewer shows, the `mapto` chat command, and
//!   the desktop, whose click on a `secondlife://` link reaches the viewer as
//!   an argument or over the session bus
//!   ([`sl_viewer_platform::slurl_handoff`]).
//!
//! What the desktop hands over before the agent is anywhere is parked in
//! [`ParkedSlurl`] and dispatched on arrival, unless the login takes it first:
//! a location is where to log in ([`start_of`]).
//!
//! # What an untrusted URL may do
//!
//! A URL the agent did not ask for in the viewer ([`SlurlOrigin`]) may come
//! from any web page, so it gets what the reference's `LLCommandHandler` gives
//! an untrusted browser. A location is shown. A command that only opens
//! something runs once in five seconds (`UNTRUSTED_PERIOD`), and the rest are
//! dropped (`ThrottledSLURL`). One that does something to another resident or
//! an object is refused (`BlockedSLURL`). Each is said once a session. The one
//! difference: the reference refuses an untrusted `app/teleport` too, while
//! here it asks the same question it asks of a clicked one.
//!
//! # Links to another grid
//!
//! A link may name its grid. One naming the grid the agent is on is an
//! ordinary link; one naming another cannot be followed from here and says so
//! (`CantTeleportToGrid`).
//!
//! # Location handlers (region name → destination)
//!
//! A location SLURL (`secondlife://Region/x/y/z`, a `maps.secondlife.com` link,
//! or the `app/region|teleport|worldmap` apps) names its destination by **region
//! name**, which must be resolved to a grid position before the viewer can act —
//! the reference `LLWorldMapMessage::sendNamedRegionRequest` round trip. The
//! dispatcher fires [`Command::RequestMapByName`] and parks the request in
//! `PendingLocations`; `drive_location_resolves` completes it when the
//! matching `MapBlockReply` ([`SlSessionEvent::MapBlock`]) lands — teleporting
//! (through the shared [`issue_teleport`] backend, so it drives the same progress
//! overlay every teleport surface uses) or centring the world map
//! ([`OpenWorldMap`]). A parcel link (`app/parcel/<id>/about`) resolves its
//! anchor the same way through [`Command::RequestParcelInfo`] /
//! [`SlSessionEvent::ParcelDetails`] (`drive_parcel_resolves`).
//!
//! A bare **teleport** app link (`app/teleport/...`) is guarded behind a
//! confirmation (the reference `TeleportViaSLAPP` alert), so a hostile chat line
//! cannot teleport the agent on a single click; the other location forms open the
//! **world map** centred on the destination (the roadmap routing for this
//! project's map/parcel handlers) rather than teleporting.
//!
//! # Split of responsibilities
//!
//! The `agent/.../inspect`, `objectim` and `app/object/.../inspect` targets — the
//! mini-inspector popups — are handled by [`sl_viewer_notices::inspector_popup`]
//! ([[viewer-inspector-popups]]); this dispatcher deliberately leaves them alone
//! so the two consumers partition the [`LinkActivated`] stream cleanly.
//!
//! Reference (Firestorm, read-only): `llurldispatcher` (the region / teleport /
//! grid dispatch), `llcommandhandler` (the `app/` command registry),
//! `llpanelprofile` `LLAgentHandler` (the agent verbs), `llgroupactions`
//! `LLGroupHandler`, `llpanelplaces` `LLParcelHandler`, `llviewerregion`
//! `LLRegionHandler`, `llfloaterworldmap` (`LLWorldMapHandler`), `llurlaction`.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use sl_client_bevy::{
    AgentKey, Command, MuteType, RegionCoordinates, RegionHandle, SlCommand, SlEvent, SlIdentity,
    SlSessionEvent, StartLocation, Vector,
};
use sl_viewer_settings::AccountContext;

use crate::intents::OpenAvatarProfile;
use crate::intents::OpenGroupProfile;
use crate::intents::OpenWebBrowser;
use crate::intents::OpenWorldMap;
use crate::intents::RequestFriendship;
use crate::intents::{BeginTeleportFlow, TeleportTarget, issue_teleport};
use crate::intents::{ConversationKey, OpenConversation};
use crate::intents::{DispatchSlurl, SlurlOrigin};
use crate::intents::{RequestBlock, RequestUnblock};
use crate::linkified_text::LinkActivated;
use crate::notifications::{NotificationResponse, OkCancel, ShowNotification, TemplateRef};
use crate::world_api::AvatarState;
use crate::world_api::rlv_gate::RlvGate;
use sl_viewer_platform::system_browser::{ExternalUrl, open_in_system_browser};
use sl_viewer_platform::url_linkify::{
    Grid, LinkMatch, LinkTarget, LocationCoords, LocationKind, TextRun, is_same_grid, linkify,
    parse_slurl,
};

/// The catalogue template the teleport-SLURL confirmation raises (the reference
/// `TeleportViaSLAPP` alert). Answered "Teleport" resolves the region and jumps;
/// "Cancel" (or a dismiss) drops the parked destination. The affirmative is
/// the stable reference `OK` functor name; only its label reads "Teleport".
pub const TELEPORT_VIA_SLAPP_TEMPLATE: TemplateRef<OkCancel> = TemplateRef::new("TeleportViaSLAPP");

/// How long a parked region / parcel resolution waits for its reply before it is
/// abandoned, in seconds — a slow or missing `MapBlockReply` must not leak a
/// pending entry forever.
const RESOLVE_TIMEOUT_SECONDS: f64 = 30.0;

/// The default region-local arrival coordinate for an axis a location SLURL
/// omitted — the region centre for X / Y, matching the reference's `(128, 128, 0)`
/// fallback.
const DEFAULT_HORIZONTAL: i32 = 128;

/// The largest region-local horizontal coordinate (metres), so an arrival on the
/// far edge stays inside the region.
const MAX_HORIZONTAL: i32 = 255;

/// The largest altitude (Z) a SLURL arrival is clamped to, in metres — generous
/// headroom over a region's build ceiling, and within `i16` so the metre value
/// converts to `f32` without a lossy cast.
const MAX_ALTITUDE: i32 = 8192;

/// One region-edge length, in metres — the grid-index → global-metre scale.
const REGION_SIZE_METERS: f64 = 256.0;

/// How long after one untrusted command the next is dropped, in seconds — the
/// reference's `THROTTLE_PERIOD`.
const UNTRUSTED_PERIOD: f64 = 5.0;

// ---------------------------------------------------------------------------
// A URL from outside, before the agent is in a region.
// ---------------------------------------------------------------------------

/// The URL the desktop handed this viewer, by its command line or from another
/// process, while the agent was in no region yet. Dispatched on arrival. Only
/// the newest is kept: a second click is a second thought.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct ParkedSlurl(pub Option<String>);

/// Where `link` says to log in, with the grid it names, if it is a location: a
/// SLURL or a map link. The `app/` links are commands, which need an agent
/// that is already somewhere.
///
/// The coordinates are not held to a standard region's size, as an OpenSim
/// region may be larger; the grid places an arrival it cannot grant.
#[must_use]
pub fn start_of(link: &LinkMatch) -> Option<(&Grid, StartLocation)> {
    let LinkTarget::Location {
        kind: LocationKind::Slurl | LocationKind::MapUrl,
        grid,
        region,
        coords,
    } = &link.target
    else {
        return None;
    };
    let axis = |coord: Option<i32>, default: i32| region_local(coord, default, MAX_ALTITUDE);
    (!region.is_empty()).then(|| {
        (
            grid,
            StartLocation::region(
                region.clone(),
                RegionCoordinates::new(
                    axis(coords.x, DEFAULT_HORIZONTAL),
                    axis(coords.y, DEFAULT_HORIZONTAL),
                    axis(coords.z, 0),
                ),
            ),
        )
    })
}

// ---------------------------------------------------------------------------
// What an untrusted URL may do.
// ---------------------------------------------------------------------------

/// What is allowed of a link the agent did not click in the viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Untrusted {
    /// Always: it only shows a place.
    Allowed,
    /// Once in [`UNTRUSTED_PERIOD`]: it opens something.
    Throttled,
    /// Never: it does something to somebody or something.
    Blocked,
}

/// What an untrusted link to `target` may do: the access classes the
/// reference's command handlers register with, and `LLAgentHandler`'s own list
/// of verbs.
fn untrusted_access(target: &LinkTarget) -> Untrusted {
    match target {
        LinkTarget::Location {
            kind: LocationKind::Slurl | LocationKind::MapUrl,
            ..
        } => Untrusted::Allowed,
        LinkTarget::Agent { action, .. } if acts_on_agent(action) => Untrusted::Blocked,
        LinkTarget::ObjectAction { .. } | LinkTarget::Web { .. } => Untrusted::Blocked,
        LinkTarget::Location { .. }
        | LinkTarget::Agent { .. }
        | LinkTarget::Group { .. }
        | LinkTarget::Parcel { .. }
        | LinkTarget::Object { .. }
        | LinkTarget::Experience { .. } => Untrusted::Throttled,
    }
}

/// Whether the agent link verb `action` does more than show a profile.
fn acts_on_agent(action: &str) -> bool {
    [
        "im",
        "offerteleport",
        "requestfriend",
        "mute",
        "unmute",
        "pay",
    ]
    .iter()
    .any(|verb| action.eq_ignore_ascii_case(verb))
}

/// The untrusted commands of this session.
#[derive(Resource, Debug, Default)]
struct UntrustedSlurls {
    /// When the last one ran, in seconds.
    last: Option<f64>,
    /// Whether the user has been told that one was blocked.
    told_blocked: bool,
    /// Whether the user has been told that one was throttled.
    told_throttled: bool,
}

impl UntrustedSlurls {
    /// Whether an untrusted link to `target` may be followed at `now`; if not,
    /// the notification to raise, the first time only.
    fn admit(&mut self, target: &LinkTarget, now: f64) -> Result<(), Option<&'static str>> {
        match untrusted_access(target) {
            Untrusted::Allowed => Ok(()),
            Untrusted::Blocked => {
                Err((!core::mem::replace(&mut self.told_blocked, true)).then_some("BlockedSLURL"))
            }
            Untrusted::Throttled => {
                if self.last.is_some_and(|last| now < last + UNTRUSTED_PERIOD) {
                    return Err((!core::mem::replace(&mut self.told_throttled, true))
                        .then_some("ThrottledSLURL"));
                }
                self.last = Some(now);
                Ok(())
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Parked location / parcel resolutions.
// ---------------------------------------------------------------------------

/// What a resolved location does once its region is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LocationAction {
    /// Teleport the agent to the destination (a confirmed `app/teleport` link).
    Teleport,
    /// Centre the world map on the destination (every other location form).
    ShowOnMap,
}

/// A location awaiting its region-name resolution: the destination it names and
/// what to do once the `MapBlockReply` arrives.
#[derive(Debug, Clone)]
struct PendingLocation {
    /// The destination region name (as it will match a `MapBlockReply` name,
    /// case-insensitively).
    region: String,
    /// The region-local arrival coordinates the SLURL supplied.
    coords: LocationCoords,
    /// What to do once resolved.
    action: LocationAction,
    /// The absolute time (seconds) after which the request is abandoned.
    deadline: f64,
}

/// A parcel awaiting its `ParcelInfoReply`: once the anchor's global position is
/// known, the world map centres there (the reference `app/parcel/<id>/about`
/// place lookup, routed here to the world map).
#[derive(Debug, Clone, Copy)]
struct PendingParcel {
    /// The grid-wide parcel id being resolved.
    parcel_id: sl_client_bevy::ParcelKey,
    /// The absolute time (seconds) after which the request is abandoned.
    deadline: f64,
}

/// The dispatcher's parked async resolutions and the single outstanding teleport
/// confirmation.
#[derive(Resource, Debug, Default)]
struct PendingLocations {
    /// Region-name resolutions in flight.
    locations: Vec<PendingLocation>,
    /// Parcel-anchor resolutions in flight.
    parcels: Vec<PendingParcel>,
    /// The destination a raised [`TELEPORT_VIA_SLAPP_TEMPLATE`] confirm is
    /// guarding — a single slot: a second teleport link (before the first is
    /// answered) replaces it, matching the reference's one-at-a-time modal alert.
    teleport_confirm: Option<(String, LocationCoords)>,
}

// ---------------------------------------------------------------------------
// Plugin.
// ---------------------------------------------------------------------------

/// Wires the SLURL dispatcher: the routing systems, the async region / parcel
/// resolvers, the teleport-confirmation reader, and the parked URL.
#[derive(Debug, Clone, Copy, Default)]
pub struct SlurlDispatchPlugin;

impl Plugin for SlurlDispatchPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<DispatchSlurl>()
            .init_resource::<ParkedSlurl>()
            .init_resource::<UntrustedSlurls>()
            .init_resource::<PendingLocations>()
            .add_systems(
                Update,
                (
                    dispatch_parked_slurl.before(dispatch_external_slurls),
                    dispatch_link_activations,
                    dispatch_external_slurls,
                    handle_teleport_confirmations,
                    drive_location_resolves,
                    drive_parcel_resolves,
                ),
            );
    }
}

// ---------------------------------------------------------------------------
// The routing core.
// ---------------------------------------------------------------------------

/// The message channels the router writes to, grouped so the routing systems stay
/// within Bevy's per-system parameter budget.
#[derive(SystemParam)]
struct DispatchOut<'w> {
    /// Open an avatar profile floater.
    profiles: MessageWriter<'w, OpenAvatarProfile>,
    /// Open a group profile floater.
    group_profiles: MessageWriter<'w, OpenGroupProfile>,
    /// Open / select an IM conversation.
    conversations: MessageWriter<'w, OpenConversation>,
    /// Raise a confirmation (the teleport-SLURL guard).
    notifications: MessageWriter<'w, ShowNotification>,
    /// Send a protocol command (name / map / parcel requests).
    commands: MessageWriter<'w, SlCommand>,
    /// Ask for a block — the guarded channel every Block affordance uses.
    blocks: MessageWriter<'w, RequestBlock>,
    /// Ask for an unblock, removed under the name the entry is filed under.
    unblocks: MessageWriter<'w, RequestUnblock>,
    /// Ask to offer friendship — the prompted channel every Add Friend
    /// affordance uses.
    friendships: MessageWriter<'w, RequestFriendship>,
    /// Open the embedded web browser (a trusted web SLURL from an external
    /// source).
    browsers: MessageWriter<'w, OpenWebBrowser>,
}

/// What routing a link reads, beside the link.
#[derive(SystemParam)]
struct RouteFacts<'w> {
    /// The names of the residents around.
    avatars: Res<'w, AvatarState>,
    /// The clock the pending resolutions time out on.
    time: Res<'w, Time>,
    /// The login, which says which grid this is.
    account: Option<Res<'w, AccountContext>>,
}

impl RouteFacts<'_> {
    /// The current grid's host, or empty before a login.
    fn grid(&self) -> &str {
        self.account
            .as_ref()
            .map_or("", |account| account.grid.as_str())
    }

    /// The grid `link_grid` names, unless it is this one.
    fn other_grid<'link>(&self, link_grid: &'link Grid) -> Option<&'link str> {
        link_grid
            .as_deref()
            .filter(|link_grid| !is_same_grid(link_grid, self.grid()))
    }
}

/// The grid a link names, if its kind can name one.
const fn grid_of_target(target: &LinkTarget) -> Option<&Grid> {
    match target {
        LinkTarget::Web { .. } => None,
        LinkTarget::Agent { grid, .. }
        | LinkTarget::Group { grid, .. }
        | LinkTarget::Parcel { grid, .. }
        | LinkTarget::Object { grid, .. }
        | LinkTarget::ObjectAction { grid, .. }
        | LinkTarget::Experience { grid, .. }
        | LinkTarget::Location { grid, .. } => Some(grid),
    }
}

/// Route a parsed [`LinkTarget`] to its handler. `allow_web` opens plain web
/// links here (a raw string the agent asked for); it is `false` for an in-app
/// click, where [`crate::linkified_text`] has already opened the web link itself.
/// `url` is the canonical link URL, used for a web open and for logging.
fn route_target(
    target: &LinkTarget,
    url: &str,
    out: &mut DispatchOut,
    pending: &mut PendingLocations,
    facts: &RouteFacts,
    allow_web: bool,
) {
    let now = facts.time.elapsed_secs_f64();
    if let Some(grid) = grid_of_target(target).and_then(|grid| facts.other_grid(grid)) {
        info!("slurl: {url} is on the grid {grid}, not on this one");
        out.notifications.write(
            ShowNotification::new("CantTeleportToGrid")
                .arg("SLURL", url)
                .arg("GRID", grid)
                .arg("CURRENT_GRID", facts.grid()),
        );
        return;
    }
    match target {
        LinkTarget::Web { trusted } => {
            if allow_web {
                open_web(url, *trusted, out);
            }
        }
        LinkTarget::Agent { key, action, .. } => {
            route_agent(*key, action, out, &facts.avatars);
        }
        LinkTarget::Group { key, .. } => {
            out.group_profiles.write(OpenGroupProfile { group: *key });
        }
        LinkTarget::Parcel { key, .. } => {
            request_parcel(*key, out, pending, now);
        }
        LinkTarget::Location {
            kind,
            region,
            coords,
            ..
        } => {
            route_location(*kind, region, *coords, out, pending, now);
        }
        // The inspector popups own the object targets ([[viewer-inspector-popups]]);
        // the dispatcher deliberately leaves them for that consumer.
        LinkTarget::Object { .. } | LinkTarget::ObjectAction { .. } => {
            debug!("slurl: {url} routed by the inspector, not the dispatcher");
        }
        LinkTarget::Experience { .. } => {
            info!("slurl: experience profiles are not yet supported ({url})");
            say_unsupported(out);
        }
    }
}

/// Tell the user that the viewer does not know what the link asks for.
fn say_unsupported(out: &mut DispatchOut) {
    out.notifications
        .write(ShowNotification::new("UnsupportedCommandSLURL"));
}

/// Route an `app/agent/<id>/<verb>` link, mirroring the reference `LLAgentHandler`
/// verbs the viewer can act on. The `inspect` verb is the inspector popup's
/// (handled elsewhere); every unrecognised or name-style verb opens the full
/// profile, matching the common "click a resident name → profile" behaviour.
fn route_agent(agent: AgentKey, action: &str, out: &mut DispatchOut, avatars: &AvatarState) {
    match action.to_ascii_lowercase().as_str() {
        // The inspector popup owns `inspect` — never reached here (the router
        // sends `Object`/inspect targets to that consumer), but guarded anyway.
        "inspect" => {}
        "im" => {
            out.conversations.write(OpenConversation {
                key: ConversationKey::Direct(agent),
            });
        }
        "offerteleport" => {
            out.commands.write(SlCommand(Command::OfferTeleport {
                targets: vec![agent],
                message: String::new(),
            }));
        }
        "requestfriend" => {
            // The prompted path (`sl_viewer_people::add_friend`) asks for the
            // offer's message and confirms the send.
            out.friendships.write(RequestFriendship::one(agent));
        }
        "mute" => {
            let name = avatars
                .name_of(agent)
                .map(ToOwned::to_owned)
                .unwrap_or_default();
            out.blocks
                .write(RequestBlock::new(agent.uuid(), name, MuteType::Agent));
        }
        "unmute" => {
            let name = avatars
                .name_of(agent)
                .map(ToOwned::to_owned)
                .unwrap_or_default();
            out.unblocks.write(RequestUnblock::new(agent.uuid(), name));
        }
        "pay" => {
            // Avatar pay is not wired yet (the pie-menu Pay slice is a
            // placeholder too); do not silently no-op the click misleadingly.
            info!("slurl: avatar pay is not yet supported");
            say_unsupported(out);
        }
        // about / mention / completename / displayname / username / anything
        // else: open the full profile.
        _profile => {
            out.profiles.write(OpenAvatarProfile { agent });
        }
    }
}

/// Route a location SLURL by its form: a confirmed teleport for the `app/teleport`
/// app, otherwise open the world map centred on the destination. Both need the
/// region name resolved first, so the work is parked in `PendingLocations`.
fn route_location(
    kind: LocationKind,
    region: &str,
    coords: LocationCoords,
    out: &mut DispatchOut,
    pending: &mut PendingLocations,
    now: f64,
) {
    if region.is_empty() {
        debug!("slurl: location link has no region name");
        return;
    }
    match kind {
        LocationKind::Teleport => {
            // Guard a teleport behind the reference confirmation, so a hostile
            // chat link cannot jump the agent on one click. The destination is
            // parked in a single slot until the confirm is answered.
            pending.teleport_confirm = Some((region.to_owned(), coords));
            out.notifications.write(
                ShowNotification::new(TELEPORT_VIA_SLAPP_TEMPLATE.name())
                    .arg("LOCATION", location_label(region, coords)),
            );
        }
        LocationKind::Slurl
        | LocationKind::MapUrl
        | LocationKind::Region
        | LocationKind::WorldMap => {
            park_location(region, coords, LocationAction::ShowOnMap, out, pending, now);
        }
    }
}

/// Park a region-name resolution and fire its `MapBlockReply` request.
fn park_location(
    region: &str,
    coords: LocationCoords,
    action: LocationAction,
    out: &mut DispatchOut,
    pending: &mut PendingLocations,
    now: f64,
) {
    out.commands.write(SlCommand(Command::RequestMapByName {
        name: region.to_owned(),
    }));
    pending.locations.push(PendingLocation {
        region: region.to_owned(),
        coords,
        action,
        deadline: now + RESOLVE_TIMEOUT_SECONDS,
    });
}

/// Park a parcel-anchor resolution and fire its `ParcelInfoReply` request.
fn request_parcel(
    parcel_id: sl_client_bevy::ParcelKey,
    out: &mut DispatchOut,
    pending: &mut PendingLocations,
    now: f64,
) {
    out.commands
        .write(SlCommand(Command::RequestParcelInfo { parcel_id }));
    pending.parcels.push(PendingParcel {
        parcel_id,
        deadline: now + RESOLVE_TIMEOUT_SECONDS,
    });
}

/// Open a plain web link — the embedded browser for a trusted Second Life host,
/// the system browser otherwise (the reference internal/external split).
///
/// The URL here is whatever a `secondlife:///` link carried, i.e. remote data,
/// so the external branch passes it through the sink's scheme allowlist
/// ([`ExternalUrl`]) rather than handing the desktop a string.
fn open_web(url: &str, trusted: bool, out: &mut DispatchOut) {
    if trusted {
        out.browsers
            .write(OpenWebBrowser::new_window(Some(url.to_owned())));
    } else if let Ok(url) = ExternalUrl::parse(url)
        .inspect_err(|error| warn!("SLURL web link not opened in the system browser: {error}"))
    {
        open_in_system_browser(&url);
    }
}

// ---------------------------------------------------------------------------
// Routing systems.
// ---------------------------------------------------------------------------

/// Route every in-app link click ([`LinkActivated`]) — the chat / notification /
/// profile link surfaces. Plain web links are skipped (the widget opened them).
fn dispatch_link_activations(
    mut activated: MessageReader<LinkActivated>,
    mut out: DispatchOut,
    mut pending: ResMut<PendingLocations>,
    facts: RouteFacts,
) {
    for event in activated.read() {
        route_target(
            &event.target,
            &event.url,
            &mut out,
            &mut pending,
            &facts,
            false,
        );
    }
}

/// Route every raw SLURL ([`DispatchSlurl`]): parse the string and route its
/// link. One the agent asked for may be a web link, since no widget opened it;
/// any other passes [`UntrustedSlurls`] first. What the desktop hands over
/// before the agent is in a region is parked.
fn dispatch_external_slurls(
    mut requests: MessageReader<DispatchSlurl>,
    mut out: DispatchOut,
    mut links: MessageWriter<LinkActivated>,
    (mut pending, mut untrusted, mut parked): (
        ResMut<PendingLocations>,
        ResMut<UntrustedSlurls>,
        ResMut<ParkedSlurl>,
    ),
    facts: RouteFacts,
    identity: Option<Res<SlIdentity>>,
) {
    let now = facts.time.elapsed_secs_f64();
    let in_region = is_in_region(identity.as_deref());
    for request in requests.read() {
        if request.origin == SlurlOrigin::System && !in_region {
            info!("slurl: keeping {} until the agent is there", request.url);
            parked.0 = Some(request.url.clone());
            continue;
        }
        let trusted = request.origin.is_trusted();
        let link = if trusted {
            first_link(&request.url)
        } else {
            parse_slurl(&request.url)
        };
        let Some(link) = link else {
            info!("slurl: no recognised link in {}", request.url);
            say_unsupported(&mut out);
            continue;
        };
        if !trusted && let Err(notice) = untrusted.admit(&link.target, now) {
            info!("slurl: {} refused, as it is not trusted", link.url);
            if let Some(notice) = notice {
                out.notifications.write(ShowNotification::new(notice));
            }
            continue;
        }
        if matches!(
            link.target,
            LinkTarget::Object { .. } | LinkTarget::ObjectAction { .. }
        ) && grid_of_target(&link.target).is_none_or(|grid| facts.other_grid(grid).is_none())
        {
            // The inspector's, which reads the clicked links.
            links.write(LinkActivated {
                target: link.target,
                url: link.url,
            });
            continue;
        }
        route_target(
            &link.target,
            &link.url,
            &mut out,
            &mut pending,
            &facts,
            trusted,
        );
    }
}

/// Whether the agent is in a region, where a location can be resolved.
fn is_in_region(identity: Option<&SlIdentity>) -> bool {
    identity.is_some_and(|identity| identity.region_handle.is_some())
}

/// The teleport confirmation's answer: on "Teleport" resolve the parked
/// destination and jump; on cancel / dismiss drop it.
fn handle_teleport_confirmations(
    mut responses: MessageReader<NotificationResponse>,
    mut out: DispatchOut,
    mut pending: ResMut<PendingLocations>,
    time: Res<Time>,
) {
    let now = time.elapsed_secs_f64();
    for response in responses.read() {
        if !response.is_for(TELEPORT_VIA_SLAPP_TEMPLATE) {
            continue;
        }
        let Some((region, coords)) = pending.teleport_confirm.take() else {
            continue;
        };
        if response.answer(TELEPORT_VIA_SLAPP_TEMPLATE) == Some(OkCancel::Ok) {
            park_location(
                &region,
                coords,
                LocationAction::Teleport,
                &mut out,
                &mut pending,
                now,
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Async resolvers.
// ---------------------------------------------------------------------------

/// Complete parked region-name resolutions as their `MapBlockReply` lands
/// ([`SlSessionEvent::MapBlock`]), and drop the timed-out ones. Reads the map
/// replies directly (broadcast alongside the world-map floater's own reader), so
/// the dispatcher needs no coupling to the floater's model.
fn drive_location_resolves(
    mut events: MessageReader<SlEvent>,
    mut pending: ResMut<PendingLocations>,
    mut out: LocationOut,
    time: Res<Time>,
) {
    // Collect this frame's resolved region names → (grid position, handle).
    let mut resolved: Vec<(String, u32, u32, RegionHandle)> = Vec::new();
    for event in events.read() {
        if let SlSessionEvent::MapBlock(info) = &event.0
            && let Some(name) = info.name.as_ref()
        {
            resolved.push((
                name.to_string(),
                info.grid_coordinates.x(),
                info.grid_coordinates.y(),
                info.region_handle,
            ));
        }
    }
    let now = time.elapsed_secs_f64();
    pending.locations.retain(|location| {
        if let Some((_name, grid_x, grid_y, handle)) = resolved
            .iter()
            .find(|(name, _x, _y, _handle)| name.eq_ignore_ascii_case(&location.region))
        {
            complete_location(location, *grid_x, *grid_y, *handle, &mut out);
            return false;
        }
        if now >= location.deadline {
            info!(
                "slurl: region '{}' did not resolve; dropping",
                location.region
            );
            return false;
        }
        true
    });
}

/// Where a resolved location goes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the teleport (asked of RLV
/// first) or the world map.
#[derive(bevy::ecs::system::SystemParam)]
struct LocationOut<'w, 's> {
    /// The wire.
    commands: MessageWriter<'w, SlCommand>,
    /// The world map a Show on Map centres.
    world_map: MessageWriter<'w, OpenWorldMap>,
    /// The teleport overlay.
    begin: MessageWriter<'w, BeginTeleportFlow>,
    /// What RLV leaves of teleporting.
    rlv: RlvGate<'w, 's>,
    /// Where a refused teleport's notice is raised.
    world: Commands<'w, 's>,
}

/// Act on a resolved location: teleport to it (through the shared backend, so the
/// progress overlay opens) or centre the world map on it.
fn complete_location(
    location: &PendingLocation,
    grid_x: u32,
    grid_y: u32,
    handle: RegionHandle,
    out: &mut LocationOut,
) {
    let LocationOut {
        commands,
        world_map,
        begin,
        rlv,
        world,
    } = out;
    match location.action {
        LocationAction::Teleport => {
            let position = RegionCoordinates::new(
                region_local(location.coords.x, DEFAULT_HORIZONTAL, MAX_HORIZONTAL),
                region_local(location.coords.y, DEFAULT_HORIZONTAL, MAX_HORIZONTAL),
                region_local(location.coords.z, 0, MAX_ALTITUDE),
            );
            let label = format!(
                "{} ({:.0}, {:.0})",
                location.region,
                position.x(),
                position.y()
            );
            if !rlv.check_teleport_to(handle, &position, world) {
                return;
            }
            issue_teleport(
                commands,
                begin,
                TeleportTarget {
                    region_handle: handle,
                    position,
                    look_at: Vector {
                        x: 1.0,
                        y: 0.0,
                        z: 0.0,
                    },
                },
                Some(label),
            );
        }
        LocationAction::ShowOnMap => {
            world_map.write(OpenWorldMap {
                east: global_axis(
                    grid_x,
                    location.coords.x,
                    DEFAULT_HORIZONTAL,
                    MAX_HORIZONTAL,
                ),
                north: global_axis(
                    grid_y,
                    location.coords.y,
                    DEFAULT_HORIZONTAL,
                    MAX_HORIZONTAL,
                ),
            });
        }
    }
}

/// Complete parked parcel resolutions as their `ParcelInfoReply` lands, centring
/// the world map on the parcel anchor's global position; drop the timed-out ones.
fn drive_parcel_resolves(
    mut events: MessageReader<SlEvent>,
    mut pending: ResMut<PendingLocations>,
    mut world_map: MessageWriter<OpenWorldMap>,
    time: Res<Time>,
) {
    let mut resolved: Vec<(sl_client_bevy::ParcelKey, f64, f64)> = Vec::new();
    for event in events.read() {
        if let SlSessionEvent::ParcelDetails(details) = &event.0 {
            resolved.push((
                details.parcel_id,
                details.global_position.x(),
                details.global_position.y(),
            ));
        }
    }
    let now = time.elapsed_secs_f64();
    pending.parcels.retain(|parcel| {
        if let Some((_id, east, north)) =
            resolved.iter().find(|(id, _e, _n)| *id == parcel.parcel_id)
        {
            world_map.write(OpenWorldMap {
                east: *east,
                north: *north,
            });
            return false;
        }
        if now >= parcel.deadline {
            info!("slurl: parcel did not resolve; dropping");
            return false;
        }
        true
    });
}

// ---------------------------------------------------------------------------
// The parked URL.
// ---------------------------------------------------------------------------

/// Dispatch the parked URL once the agent is in a region (so a location can
/// resolve), then clear it so it fires exactly once.
fn dispatch_parked_slurl(
    identity: Option<Res<SlIdentity>>,
    mut parked: ResMut<ParkedSlurl>,
    mut requests: MessageWriter<DispatchSlurl>,
) {
    if parked.0.is_none() || !is_in_region(identity.as_deref()) {
        return;
    }
    if let Some(url) = parked.0.take() {
        info!("slurl: dispatching the parked URL {url}");
        requests.write(DispatchSlurl {
            url,
            origin: SlurlOrigin::System,
        });
    }
}

// ---------------------------------------------------------------------------
// Small helpers.
// ---------------------------------------------------------------------------

/// The first recognised link in `text`, or `None` if it holds none.
fn first_link(text: &str) -> Option<sl_viewer_platform::url_linkify::LinkMatch> {
    linkify(text).into_iter().find_map(|run| match run {
        TextRun::Link(link) => Some(link),
        TextRun::Plain(_) => None,
    })
}

/// A region-local arrival coordinate in metres as an `f32`: the supplied value or
/// `default`, clamped to `[0, max]`. The clamp keeps the value within `i16`, so
/// the metre count converts to `f32` losslessly (no `as` cast).
fn region_local(coord: Option<i32>, default: i32, max: i32) -> f32 {
    let clamped = coord.unwrap_or(default).clamp(0, max);
    f32::from(i16::try_from(clamped).unwrap_or(0))
}

/// A global-metre axis position from a grid index and a region-local coordinate:
/// `grid * 256 + local`, with the local value defaulted / clamped as at arrival.
fn global_axis(grid: u32, coord: Option<i32>, default: i32, max: i32) -> f64 {
    f64::from(grid).mul_add(
        REGION_SIZE_METERS,
        f64::from(coord.unwrap_or(default).clamp(0, max)),
    )
}

/// The confirmation's `[LOCATION]` label: `Region (x, y, z)` from the parsed
/// destination, filling omitted coordinates with the arrival defaults so the user
/// sees exactly where "Teleport" would send them.
fn location_label(region: &str, coords: LocationCoords) -> String {
    format!(
        "{region} ({}, {}, {})",
        coords.x.unwrap_or(DEFAULT_HORIZONTAL),
        coords.y.unwrap_or(DEFAULT_HORIZONTAL),
        coords.z.unwrap_or(0),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_HORIZONTAL, MAX_ALTITUDE, MAX_HORIZONTAL, ParkedSlurl, PendingLocations,
        SlurlDispatchPlugin, TELEPORT_VIA_SLAPP_TEMPLATE, UNTRUSTED_PERIOD, UntrustedSlurls,
        first_link, global_axis, region_local, start_of,
    };
    use crate::intents::{
        BeginTeleportFlow, DispatchSlurl, OpenAvatarProfile, OpenConversation, OpenGroupProfile,
        OpenWebBrowser, OpenWorldMap, RequestBlock, RequestFriendship, RequestUnblock, SlurlOrigin,
    };
    use crate::linkified_text::LinkActivated;
    use crate::notifications::{NotificationResponse, ShowNotification};
    use crate::world_api::AvatarState;
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        RegionCoordinates, RegionHandle, SlCommand, SlEvent, SlIdentity, StartLocation,
    };
    use sl_viewer_platform::url_linkify::{LinkTarget, LocationKind, parse_slurl};
    use sl_viewer_settings::AccountContext;

    /// A resident, group and object id.
    const ID: &str = "0e346d8b-4433-4d66-a6b0-fd37083abc4c";

    /// An app with the dispatcher in it, logged in to the grid at
    /// `127.0.0.1:9000` and, when `in_region`, arrived.
    fn app(in_region: bool) -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, SlurlDispatchPlugin))
            .add_message::<BeginTeleportFlow>()
            .add_message::<LinkActivated>()
            .add_message::<NotificationResponse>()
            .add_message::<OpenAvatarProfile>()
            .add_message::<OpenConversation>()
            .add_message::<OpenGroupProfile>()
            .add_message::<OpenWebBrowser>()
            .add_message::<OpenWorldMap>()
            .add_message::<RequestBlock>()
            .add_message::<RequestFriendship>()
            .add_message::<RequestUnblock>()
            .add_message::<ShowNotification>()
            .add_message::<SlCommand>()
            .add_message::<SlEvent>()
            .init_resource::<AvatarState>()
            .insert_resource(AccountContext {
                accounts_base: None,
                grid: "127.0.0.1:9000".to_owned(),
                avatar: "avatar.one".to_owned(),
            })
            .insert_resource(SlIdentity::default());
        if in_region {
            arrive(&mut app);
        }
        app
    }

    /// Put the agent in a region.
    fn arrive(app: &mut App) {
        app.world_mut().resource_mut::<SlIdentity>().region_handle =
            Some(RegionHandle::from_grid(1000, 1000));
    }

    /// Dispatch `url` from `origin`, and answer the notifications it raised.
    fn dispatch(app: &mut App, url: &str, origin: SlurlOrigin) -> Vec<&'static str> {
        app.world_mut().write_message(DispatchSlurl {
            url: url.to_owned(),
            origin,
        });
        app.update();
        taken::<ShowNotification>(app)
            .into_iter()
            .map(|shown| shown.template)
            .collect()
    }

    /// Every message of a kind written so far.
    fn taken<M: Message>(app: &mut App) -> Vec<M> {
        app.world_mut()
            .resource_mut::<Messages<M>>()
            .drain()
            .collect()
    }

    /// A URL from outside may not do anything to anybody, which is said once;
    /// the same link does it when the agent asked.
    #[test]
    fn an_untrusted_link_that_acts_is_blocked() {
        for origin in [SlurlOrigin::System, SlurlOrigin::Page] {
            let mut app = app(true);
            let offer = format!("secondlife:///app/agent/{ID}/offerteleport");
            assert_eq!(dispatch(&mut app, &offer, origin), ["BlockedSLURL"]);
            for verb in ["im", "mute", "unmute", "requestfriend", "pay", "MUTE"] {
                let url = format!("secondlife:///app/agent/{ID}/{verb}");
                assert_eq!(dispatch(&mut app, &url, origin), Vec::<&str>::new());
            }
            let touch = format!("secondlife:///app/object/{ID}/inspect");
            assert_eq!(dispatch(&mut app, &touch, origin), Vec::<&str>::new());
            assert_eq!(taken::<SlCommand>(&mut app).len(), 0);
            assert_eq!(taken::<RequestBlock>(&mut app).len(), 0);
            assert_eq!(taken::<OpenConversation>(&mut app).len(), 0);
            assert_eq!(taken::<LinkActivated>(&mut app).len(), 0);

            dispatch(&mut app, &offer, SlurlOrigin::Agent);
            assert_eq!(taken::<SlCommand>(&mut app).len(), 1);
        }
    }

    /// One command from outside runs, and the next within the period is
    /// dropped and said so once; a location is no command.
    #[test]
    fn untrusted_commands_are_throttled() -> Result<(), Box<dyn core::error::Error>> {
        let mut app = app(true);
        let about = format!("secondlife:///app/agent/{ID}/about");
        let none = Vec::<&str>::new();
        assert_eq!(dispatch(&mut app, &about, SlurlOrigin::System), none);
        assert_eq!(
            dispatch(&mut app, &about, SlurlOrigin::System),
            ["ThrottledSLURL"]
        );
        assert_eq!(dispatch(&mut app, &about, SlurlOrigin::System), none);
        assert_eq!(taken::<OpenAvatarProfile>(&mut app).len(), 1);
        dispatch(&mut app, "secondlife://Ahern/1/2/3", SlurlOrigin::System);
        assert_eq!(
            app.world().resource::<PendingLocations>().locations.len(),
            1
        );

        let profile = parse_slurl(&about).ok_or("a link")?.target;
        let mut untrusted = UntrustedSlurls::default();
        assert_eq!(untrusted.admit(&profile, 10.0), Ok(()));
        assert_eq!(
            untrusted.admit(&profile, 10.0 + UNTRUSTED_PERIOD / 2.0),
            Err(Some("ThrottledSLURL"))
        );
        assert_eq!(untrusted.admit(&profile, 10.0 + UNTRUSTED_PERIOD), Ok(()));
        Ok(())
    }

    /// A teleport link from outside asks first, as a clicked one does.
    #[test]
    fn an_untrusted_teleport_asks() {
        let mut app = app(true);
        assert_eq!(
            dispatch(
                &mut app,
                "secondlife:///app/teleport/Ahern/1/2/3",
                SlurlOrigin::System
            ),
            [TELEPORT_VIA_SLAPP_TEMPLATE.name()]
        );
        assert_eq!(taken::<SlCommand>(&mut app).len(), 0);
    }

    /// A link naming this grid is an ordinary one; one naming another says
    /// that it is elsewhere.
    #[test]
    fn a_link_to_another_grid_says_so() {
        let mut app = app(true);
        let none = Vec::<&str>::new();
        for origin in [SlurlOrigin::Agent, SlurlOrigin::System] {
            assert_eq!(
                dispatch(&mut app, "hop://127.0.0.1:9000/Ahern/1/2/3", origin),
                none
            );
            assert_eq!(
                dispatch(&mut app, "hop://grid.example:8002/Ahern/1/2/3", origin),
                ["CantTeleportToGrid"]
            );
        }
        assert_eq!(
            app.world().resource::<PendingLocations>().locations.len(),
            2
        );
    }

    /// An object announcing itself goes to the inspector, and a command the
    /// viewer does not know is said to be one.
    #[test]
    fn objects_go_to_the_inspector_and_the_unknown_is_said() {
        let mut app = app(true);
        let object = format!("secondlife:///app/objectim/{ID}?name=Box");
        let none = Vec::<&str>::new();
        assert_eq!(dispatch(&mut app, &object, SlurlOrigin::System), none);
        assert_eq!(taken::<LinkActivated>(&mut app).len(), 1);
        assert_eq!(
            dispatch(&mut app, "secondlife:///app/login", SlurlOrigin::System),
            ["UnsupportedCommandSLURL"]
        );
        // A page's address is no link the desktop may have the viewer open.
        assert_eq!(
            dispatch(&mut app, "https://example.com/", SlurlOrigin::System),
            ["UnsupportedCommandSLURL"]
        );
        assert_eq!(taken::<OpenWebBrowser>(&mut app).len(), 0);
    }

    /// What the desktop hands over before the agent is anywhere waits, the
    /// newest alone, and is dispatched once on arrival.
    #[test]
    fn a_url_waits_for_the_agent_to_arrive() {
        let mut app = app(false);
        for region in ["Ahern", "Morris"] {
            dispatch(
                &mut app,
                &format!("secondlife://{region}/1/2/3"),
                SlurlOrigin::System,
            );
        }
        assert_eq!(
            *app.world().resource::<ParkedSlurl>(),
            ParkedSlurl(Some("secondlife://Morris/1/2/3".to_owned()))
        );
        assert_eq!(
            app.world().resource::<PendingLocations>().locations.len(),
            0
        );
        arrive(&mut app);
        app.update();
        app.update();
        let regions: Vec<&str> = app
            .world()
            .resource::<PendingLocations>()
            .locations
            .iter()
            .map(|location| location.region.as_str())
            .collect();
        assert_eq!(regions, ["Morris"]);
        assert_eq!(*app.world().resource::<ParkedSlurl>(), ParkedSlurl(None));
    }

    /// A location is somewhere to log in, its missing coordinates filled in
    /// and its grid named; an app link is not, a teleport one included.
    #[test]
    fn a_location_is_where_to_log_in() -> Result<(), Box<dyn core::error::Error>> {
        let start = |url: &str| -> Result<_, Box<dyn core::error::Error>> {
            let link = parse_slurl(url).ok_or("a link")?;
            Ok(start_of(&link).map(|(grid, start)| (grid.clone(), start)))
        };
        let at = |region: &str, x: f32, y: f32, z: f32| {
            StartLocation::region(region, RegionCoordinates::new(x, y, z))
        };
        assert_eq!(
            start("secondlife://Da%20Boom/10/20/30")?,
            Some((None, at("Da Boom", 10.0, 20.0, 30.0)))
        );
        assert_eq!(
            start("hop://grid.example:8002/Sandbox/500")?,
            Some((
                Some("grid.example:8002".to_owned()),
                at("Sandbox", 500.0, 128.0, 0.0)
            ))
        );
        assert_eq!(start("secondlife:///app/teleport/Ahern/1/2/3")?, None);
        Ok(())
    }

    /// A region-local coordinate defaults an omitted axis and clamps an
    /// out-of-range one, staying within the region / altitude bounds.
    #[test]
    fn region_local_defaults_and_clamps() {
        let close = |value: f32, want: f32| (value - want).abs() < 1.0e-3;
        assert!(close(
            region_local(Some(64), DEFAULT_HORIZONTAL, MAX_HORIZONTAL),
            64.0
        ));
        assert!(
            close(
                region_local(None, DEFAULT_HORIZONTAL, MAX_HORIZONTAL),
                128.0
            ),
            "an omitted axis falls back to the region centre"
        );
        assert!(
            close(
                region_local(Some(9000), DEFAULT_HORIZONTAL, MAX_HORIZONTAL),
                255.0
            ),
            "an over-range horizontal is clamped to the region edge"
        );
        assert!(
            close(region_local(Some(-5), 0, MAX_ALTITUDE), 0.0),
            "a negative coordinate is clamped to the floor"
        );
    }

    /// A global axis is `grid * 256 + local`, with the local value defaulted.
    #[test]
    fn global_axis_combines_grid_and_local() {
        let close = |value: f64, want: f64| (value - want).abs() < 1.0e-6;
        // Grid index 1000 → 256000 m; local 128 (default) → 256128.
        assert!(close(
            global_axis(1000, None, DEFAULT_HORIZONTAL, MAX_HORIZONTAL),
            256_128.0
        ));
        assert!(close(
            global_axis(1000, Some(200), DEFAULT_HORIZONTAL, MAX_HORIZONTAL),
            256_200.0
        ));
    }

    /// The external-source parser pulls the first recognised link out of a raw
    /// string, and its parsed target is what the router acts on.
    #[test]
    fn first_link_extracts_a_location_target() -> Result<(), Box<dyn core::error::Error>> {
        let link = first_link("secondlife://Ahern/128/128/24").ok_or("expected a link")?;
        assert!(matches!(
            link.target,
            LinkTarget::Location {
                kind: LocationKind::Slurl,
                ..
            }
        ));
        assert!(first_link("just some plain text").is_none());
        Ok(())
    }
}
