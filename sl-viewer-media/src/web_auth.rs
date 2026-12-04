//! Second Life website auto-login (`viewer-web-openid-auth`).
//!
//! The Second Life login (XML-RPC) response carries an OpenID handshake pair —
//! `openid_url` and `openid_token` — that Linden viewers use to sign the grid
//! account into the SL websites, so the in-viewer browser opens
//! `my.secondlife.com`, the marketplace and search **already authenticated**.
//! OpenSim sends neither field, so this whole path stays dormant off Second
//! Life.
//!
//! The flow mirrors the reference viewer (`LLViewerMedia::openIDSetup`):
//!
//! 1. At login, POST the raw `openid_token` to `openid_url`
//!    (`Content-Type: application/x-www-form-urlencoded`) on a worker thread
//!    and keep the reply's `Set-Cookie` — the grid's OpenID session cookie.
//! 2. Inject that cookie into the embedded browser's **shared** (trusted-UI)
//!    request context, scoped to the OpenID host. CEF refuses a cookie whose
//!    URL and domain differ (reference MAINT-5711), so both come from the
//!    OpenID host; the SL sites then single-sign-on against that host.
//! 3. The isolated in-world media contexts are never touched — a griefer's
//!    media prim must not see the grid session.
//!
//! The injected cookie is a **session** cookie (no expiry), and CEF is left at
//! its default `persist_session_cookies = false`, so it should live only in
//! memory. The session is cleared at two points so the auth data does not
//! linger on disk:
//!
//! - On a **clean exit** (`clear_on_exit`) — the common case, so the store is
//!   empty after a normal logout / quit.
//! - Before **each login injects** its cookie (`apply_web_auth`) — so a login
//!   is always authoritative: it self-heals a session orphaned by a crash (which
//!   writes no `AppExit`, so the exit hook never ran) and covers a future
//!   in-process avatar switch.
//!
//! Whether it runs is the user's privacy choice, the
//! [`SETTING_WEB_AUTO_LOGIN`] preference (Network & Cache ▸ Web, default on,
//! a setting of this viewer's own: the reference always signs in). It is
//! **live**:
//!
//! - Turned **off** after the cookie went in, the shared cookie store is cleared
//!   at once and the browser surfaces browse anonymously for the rest of the
//!   session. The login's token is one-time and already spent, so turning it
//!   back **on** signs in again only at the next login.
//! - Turned **on** in a session that logged in with it off, the unspent token
//!   is posted then, exactly as at login.
//!
//! A disabled web engine (`--disable-web-media`) leaves the browser surfaces
//! anonymous whatever the preference says.
//!
//! Reference (read-only): `llviewermedia.cpp` (`openIDSetup[Coro]`,
//! `openIDCookieResponse`, `setOpenIDCookie`, `getOpenIDCookie`,
//! `parseRawCookie`), `llstartup.cpp` (login response fields).

use bevy::prelude::*;
use crossbeam_channel::{Receiver, bounded};
use sl_cef::SharedCookie;
use sl_client_bevy::SlIdentity;

use sl_settings::SettingValue;
use sl_viewer_settings::ViewerSettings;

use crate::media_engine::{MediaEngine, MediaEngineSystems};

// The preference's name lives beneath both this module and the preferences
// tab that binds a checkbox to it.
pub use sl_viewer_settings::keys::web_auth::SETTING_WEB_AUTO_LOGIN;

/// The settings section [`SETTING_WEB_AUTO_LOGIN`] persists under — the
/// browser's own (`web_floater`).
const WEB_AUTH_SETTINGS_SECTION: &[&str] = &["media"];

/// [`SETTING_WEB_AUTO_LOGIN`]'s default.
const DEFAULT_WEB_AUTO_LOGIN: bool = true;

/// Register the auto-login preference.
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        WEB_AUTH_SETTINGS_SECTION,
        SETTING_WEB_AUTO_LOGIN,
        SettingValue::Bool(DEFAULT_WEB_AUTO_LOGIN),
        "setting-desc-WebAutoLoginEnabled",
    );
}

