//! The Second Life URLs this viewer is **started with or handed while it runs**
//! (`viewer-os-slurl-handler-linux`).
//!
//! A click on a `secondlife://` link starts the viewer with the URL as its
//! argument ([`sl_viewer_platform::slurl_registration`]):
//!
//! - With a viewer already running, the URL is offered to that one over the
//!   session bus and this process ends ([`handed_over`]). The running viewer
//!   takes it from its [`IncomingSlurls`], asks the desktop for attention, and
//!   dispatches it as it would a clicked link, less what a link from outside
//!   may not do ([`crate::slurl_dispatch`]).
//! - With none running, a location is where this one logs in: at once with
//!   credentials ([`start_there`]), else filled into the login screen. A
//!   command (`secondlife:///app/…`) waits until the agent has arrived.
//!
//! Only a viewer with a window of its own takes part. A headless one, a
//! capture and a test are somebody's tool, not the viewer the user is looking
//! at; and one started with credentials starts a session of its own rather
//! than handing its URL over, since it was told who is to go there.

use bevy::prelude::*;
use sl_account_dirs::grid_dir_name;
use sl_client_bevy::LoginParams;
use sl_viewer_intents::{DispatchSlurl, SlurlOrigin};
use sl_viewer_people::incoming_im::WindowAttentionRequest;
use sl_viewer_platform::slurl_handoff::{HandOver, SlurlInbox, hand_over};
use sl_viewer_platform::url_linkify::{is_same_grid, is_slurl, parse_slurl};

use crate::slurl_dispatch::start_of;

/// How long the desktop is asked to draw attention to the viewer when a URL
/// arrives, in seconds: the click was made in another program's window.
const ATTENTION_SECONDS: f32 = 5.0;

/// Read a Second Life URL given on the command line.
///
/// # Errors
///
/// When it is no Second Life URL.
pub(crate) fn slurl_argument(text: &str) -> Result<String, String> {
    let text = text.trim();
    if is_slurl(text) {
        Ok(text.to_owned())
    } else {
        Err("expected a Second Life URL, such as secondlife://Region/128/128/24".to_owned())
    }
}

/// Offer `url` to a viewer already running; whether one took it. A bus that
/// cannot be asked is a warning, and this viewer then opens the URL itself.
pub(crate) fn handed_over(url: &str) -> bool {
    match hand_over(url) {
        Ok(HandOver::Taken) => {
            info!("the viewer already running opens {url}");
            true
        }
        Ok(HandOver::NobodyRunning) => false,
        Err(error) => {
            warn!("{url} could not be handed to a running viewer: {error}");
            false
        }
    }
}

/// Start taking the URLs handed to this viewer. Without a session bus there is
/// nobody to hand it any, which is a warning.
pub(crate) fn listen() -> Option<SlurlInbox> {
    SlurlInbox::listen()
        .inspect_err(|error| warn!("taking no Second Life links from the desktop: {error}"))
        .ok()
}

/// Have the login `params` start at the location `url` names, if it names one
/// on the grid that login is to. Otherwise the URL is given back, to wait for
/// the agent's arrival.
pub(crate) fn start_there(params: &mut LoginParams, url: String) -> Option<String> {
    let Some(link) = parse_slurl(&url) else {
        return Some(url);
    };
    let Some((grid, start)) = start_of(&link) else {
        return Some(url);
    };
    if grid
        .as_deref()
        .is_some_and(|grid| !is_same_grid(grid, &grid_dir_name(&params.login_uri)))
    {
        return Some(url);
    }
    info!("starting at {url}");
    params.request.start = start;
    None
}

/// The URLs other processes hand this viewer.
#[derive(Resource, Debug)]
pub(crate) struct IncomingSlurls(pub(crate) SlurlInbox);

/// Dispatches what arrives in [`IncomingSlurls`], for a viewer that has one.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct IncomingSlurlsPlugin;

impl Plugin for IncomingSlurlsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            take_incoming_slurls.run_if(resource_exists::<IncomingSlurls>),
        );
    }
}

