//! Handing a Second Life URL to the viewer that is **already running**
//! (`viewer-os-slurl-handler-linux`).
//!
//! The desktop answers a click on a `secondlife://` link by starting the viewer
//! with the URL as an argument ([`crate::slurl_registration`]). With a viewer
//! already running that must not become a second login: the process just
//! started offers the URL to the running one ([`hand_over`]) and ends. The
//! running viewer takes such URLs through its [`SlurlInbox`].
//!
//! # The transport
//!
//! On Linux, D-Bus: a viewer with a window owns the name `BUS_NAME` on the
//! session bus and answers `OpenSlurl(s)`. The reference does the same
//! (`llappviewerlinux.cpp`, `GoSLURL`). The name is queued for, so with two
//! viewers running the second takes over when the first quits. The transport is
//! the only part that is Linux's: another platform's fills the same inbox, and
//! until it has one nobody is ever found running there.
//!
//! # What is trusted
//!
//! Nothing. Any program on the session bus can call this, and a web page can
//! make a browser do it. The inbox takes only a Second Life URL
//! ([`is_slurl`]), holds no more than `INBOX_LIMIT` of them, and the SLURL
//! dispatcher treats each as coming from outside the viewer.

use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Mutex, PoisonError};

use crate::url_linkify::is_slurl;

/// How many URLs wait for the viewer's next frame at most. A program that
/// floods the inbox is refused rather than served.
const INBOX_LIMIT: usize = 16;

/// What came of offering a URL to a running viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandOver {
    /// The running viewer took it.
    Taken,
    /// No viewer is running that could.
    NobodyRunning,
}

/// Why the running viewer could not be reached, or URLs cannot be taken.
#[derive(Debug, thiserror::Error)]
pub enum HandOffError {
    /// The session bus, or the viewer behind it, answered with an error.
    #[cfg(target_os = "linux")]
    #[error("the session bus: {0}")]
    Bus(#[from] zbus::Error),
}

/// Why the inbox refused a URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
enum Refusal {
    /// It is not a Second Life URL.
    #[error("not a Second Life URL")]
    NotASlurl,
    /// The inbox is full, or the viewer is gone.
    #[error("the viewer is not taking URLs at the moment")]
    NotTaking,
}

/// The transport's end of the inbox.
#[derive(Debug, Clone)]
struct InboxSender(SyncSender<String>);

impl InboxSender {
    /// Leave `url` for the viewer's next frame.
    fn take(&self, url: &str) -> Result<(), Refusal> {
        if !is_slurl(url) {
            return Err(Refusal::NotASlurl);
        }
        self.0
            .try_send(url.trim().to_owned())
            .map_err(|_full_or_gone| Refusal::NotTaking)
    }
}

/// The Second Life URLs other processes hand this viewer, while it is alive.
#[derive(Debug)]
pub struct SlurlInbox {
    /// What the transport leaves.
    urls: Mutex<Receiver<String>>,
    /// The transport, which stops listening when it is dropped.
    _listener: Option<transport::Listener>,
}

impl SlurlInbox {
    /// Start taking the URLs handed to a running viewer.
    ///
    /// # Errors
    ///
    /// [`HandOffError`] when the transport cannot listen, as with no session
    /// bus.
    pub fn listen() -> Result<Self, HandOffError> {
        let (sender, urls) = sync_channel(INBOX_LIMIT);
        Ok(Self {
            urls: Mutex::new(urls),
            _listener: Some(transport::listen(InboxSender(sender))?),
        })
    }

    /// The URLs handed over since the last call, oldest first.
    #[must_use]
    pub fn drain(&self) -> Vec<String> {
        self.urls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .try_iter()
            .collect()
    }

    /// An inbox no transport fills, holding `urls`: for a test of what reads
    /// one.
    #[must_use]
    pub fn holding(urls: &[&str]) -> Self {
        let (sender, receiver) = sync_channel(INBOX_LIMIT);
        let sender = InboxSender(sender);
        for url in urls {
            if let Err(refusal) = sender.take(url) {
                tracing::warn!("{url} not put in the inbox: {refusal}");
            }
        }
        Self {
            urls: Mutex::new(receiver),
            _listener: None,
        }
    }
}

/// Offer `url` to the viewer already running, if one is.
///
/// # Errors
///
/// [`HandOffError`] when that cannot be found out, or the running viewer
/// refused the URL.
pub fn hand_over(url: &str) -> Result<HandOver, HandOffError> {
    transport::hand_over(url)
}

/// The session bus.
#[cfg(target_os = "linux")]
mod transport {
    use core::time::Duration;