/// The auto-login preference as stored, its default when there is no store
/// (an app built without one) or the value cannot be read.
fn auto_login_wanted(settings: Option<&ViewerSettings>) -> bool {
    settings
        .and_then(|settings| settings.store().get_bool(SETTING_WEB_AUTO_LOGIN).ok())
        .unwrap_or(DEFAULT_WEB_AUTO_LOGIN)
}

/// How the login-time OpenID token POST is progressing.
#[derive(Debug)]
enum WebAuthPhase {
    /// Waiting for the login response's OpenID fields, or for the preference
    /// to allow posting them. The token is unspent.
    Idle,
    /// The token POST is running on a worker thread; the channel delivers the
    /// cookies to inject (or an error string).
    InFlight(Receiver<Result<Vec<SharedCookie>, String>>),
    /// The cookie was injected into the shared context (a session is primed).
    Injected,
    /// The POST failed; the browser surfaces stay anonymous (not retried).
    Failed,
    /// The login succeeded but carried no OpenID fields (OpenSim, or a grid
    /// that does not offer website SSO): nothing to do, checked once.
    NotOffered,
    /// The preference was turned off after the token was posted: the shared
    /// cookies are cleared (or the POST's answer is dropped) and the one-time
    /// token is spent, so nothing more happens this session.
    Revoked,
}

/// The web auto-login state (a resource, one per session).
#[derive(Debug, Resource)]
pub struct WebAuth {
    /// Whether the web engine may run at all (`--disable-web-media` clears it);
    /// the preference is read separately, every frame.
    engine_enabled: bool,
    /// The POST progress.
    phase: WebAuthPhase,
}

/// The Second Life website auto-login plugin.
#[derive(Debug)]
pub struct WebAuthPlugin {
    /// Whether the web engine may run this session; with it off nothing is
    /// posted whatever [`SETTING_WEB_AUTO_LOGIN`] says.
    pub engine_enabled: bool,
}

impl Plugin for WebAuthPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(WebAuth {
            engine_enabled: self.engine_enabled,
            phase: WebAuthPhase::Idle,
        })
        .add_systems(
            Update,
            (revoke_web_auth, start_web_auth, apply_web_auth)
                .chain()
                .after(MediaEngineSystems::Pump),
        )
        .add_systems(Last, clear_on_exit);
    }
}

/// When [`SETTING_WEB_AUTO_LOGIN`] is turned off after the token was posted,
/// sign the browser out: clear the shared cookie store if the cookie went in,
/// drop the POST's answer if it is still on its way. Either way the one-time
/// token is spent, so the session ends [`WebAuthPhase::Revoked`].
fn revoke_web_auth(
    settings: Option<Res<ViewerSettings>>,
    mut auth: ResMut<WebAuth>,
    mut engine: NonSendMut<MediaEngine>,
) {
    if auto_login_wanted(settings.as_deref()) {
        return;
    }
    match auth.phase {
        WebAuthPhase::Injected => {
            if let Err(error) = engine.clear_shared_cookies() {
                warn!("web auto-login: clearing the shared cookie store failed: {error}");
            }
            info!("web auto-login turned off: the web surfaces are signed out for this session");
        }
        WebAuthPhase::InFlight(_) => {
            info!(
                "web auto-login turned off while the OpenID POST was running: its answer is \
                 dropped and the web surfaces stay anonymous for this session"
            );
        }
        WebAuthPhase::Idle
        | WebAuthPhase::Failed
        | WebAuthPhase::NotOffered
        | WebAuthPhase::Revoked => return,
    }
    auth.phase = WebAuthPhase::Revoked;
}

