//! The **disconnect screen** (`viewer-disconnect-screen`): what the viewer
//! shows when the grid ends a session the agent had arrived in — a kick, a
//! region that stopped answering — instead of closing the window.
//!
//! As the reference's `LLAppViewer::forceDisconnect` does, the viewer stays
//! open, the world goes grey and still behind the interface, and the
//! reference's `YouHaveBeenLoggedOut` notice says, of the grid by its name,
//! why the session ended:
//!
//! - **a kick** in the grid's own words (`KickUser`: a second login from
//!   elsewhere, an estate kick, a region going down);
//! - **a region that stopped answering** in the reference's
//!   `AgentLostConnection` words;
//! - **a circuit the region dropped** in its `YouHaveBeenDisconnected` ones.
//!
//! **View IM & Chat** leaves the window open to read the conversations, and
//! **Quit** ends the run, as there. The grey is the reference's own: each
//! display channel pulled six sevenths of the way to the pixel's average
//! (`render_disconnected_background`), applied by the tone mapper
//! ([`WorldGreyedOut`]); the stillness is virtual time paused, so nothing in
//! the world moves on — avatars, clouds and particles stop where they were.
//!
//! **Log In Again** is this viewer's own. Nothing can empty the world a
//! session filled, so the run ends and the binary starts itself again with the
//! same command line ([`start_again`]): a credentials run logs straight back
//! in, and a login-screen run opens the screen with the grid and the avatar it
//! remembers. It is offered only where whoever runs the App does that
//! (`ViewerAppOptions::log_in_again`); elsewhere the notice is the reference's
//! two buttons. A login made while the agent's region is restarting is not
//! refused: the grid puts the avatar in a neighbour. So when a restart had been
//! announced before the session ended, the viewer started again is told the
//! region's name and, arriving anywhere else, says so
//! ([`LEFT_RESTARTING_ENV`]).
//!
//! A session that ends before the agent arrived is not this screen's: the
//! login screen says why, and a run started with credentials exits as it
//! always did. A capture run, which nobody is there to read, also exits.
//!
//! Deliberate differences: the world is the live scene greyed and paused, not a
//! saved snapshot of it, and is not cleared away; the chat and IM editors are
//! not disabled (what they send goes nowhere); Log In Again is new; and the
//! reference's second form for a session that ends before arrival (an
//! `ErrorMessage` that then quits) is left to the login screen.
//!
//! Reference (Firestorm, read-only): `llappviewer.cpp` (`forceDisconnect`,
//! `finish_disconnect`, the `AgentLostConnection` check in `idleNetwork`),
//! `llviewermessage.cpp` (`process_kick_user`), `llviewerdisplay.cpp`
//! (`render_disconnected_background`), `notifications.xml`
//! (`YouHaveBeenLoggedOut`).

use std::ffi::OsString;
use std::process::{Child, Command};

use bevy::prelude::*;
use sl_client_bevy::{
    RegionRestartNotice, SessionDisconnectReason, SlCurrentRegion, SlEvent, SlRegionIdentity,
    SlSessionEvent,
};
use sl_viewer_notifications::{
    LogInAgainViewQuit, NotificationResponse, OkCancel, ShowNotification, TemplateRef,
};
use sl_viewer_platform::url_linkify::is_slurl;
use sl_viewer_world_scene::tonemap::WorldGreyedOut;

use crate::assembly::{LoginOutcome, ViewerPaths};
use crate::i18n::{TransArgs, Translator};
use crate::login_flow::PendingLogin;
use crate::login_grids::GridList;
use crate::session::ViewerSession;

/// The reference's logged-out notice: View IM & Chat, Quit.
const LOGGED_OUT: TemplateRef<OkCancel> = TemplateRef::new("YouHaveBeenLoggedOut");

/// The same notice with Log In Again beside them.
const LOGGED_OUT_LOG_IN_AGAIN: TemplateRef<LogInAgainViewQuit> =
    TemplateRef::new("YouHaveBeenLoggedOutLogInAgain");

/// The environment variable a viewer started again by Log In Again finds the
/// region in that was restarting when its session ended — absent when none was.
pub const LEFT_RESTARTING_ENV: &str = "SL_VIEWER_LOGGED_IN_AGAIN_FROM";