    use enumflags2::BitFlags;
    use zbus::blocking::{Connection, connection::Builder};
    use zbus::fdo::RequestNameReply;
    use zbus::names::ErrorName;

    use super::{HandOffError, HandOver, InboxSender, Refusal};

    /// The name a viewer that takes URLs owns on the session bus.
    const BUS_NAME: &str = "net.taladar.SlClientViewer";

    /// The object that takes them.
    const OBJECT_PATH: &str = "/net/taladar/SlClientViewer";

    /// The interface it takes them through.
    const INTERFACE: &str = "net.taladar.SlClientViewer";

    /// How long a viewer may take to answer. The answer comes from the bus
    /// connection's own thread, not from the frame loop, so a viewer busy
    /// loading still gives it at once.
    const ANSWER_TIMEOUT: Duration = Duration::from_secs(5);

    /// The object on the bus.
    struct SlurlService(InboxSender);

    #[zbus::interface(name = "net.taladar.SlClientViewer")]
    impl SlurlService {
        /// Act on a Second Life URL.
        fn open_slurl(&self, url: &str) -> zbus::fdo::Result<()> {
            self.0.take(url).map_err(|refusal| match refusal {
                Refusal::NotASlurl => zbus::fdo::Error::InvalidArgs(refusal.to_string()),
                Refusal::NotTaking => zbus::fdo::Error::LimitsExceeded(refusal.to_string()),
            })
        }
    }