/// Once the login response's OpenID fields land in [`SlIdentity`], spawn the
/// token POST on a worker thread (only once, only on Second Life, and only
/// while [`SETTING_WEB_AUTO_LOGIN`] allows it).
fn start_web_auth(
    identity: Res<SlIdentity>,
    settings: Option<Res<ViewerSettings>>,
    mut auth: ResMut<WebAuth>,
) {
    if !auth.engine_enabled
        || !auto_login_wanted(settings.as_deref())
        || !matches!(auth.phase, WebAuthPhase::Idle)
    {
        return;
    }
    let (Some(url), Some(token)) = (identity.openid_url.clone(), identity.openid_token.clone())
    else {
        // Once the login has landed (agent id known) without OpenID fields —
        // OpenSim, or a grid that does not offer website SSO — stop checking.
        if identity.agent_id.is_some() {
            info!(
                "web auto-login: login response carried no OpenID token; web surfaces browse \
                 anonymously"
            );
            auth.phase = WebAuthPhase::NotOffered;
        }
        return;
    };
    info!(
        "web auto-login: posting the OpenID token ({} bytes) to {}",
        token.len(),
        url
    );
    let (sender, receiver) = bounded(1);
    // A one-shot blocking HTTP POST off the main thread (the reqwest::blocking
    // idiom the driver uses for login), its result polled by `apply_web_auth`.
    let spawned = sl_client_bevy::log_context::spawn_named_thread("web-openid-auth", move || {
        let result = fetch_openid_cookies(&url, &token);
        // The receiver may be gone if the app is exiting; ignore that.
        let _sent = sender.send(result);
    });
    auth.phase = match spawned {
        Ok(_handle) => WebAuthPhase::InFlight(receiver),
        Err(error) => {
            warn!("could not spawn the web auto-login worker: {error}");
            WebAuthPhase::Failed
        }
    };
}

/// Poll the worker; when the cookies arrive, inject them into the shared
/// browser context so the web surfaces open logged in.
fn apply_web_auth(mut auth: ResMut<WebAuth>, mut engine: NonSendMut<MediaEngine>) {
    let WebAuthPhase::InFlight(receiver) = &auth.phase else {
        return;
    };
    let next = match receiver.try_recv() {
        Ok(Ok(cookies)) => {
            if cookies.is_empty() {
                warn!("web auto-login: the OpenID POST returned no Set-Cookie; not signed in");
                WebAuthPhase::Failed
            } else {
                // Clear first so this login is authoritative: a session
                // orphaned by an earlier crash, or a previous avatar's cookie,
                // is wiped before the fresh one lands (the delete is queued
                // ahead of the sets on CEF's cookie thread).
                if let Err(error) = engine.clear_shared_cookies() {
                    warn!("web auto-login: clearing stale shared cookies failed: {error}");
                }
                let mut injected = false;
                for cookie in &cookies {
                    match engine.set_shared_cookie(cookie) {
                        Ok(()) => injected = true,
                        Err(error) => warn!("web auto-login: cookie injection failed: {error}"),
                    }
                }
                if injected {
                    info!(
                        "web auto-login: injected {} session cookie(s); web surfaces are signed in",
                        cookies.len()
                    );
                    WebAuthPhase::Injected
                } else {
                    WebAuthPhase::Failed
                }
            }
        }
        Ok(Err(error)) => {
            warn!("web auto-login failed: {error}");
            WebAuthPhase::Failed
        }
        // Still in flight.
        Err(crossbeam_channel::TryRecvError::Empty) => return,
        Err(crossbeam_channel::TryRecvError::Disconnected) => {
            warn!("web auto-login worker vanished before delivering a result");
            WebAuthPhase::Failed
        }
    };
    auth.phase = next;
}

/// On a clean app exit, clear the shared context's cookies if a session was
/// primed, so the grid web session does not linger on disk after a normal
/// logout / quit. (A crash writes no [`AppExit`], so this is skipped then — the
/// next login's clear-before-inject covers that case instead.)
fn clear_on_exit(
    mut exits: MessageReader<AppExit>,
    auth: Res<WebAuth>,
    mut engine: NonSendMut<MediaEngine>,
) {
    if exits.read().next().is_none() {
        return;
    }
    if matches!(auth.phase, WebAuthPhase::Injected)
        && let Err(error) = engine.clear_shared_cookies()
    {
        warn!("web auto-login: clearing the shared cookie store on exit failed: {error}");
    }
}