/// The user's Log In Again: the run ends so the viewer is started again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogInAgain {
    /// The region that was restarting when the session ended, if one was: the
    /// viewer started again says so if its login lands anywhere else.
    pub left_restarting: Option<String>,
}

/// Start the viewer again as the user's Log In Again asks: this binary, with
/// this run's arguments, told the region that was restarting, if any. Called
/// once the App has finished, so the new viewer reads the settings this one
/// saved on its way out.
///
/// # Errors
///
/// When the binary cannot be found or started.
pub fn start_again(again: &LogInAgain) -> std::io::Result<Child> {
    let mut command = Command::new(std::env::current_exe()?);
    command.args(again_arguments(std::env::args_os()));
    match &again.left_restarting {
        Some(region) => command.env(LEFT_RESTARTING_ENV, region),
        None => command.env_remove(LEFT_RESTARTING_ENV),
    };
    command.spawn()
}

/// The arguments the viewer is started again with: this run's own, without
/// the program name and without a Second Life URL it was started to open
/// (`crate::incoming_slurls`), which has been opened.
fn again_arguments(arguments: impl IntoIterator<Item = OsString>) -> Vec<OsString> {
    arguments
        .into_iter()
        .skip(1)
        .filter(|argument| argument != "--" && !argument.to_str().is_some_and(is_slurl))
        .collect()
}

/// Shows a session the grid ended after arrival; see the [module
/// documentation](self).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct DisconnectScreenPlugin {
    /// Whether Log In Again is offered.
    pub(crate) log_in_again: bool,
}

impl Plugin for DisconnectScreenPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(DisconnectScreen {
            log_in_again: self.log_in_again,
            ..DisconnectScreen::default()
        })
        .init_resource::<WorldGreyedOut>()
        .add_systems(
            Update,
            (
                show_the_disconnect,
                answer_the_disconnect,
                say_where_the_login_landed,
            ),
        );
        if !app.world().contains_resource::<LandingCheck>() {
            app.insert_resource(LandingCheck(
                std::env::var(LEFT_RESTARTING_ENV)
                    .ok()
                    .filter(|region| !region.is_empty()),
            ));
        }
    }
}

/// What the disconnect screen knows of the session.
#[derive(Resource, Debug, Default)]
struct DisconnectScreen {
    /// Whether Log In Again is offered.
    log_in_again: bool,
    /// The agent's region, while a restart of it has been announced.
    restarting: Option<String>,
    /// Whether the session has ended and the screen is up.
    ended: bool,
}

/// The region a viewer started again by Log In Again left restarting, until
/// its first region says whether the login landed there.
#[derive(Resource, Debug, Default)]
struct LandingCheck(Option<String>);

/// The agent's region's name, once known.
fn current_region_name(
    regions: &Query<'_, '_, &SlRegionIdentity, With<SlCurrentRegion>>,
) -> Option<String> {
    regions
        .iter()
        .find_map(|region| region.0.sim_name.as_ref().map(ToString::to_string))
}

/// Follow announced restarts, and on a disconnect after arrival grey the
/// world, pause it and raise the logged-out notice.
#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system: each parameter is one resource or query it reads"
)]
fn show_the_disconnect(
    mut events: MessageReader<SlEvent>,
    session: Res<ViewerSession>,
    regions: Query<&SlRegionIdentity, With<SlCurrentRegion>>,
    (pending, paths): (Option<Res<PendingLogin>>, Option<Res<ViewerPaths>>),
    translator: Translator,
    mut screen: ResMut<DisconnectScreen>,
    (mut greyed, mut time): (ResMut<WorldGreyedOut>, ResMut<Time<Virtual>>),
    mut notify: MessageWriter<ShowNotification>,
) {
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::RegionRestart(RegionRestartNotice::Scheduled {
                region_name, ..
            }) => {
                screen.restarting = region_name
                    .clone()
                    .or_else(|| current_region_name(&regions));
            }
            SlSessionEvent::RegionRestart(RegionRestartNotice::Cancelled)
            | SlSessionEvent::RegionChanged { .. } => screen.restarting = None,
            SlSessionEvent::Disconnected(reason) if session.agent_in_world() && !screen.ended => {
                screen.ended = true;
                greyed.0 = true;
                time.pause();
                let grid = pending.as_deref().map_or_else(String::new, |pending| {
                    GridList::load(paths.as_deref().and_then(ViewerPaths::grids_file))
                        .name_of(&pending.params.login_uri)
                });
                let template = if screen.log_in_again {
                    LOGGED_OUT_LOG_IN_AGAIN.name()
                } else {
                    LOGGED_OUT.name()
                };
                info!("the session ended under the agent; showing {template}");
                notify.write(
                    ShowNotification::new(template)
                        .arg("CURRENT_GRID", grid)
                        .arg("MESSAGE", why_it_ended(reason, &translator)),
                );
            }
            _other => {}
        }
    }
}