    /// The connection that owns the name; the name is given up with it.
    #[derive(Debug)]
    pub(super) struct Listener(#[expect(dead_code, reason = "held, never called")] Connection);

    /// Serve the object on the connection `builder` makes.
    pub(super) fn serve(builder: Builder<'_>, inbox: InboxSender) -> zbus::Result<Connection> {
        builder.serve_at(OBJECT_PATH, SlurlService(inbox))?.build()
    }

    /// Own the name on the session bus, or wait in line for it.
    pub(super) fn listen(inbox: InboxSender) -> Result<Listener, HandOffError> {
        let connection = serve(Builder::session()?, inbox)?;
        // No flags: neither replace the owner nor give up when there is one.
        match connection.request_name_with_flags(BUS_NAME, BitFlags::empty())? {
            RequestNameReply::InQueue => tracing::info!(
                "another viewer already takes the desktop's Second Life links; \
                 this one does once that has quit"
            ),
            RequestNameReply::PrimaryOwner
            | RequestNameReply::Exists
            | RequestNameReply::AlreadyOwner => {
                tracing::info!("taking the desktop's Second Life links as {BUS_NAME}");
            }
        }
        Ok(Listener(connection))
    }

    /// Call the owner of the name on the session bus.
    pub(super) fn hand_over(url: &str) -> Result<HandOver, HandOffError> {
        let connection = Builder::session()?.method_timeout(ANSWER_TIMEOUT).build()?;
        call(&connection, Some(BUS_NAME), url)
    }

    /// Call `OpenSlurl` at `destination`.
    pub(super) fn call(
        connection: &Connection,
        destination: Option<&str>,
        url: &str,
    ) -> Result<HandOver, HandOffError> {
        match connection.call_method(
            destination,
            OBJECT_PATH,
            Some(INTERFACE),
            "OpenSlurl",
            &(url,),
        ) {
            Ok(_taken) => Ok(HandOver::Taken),
            Err(zbus::Error::MethodError(name, _message, _reply)) if is_nobody(&name) => {
                Ok(HandOver::NobodyRunning)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Whether the bus's error `name` says that nobody owns the name called.
    pub(super) fn is_nobody(name: &ErrorName<'_>) -> bool {
        matches!(
            name.as_str(),
            "org.freedesktop.DBus.Error.ServiceUnknown"
                | "org.freedesktop.DBus.Error.NameHasNoOwner"
        )
    }
}

/// A platform whose transport is still to come
/// (`viewer-os-native-integration-windows`, `-macos`): no viewer is ever found
/// running.
#[cfg(not(target_os = "linux"))]
mod transport {
    use super::{HandOffError, HandOver, InboxSender};

    /// Keeps the inbox's sending end, so that the inbox reads as empty.
    #[derive(Debug)]
    pub(super) struct Listener(#[expect(dead_code, reason = "held, never called")] InboxSender);

    /// Nothing to listen on.
    pub(super) fn listen(inbox: InboxSender) -> Result<Listener, HandOffError> {
        Ok(Listener(inbox))
    }

    /// Nobody to ask.
    pub(super) fn hand_over(_url: &str) -> Result<HandOver, HandOffError> {
        Ok(HandOver::NobodyRunning)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{INBOX_LIMIT, InboxSender, Refusal, SlurlInbox, sync_channel};

    /// The inbox keeps Second Life URLs in order, gives each out once, and
    /// refuses anything else.
    #[test]
    fn the_inbox_takes_only_slurls() {
        let inbox = SlurlInbox::holding(&[
            "secondlife://Ahern/1/2/3",
            "https://example.com/",
            "file:///etc/passwd",
            "hop://grid.example/Sandbox",
        ]);
        assert_eq!(
            inbox.drain(),
            ["secondlife://Ahern/1/2/3", "hop://grid.example/Sandbox"]
        );
        assert_eq!(inbox.drain(), Vec::<String>::new());
    }

    /// A flood is refused once the inbox is full.
    #[test]
    fn a_full_inbox_refuses() {
        let (sender, _urls) = sync_channel(INBOX_LIMIT);
        let sender = InboxSender(sender);
        let taken = (0..INBOX_LIMIT.saturating_mul(2))
            .filter(|_| sender.take("secondlife://Ahern/1/2/3").is_ok())
            .count();
        assert_eq!(taken, INBOX_LIMIT);
        assert_eq!(
            sender.take("secondlife://Ahern/1/2/3"),
            Err(Refusal::NotTaking)
        );
    }

    /// Over D-Bus itself, between two ends of a socket rather than on
    /// anybody's session bus: a SLURL arrives, and what is none is refused.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_slurl_crosses_the_bus() -> Result<(), Box<dyn core::error::Error>> {
        use std::os::unix::net::UnixStream;

        use zbus::blocking::connection::Builder;

        use super::{HandOver, transport};

        let (ours, theirs) = UnixStream::pair()?;
        let (sender, urls) = sync_channel(INBOX_LIMIT);
        let guid = zbus::Guid::generate();
        // Each end waits for the other's half of the handshake.
        let server = std::thread::spawn(move || {
            transport::serve(
                Builder::async_io_unix_stream(theirs).server(guid)?.p2p(),
                InboxSender(sender),
            )
        });
        let client = Builder::async_io_unix_stream(ours).p2p().build()?;
        let _server = server.join().map_err(|_panic| "the server panicked")??;
        let taken = transport::call(&client, None, "secondlife://Ahern/1/2/3")?;
        assert_eq!(taken, HandOver::Taken);
        assert_eq!(urls.try_recv()?, "secondlife://Ahern/1/2/3");
        let refused = transport::call(&client, None, "https://example.com/");
        assert!(matches!(
            refused,
            Err(super::HandOffError::Bus(zbus::Error::MethodError(..)))
        ));
        assert_eq!(urls.try_iter().count(), 0);
        Ok(())
    }

    /// The bus says that no viewer runs by naming the missing owner; any other
    /// error is one.
    #[cfg(target_os = "linux")]
    #[test]
    fn only_a_missing_owner_means_nobody_is_running() -> Result<(), zbus::names::Error> {
        use zbus::names::ErrorName;

        use super::transport::is_nobody;

        assert!(is_nobody(&ErrorName::try_from(
            "org.freedesktop.DBus.Error.ServiceUnknown"
        )?));
        assert!(!is_nobody(&ErrorName::try_from(
            "org.freedesktop.DBus.Error.InvalidArgs"
        )?));
        Ok(())
    }
}