/// Perform the OpenID token POST and turn the reply's `Set-Cookie` headers into
/// the cookies to inject. Blocking; runs on the worker thread.
fn fetch_openid_cookies(url: &url::Url, token: &str) -> Result<Vec<SharedCookie>, String> {
    // No redirect following: the session cookie rides the immediate response,
    // exactly as the reference reads it (it never sets follow-redirects on the
    // OpenID POST).
    let client = sl_client_bevy::http_proxy::blocking_client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| format!("building the HTTP client: {error}"))?;
    let response = client
        .post(url.clone())
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .header(reqwest::header::ACCEPT, "*/*")
        .body(token.to_owned())
        .send()
        .map_err(|error| format!("posting the OpenID token: {error}"))?;

    let status = response.status();
    let set_cookie_count = response
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .count();
    info!(
        "web auto-login: OpenID POST to {url} returned {status} with {set_cookie_count} \
         Set-Cookie header(s)"
    );

    // Both the cookie URL and its domain come from the OpenID host so CEF
    // accepts the set (MAINT-5711); the SL sites single-sign-on against it.
    let host = url
        .host_str()
        .ok_or_else(|| format!("the OpenID URL {url} has no host"))?
        .to_owned();
    let cookie_url = format!("{}://{host}", url.scheme());

    let mut cookies = Vec::new();
    for header in response.headers().get_all(reqwest::header::SET_COOKIE) {
        let Ok(raw) = header.to_str() else {
            continue;
        };
        if let Some((name, value)) = parse_set_cookie(raw) {
            cookies.push(SharedCookie {
                url: cookie_url.clone(),
                name,
                value,
                domain: host.clone(),
                path: String::from("/"),
                // The reference hard-codes Secure + HttpOnly for the grid
                // session cookie.
                secure: true,
                http_only: true,
            });
        }
    }
    Ok(cookies)
}