/// Dispatch the URLs that have arrived, and ask for the user's attention.
fn take_incoming_slurls(
    incoming: Res<IncomingSlurls>,
    mut requests: MessageWriter<DispatchSlurl>,
    mut attention: MessageWriter<WindowAttentionRequest>,
) {
    let urls = incoming.0.drain();
    if urls.is_empty() {
        return;
    }
    attention.write(WindowAttentionRequest {
        seconds: ATTENTION_SECONDS,
    });
    for url in urls {
        info!("the desktop hands over {url}");
        requests.write(DispatchSlurl {
            url,
            origin: SlurlOrigin::System,
        });
    }
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{LoginParams, LoginRequest, RegionCoordinates, StartLocation};
    use sl_viewer_intents::{DispatchSlurl, SlurlOrigin};
    use sl_viewer_people::incoming_im::WindowAttentionRequest;
    use sl_viewer_platform::slurl_handoff::SlurlInbox;

    use super::{IncomingSlurls, IncomingSlurlsPlugin, slurl_argument, start_there};

    /// Every message of a kind written so far.
    fn taken<M: Message>(app: &mut App) -> Vec<M> {
        app.world_mut()
            .resource_mut::<Messages<M>>()
            .drain()
            .collect()
    }

    /// What the desktop hands over is dispatched as the system's, once, and
    /// the window asks for attention once for the lot.
    #[test]
    fn what_arrives_is_dispatched_as_the_systems() {
        let mut app = App::new();
        app.add_plugins(IncomingSlurlsPlugin)
            .add_message::<DispatchSlurl>()
            .add_message::<WindowAttentionRequest>()
            .insert_resource(IncomingSlurls(SlurlInbox::holding(&[
                "secondlife://Ahern/1/2/3",
                "secondlife:///app/search",
            ])));
        app.update();
        let dispatched: Vec<(String, SlurlOrigin)> = taken::<DispatchSlurl>(&mut app)
            .into_iter()
            .map(|request| (request.url, request.origin))
            .collect();
        assert_eq!(
            dispatched,
            [
                ("secondlife://Ahern/1/2/3".to_owned(), SlurlOrigin::System),
                ("secondlife:///app/search".to_owned(), SlurlOrigin::System),
            ]
        );
        assert_eq!(taken::<WindowAttentionRequest>(&mut app).len(), 1);
        app.update();
        assert_eq!(taken::<DispatchSlurl>(&mut app).len(), 0);
        assert_eq!(taken::<WindowAttentionRequest>(&mut app).len(), 0);
    }

    /// The command line takes a Second Life URL and nothing else.
    #[test]
    fn the_command_line_takes_only_a_slurl() {
        assert_eq!(
            slurl_argument(" secondlife://Ahern/1/2/3 "),
            Ok("secondlife://Ahern/1/2/3".to_owned())
        );
        assert!(slurl_argument("credentials.toml").is_err_and(|error| error.contains("URL")));
    }

    /// A login starts at a location on its own grid, named or not; a location
    /// on another grid and a command are given back.
    #[test]
    fn a_login_starts_at_a_location_on_its_grid() -> Result<(), Box<dyn core::error::Error>> {
        let start = |url: &str| -> Result<_, Box<dyn core::error::Error>> {
            let mut params = LoginParams {
                login_uri: "http://127.0.0.1:9000/".parse()?,
                request: LoginRequest::new("a", "b", "c", StartLocation::Home, "d", "e"),
            };
            let left = start_there(&mut params, url.to_owned());
            Ok((params.request.start, left))
        };
        let there = StartLocation::region("Ahern", RegionCoordinates::new(1.0, 2.0, 3.0));
        assert_eq!(start("secondlife://Ahern/1/2/3")?, (there.clone(), None));
        assert_eq!(start("hop://127.0.0.1:9000/Ahern/1/2/3")?, (there, None));
        for elsewhere in [
            "hop://grid.example:8002/Ahern/1/2/3",
            "secondlife:///app/teleport/Ahern/1/2/3",
        ] {
            assert_eq!(
                start(elsewhere)?,
                (StartLocation::Home, Some(elsewhere.to_owned()))
            );
        }
        Ok(())
    }
}