/// Why a session ended, in the notice's words.
fn why_it_ended(reason: &SessionDisconnectReason, translator: &Translator) -> String {
    match reason {
        SessionDisconnectReason::Kicked { message }
        | SessionDisconnectReason::LoginFailed { message, .. } => message.clone(),
        SessionDisconnectReason::Timeout => translator.get("disconnect-lost-connection"),
        SessionDisconnectReason::HandshakeFailed | SessionDisconnectReason::ProtocolError => {
            translator.get("disconnect-dropped")
        }
        // A reason added after this screen was written still says it ended.
        other => translator.format(
            "disconnect-ended",
            &TransArgs::new().text("message", &format!("{other:?}")),
        ),
    }
}

/// What a press on the notice does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    /// Leave the window open (View IM & Chat, or the notice closed).
    Stay,
    /// End the run.
    Quit,
    /// End the run and start the viewer again.
    LogInAgain,
}

/// What `response` asks of the screen, or `None` for another notice's.
fn answer_of(response: &NotificationResponse) -> Option<Answer> {
    if response.is_for(LOGGED_OUT) {
        return Some(match response.answer(LOGGED_OUT) {
            Some(OkCancel::Cancel) => Answer::Quit,
            Some(OkCancel::Ok) | None => Answer::Stay,
        });
    }
    if response.is_for(LOGGED_OUT_LOG_IN_AGAIN) {
        return Some(match response.answer(LOGGED_OUT_LOG_IN_AGAIN) {
            Some(LogInAgainViewQuit::Quit) => Answer::Quit,
            Some(LogInAgainViewQuit::LogInAgain) => Answer::LogInAgain,
            Some(LogInAgainViewQuit::ViewImChat) | None => Answer::Stay,
        });
    }
    None
}

/// Carry out the user's answer to the notice. There is no session to log out
/// of, so Quit exits at once.
fn answer_the_disconnect(
    mut responses: MessageReader<NotificationResponse>,
    screen: Res<DisconnectScreen>,
    mut outcome: ResMut<LoginOutcome>,
    mut exit: MessageWriter<AppExit>,
) {
    for response in responses.read() {
        match answer_of(response) {
            None | Some(Answer::Stay) => {}
            Some(Answer::Quit) => {
                info!("quitting after the session ended");
                exit.write(AppExit::Success);
            }
            Some(Answer::LogInAgain) => {
                info!("logging in again after the session ended");
                outcome.log_in_again = Some(LogInAgain {
                    left_restarting: screen.restarting.clone(),
                });
                exit.write(AppExit::Success);
            }
        }
    }
}

/// In a viewer started again after its region went down, say so if the
/// login put the agent in another region.
fn say_where_the_login_landed(
    mut events: MessageReader<SlEvent>,
    regions: Query<&SlRegionIdentity, With<SlCurrentRegion>>,
    translator: Translator,
    mut check: ResMut<LandingCheck>,
    mut notify: MessageWriter<ShowNotification>,
) {
    if check.0.is_none() {
        events.clear();
        return;
    }
    if !events
        .read()
        .any(|event| matches!(event.0, SlSessionEvent::RegionHandshakeComplete))
    {
        return;
    }
    let Some(arrived) = current_region_name(&regions) else {
        return;
    };
    let Some(left) = check.0.take() else {
        return;
    };
    if let Some(text) = landed_elsewhere(&left, &arrived, &translator) {
        notify.write(ShowNotification::new("SystemMessage").with_body(text));
    }
}