/// Extract the `name=value` pair from a raw `Set-Cookie` header value: the name
/// is up to the first `=`, the value is from there to the first `;` (dropping
/// the attributes), matching the reference `parseRawCookie`. Returns `None` for
/// a header with no `=` or an empty name.
fn parse_set_cookie(raw: &str) -> Option<(String, String)> {
    let (name, rest) = raw.split_once('=')?;
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let value = rest.split(';').next().unwrap_or(rest).trim();
    Some((name.to_owned(), value.to_owned()))
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use crossbeam_channel::bounded;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{AgentKey, SlIdentity, Uuid};
    use sl_settings::{Scope, SettingValue, SettingsStore};
    use sl_viewer_settings::ViewerSettings;

    use super::{
        SETTING_WEB_AUTO_LOGIN, WebAuth, WebAuthPhase, parse_set_cookie, register_settings,
        revoke_web_auth, start_web_auth,
    };
    use crate::media_engine::MediaEngine;

    /// The phase, by name, so a test can compare it.
    fn phase_name(app: &App) -> &'static str {
        match app.world().resource::<WebAuth>().phase {
            WebAuthPhase::Idle => "idle",
            WebAuthPhase::InFlight(_) => "in flight",
            WebAuthPhase::Injected => "injected",
            WebAuthPhase::Failed => "failed",
            WebAuthPhase::NotOffered => "not offered",
            WebAuthPhase::Revoked => "revoked",
        }
    }

    /// An app running the preference-facing systems over a backend-less
    /// engine (its cookie calls are no-ops), the preference registered and
    /// set to `wanted`, and `identity` as the login left it.
    fn app(wanted: bool, identity: SlIdentity, phase: WebAuthPhase) -> App {
        let mut settings = ViewerSettings::from_store_for_test(SettingsStore::new());
        register_settings(&mut settings);
        settings.set(
            Scope::Global,
            SETTING_WEB_AUTO_LOGIN,
            SettingValue::Bool(wanted),
        );
        let mut app = App::new();
        app.insert_resource(settings)
            .insert_resource(identity)
            .insert_resource(WebAuth {
                engine_enabled: true,
                phase,
            })
            .insert_non_send(MediaEngine::default())
            .add_systems(Update, (revoke_web_auth, start_web_auth).chain());
        app
    }

    /// Set the preference.
    fn set_wanted(app: &mut App, wanted: bool) {
        app.world_mut().resource_mut::<ViewerSettings>().set(
            Scope::Global,
            SETTING_WEB_AUTO_LOGIN,
            SettingValue::Bool(wanted),
        );
    }

    /// A Second Life login: an agent and the OpenID pair. The URL is a closed
    /// loopback port, so a POST that does start fails at once.
    fn sl_login() -> Result<SlIdentity, url::ParseError> {
        Ok(SlIdentity {
            agent_id: Some(AgentKey::from(Uuid::from_u128(0xA9))),
            openid_url: Some(url::Url::parse("http://127.0.0.1:9/openid")?),
            openid_token: Some(String::from("one-time-token")),
            ..SlIdentity::default()
        })
    }

    /// The preference is on by default: signing in is what the reference
    /// always does, and turning it off is the opt-out.
    #[test]
    fn the_preference_defaults_to_on() {
        let mut settings = ViewerSettings::from_store_for_test(SettingsStore::new());
        register_settings(&mut settings);
        assert_eq!(
            settings.store().get_bool(SETTING_WEB_AUTO_LOGIN).ok(),
            Some(true)
        );
    }

    /// With the preference off the login's token is never posted, and stays
    /// unspent for as long as it stays off.
    #[test]
    fn a_login_with_the_preference_off_posts_nothing() -> Result<(), url::ParseError> {
        let mut app = app(false, sl_login()?, WebAuthPhase::Idle);
        app.update();
        app.update();
        assert_eq!(phase_name(&app), "idle");
        Ok(())
    }

    /// Turned on later in that session, the unspent token is posted then.
    #[test]
    fn turning_it_on_later_posts_the_unspent_token() -> Result<(), url::ParseError> {
        let mut app = app(false, sl_login()?, WebAuthPhase::Idle);
        app.update();
        set_wanted(&mut app, true);
        app.update();
        assert_eq!(phase_name(&app), "in flight");
        Ok(())
    }

    /// Off a grid that sends no OpenID pair, an enabled preference settles
    /// once on "not offered".
    #[test]
    fn a_login_without_an_openid_pair_is_not_offered() {
        let identity = SlIdentity {
            agent_id: Some(AgentKey::from(Uuid::from_u128(0xA9))),
            ..SlIdentity::default()
        };
        let mut app = app(true, identity, WebAuthPhase::Idle);
        app.update();
        assert_eq!(phase_name(&app), "not offered");
    }

    /// Turned off after the cookie went in, the browser is signed out, and
    /// turning it back on does not sign in again: the token is spent.
    #[test]
    fn turning_it_off_after_signing_in_revokes_for_the_session() -> Result<(), url::ParseError> {
        let mut app = app(true, sl_login()?, WebAuthPhase::Injected);
        app.update();
        assert_eq!(phase_name(&app), "injected");
        set_wanted(&mut app, false);
        app.update();
        assert_eq!(phase_name(&app), "revoked");
        set_wanted(&mut app, true);
        app.update();
        assert_eq!(phase_name(&app), "revoked");
        Ok(())
    }

    /// Turned off while the POST is running, its answer is dropped.
    #[test]
    fn turning_it_off_mid_post_drops_the_answer() -> Result<(), url::ParseError> {
        let (_sender, receiver) = bounded(1);
        let mut app = app(false, sl_login()?, WebAuthPhase::InFlight(receiver));
        app.update();
        assert_eq!(phase_name(&app), "revoked");
        Ok(())
    }

    /// A disabled web engine posts nothing whatever the preference says.
    #[test]
    fn a_disabled_engine_posts_nothing() -> Result<(), url::ParseError> {
        let mut app = app(true, sl_login()?, WebAuthPhase::Idle);
        app.world_mut().resource_mut::<WebAuth>().engine_enabled = false;
        app.update();
        assert_eq!(phase_name(&app), "idle");
        Ok(())
    }

    #[test]
    fn parses_name_and_value_dropping_attributes() {
        assert_eq!(
            parse_set_cookie(
                "agni_sl_session_id=abc123; Domain=id.secondlife.com; Path=/; Secure; HttpOnly"
            ),
            Some((String::from("agni_sl_session_id"), String::from("abc123")))
        );
    }

    #[test]
    fn parses_a_bare_pair() {
        assert_eq!(
            parse_set_cookie("name=value"),
            Some((String::from("name"), String::from("value")))
        );
    }

    #[test]
    fn value_may_be_empty() {
        assert_eq!(
            parse_set_cookie("cleared=; Path=/; Max-Age=0"),
            Some((String::from("cleared"), String::new()))
        );
    }

    #[test]
    fn rejects_headers_without_a_name() {
        assert_eq!(parse_set_cookie("no-equals-sign"), None);
        assert_eq!(parse_set_cookie("=orphan-value"), None);
    }
}