/// What to say when a login after `left` restarted arrived in `arrived`:
/// nothing when it is the same region (names compare without regard to case,
/// as the grid's do).
fn landed_elsewhere(left: &str, arrived: &str, translator: &Translator) -> Option<String> {
    (!left.eq_ignore_ascii_case(arrived)).then(|| {
        translator.format(
            "disconnect-landed-elsewhere",
            &TransArgs::new().text("left", left).text("arrived", arrived),
        )
    })
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_viewer_notifications::NotificationManager;

    use super::{
        Answer, LOGGED_OUT, LOGGED_OUT_LOG_IN_AGAIN, NotificationResponse, SessionDisconnectReason,
        Translator, answer_of,
    };

    /// A response naming `template` and `button`.
    fn response(template: &'static str, button: Option<&'static str>) -> NotificationResponse {
        NotificationResponse {
            id: NotificationManager::default().allocate_id(),
            template,
            button: button.map(Into::into),
            ignored: false,
            input: None,
        }
    }

    /// Each button of both notices does what its label says, a notice closed
    /// without a choice leaves the window open, and another notice's answer is
    /// not the screen's.
    #[test]
    fn each_button_answers_for_itself() {
        let reference = LOGGED_OUT.name();
        let again = LOGGED_OUT_LOG_IN_AGAIN.name();
        for (template, button, answer) in [
            (reference, Some("OK"), Some(Answer::Stay)),
            (reference, Some("Cancel"), Some(Answer::Quit)),
            (reference, None, Some(Answer::Stay)),
            (again, Some("LogInAgain"), Some(Answer::LogInAgain)),
            (again, Some("OK"), Some(Answer::Stay)),
            (again, Some("Cancel"), Some(Answer::Quit)),
            (again, None, Some(Answer::Stay)),
            ("ConfirmQuit", Some("OK"), None),
        ] {
            assert_eq!(
                answer_of(&response(template, button)),
                answer,
                "{template} {button:?}"
            );
        }
    }

    /// Run `say` with a [`Translator`] whose every key answers with itself.
    fn untranslated<T: 'static>(
        say: impl Fn(&Translator) -> T + Send + Sync + 'static,
    ) -> Result<T, String> {
        let mut app = App::new();
        crate::i18n::install_untranslated(&mut app);
        app.world_mut()
            .run_system_once(move |translator: Translator| say(&translator))
            .map_err(|error| error.to_string())
    }

    /// A kick is said in the grid's words; a region that stopped answering and
    /// a dropped circuit in the reference's.
    #[test]
    fn each_reason_is_said_in_its_own_words() -> Result<(), String> {
        let said = untranslated(|translator| {
            [
                SessionDisconnectReason::Kicked {
                    message: "New login detected".to_owned(),
                },
                SessionDisconnectReason::Timeout,
                SessionDisconnectReason::HandshakeFailed,
                SessionDisconnectReason::ProtocolError,
            ]
            .map(|reason| super::why_it_ended(&reason, translator))
        })?;
        assert_eq!(
            said,
            [
                "New login detected",
                "disconnect-lost-connection",
                "disconnect-dropped",
                "disconnect-dropped",
            ]
        );
        Ok(())
    }

    /// A login after a restart that landed in the region it left says
    /// nothing, whatever the case of the names; one that landed elsewhere says
    /// so.
    #[test]
    fn only_a_login_that_landed_elsewhere_says_so() -> Result<(), String> {
        let said = untranslated(|translator| {
            [
                super::landed_elsewhere("Fake Region", "fake region", translator),
                super::landed_elsewhere("Fake Region", "Fake Neighbour", translator),
            ]
        })?;
        assert_eq!(said, [None, Some("disconnect-landed-elsewhere".to_owned())]);
        Ok(())
    }

    /// The viewer starts again with this run's arguments, without the program
    /// name its own start supplies and the URL it was started to open.
    #[test]
    fn the_viewer_starts_again_with_its_own_arguments() {
        let run = [
            "sl-client-bevy-viewer",
            "--credentials",
            "c.toml",
            "--grid",
            "aditi",
            "--",
            "secondlife://Ahern/128/128/24",
        ]
        .map(OsString::from);
        assert_eq!(
            super::again_arguments(run),
            ["--credentials", "c.toml", "--grid", "aditi"].map(OsString::from)
        );
    }
}
