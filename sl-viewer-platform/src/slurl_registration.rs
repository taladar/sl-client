//! Making this viewer the desktop's program for **Second Life links**
//! (`viewer-os-slurl-handler-linux`): what a click on a `secondlife://` or
//! `hop://` URL in a browser or a chat program starts.
//!
//! On Linux a program claims a URL scheme with a `.desktop` file naming
//! `x-scheme-handler/<scheme>` among its MIME types, and is made the default
//! for it with `xdg-mime`. That is what the reference's
//! `register_secondlifeprotocol.sh` does, on every start; here it is done only
//! when the user asks, in the preferences, as it takes the links away from
//! whichever viewer had them.
//!
//! The entry starts this binary with the URL alone. Whether that becomes a
//! login or is handed to a viewer already running is
//! [`crate::slurl_handoff`]'s.
//!
//! A viewer with no window of its own is a test's or an unattended run's, and
//! must not change whose desktop it runs on: [`SlurlHandlerBackend`] says so.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use bevy::prelude::*;
use bevy::tasks::{IoTaskPool, Task, block_on, futures_lite::future::poll_once};

/// The entry's file name. Not the viewer's own application id: a packaged
/// viewer's menu entry has that name, and this one would hide it.
const DESKTOP_FILE: &str = "sl-client-bevy-viewer-slurl-handler.desktop";

/// The MIME types of the two schemes, as the desktop names them.
const SCHEME_TYPES: [&str; 2] = ["x-scheme-handler/secondlife", "x-scheme-handler/hop"];

/// Whether the desktop may be asked and changed.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SlurlHandlerBackend {
    /// The user's desktop: an interactive viewer.
    #[default]
    Desktop,
    /// Left alone: a viewer with no window of its own.
    Untouched,
}

/// A request about the desktop's Second Life links.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlurlHandlerRequest {
    /// Find out which program opens them.
    Ask,
    /// Have this viewer open them.
    Register,
}

/// Which program opens the desktop's Second Life links, as far as is known.
#[derive(Resource, Debug, Clone, PartialEq, Eq, Default)]
pub enum SlurlHandlerStatus {
    /// Nobody has asked yet.
    #[default]
    Unknown,
    /// The desktop is being asked or changed.
    Working,
    /// This viewer.
    Ours,
    /// No program.
    Nobody,
    /// Another one: the name of its desktop entry.
    Other(String),
    /// It could not be found out, or not changed: why.
    Failed(String),
}

/// Why the desktop could not be asked or changed.
#[derive(Debug, thiserror::Error)]
enum RegistrationError {
    /// This platform, or this run, has no such registration.
    #[error("this viewer cannot be registered here")]
    Unsupported,
    /// The platform names no directory for the user's applications.
    #[error("no directory for the user's applications")]
    NoDirectory,
    /// The binary's own path is not known.
    #[error("the viewer's own path is not known: {0}")]
    NoBinary(#[source] std::io::Error),
    /// The binary's path cannot be written in a desktop entry.
    #[error("the viewer's path {0} cannot be written in a desktop entry")]
    BinaryPath(PathBuf),
    /// The entry could not be written.
    #[error("the desktop entry: {0}")]
    Entry(#[source] std::io::Error),
    /// A desktop tool could not be started.
    #[error("{tool}: {source}")]
    Start {
        /// The tool.
        tool: &'static str,
        /// Why.
        #[source]
        source: std::io::Error,
    },
    /// A desktop tool failed.
    #[error("{tool} failed ({status}): {message}")]
    Tool {
        /// The tool.
        tool: &'static str,
        /// How it ended.
        status: std::process::ExitStatus,
        /// What it said.
        message: String,
    },
}

/// The `Exec` value's quoting of `path`: quoted, with the characters the
/// Desktop Entry Specification reserves escaped, a `%` doubled, and the whole
/// escaped once more as every string value is. `None` for a path that is no
/// UTF-8 or holds a control character, which no entry can carry.
fn exec_quoted(path: &Path) -> Option<String> {
    let path = path.to_str()?;
    if path.chars().any(char::is_control) {
        return None;
    }
    let mut quoted = String::with_capacity(path.len().saturating_add(2));
    quoted.push('"');
    for character in path.chars() {
        match character {
            '"' | '`' | '$' => {
                quoted.push_str("\\\\");
                quoted.push(character);
            }
            '\\' => quoted.push_str("\\\\\\\\"),
            '%' => quoted.push_str("%%"),
            _other => quoted.push(character),
        }
    }
    quoted.push('"');
    Some(quoted)
}

/// The desktop entry that starts `binary` with a clicked link.
fn desktop_entry(binary: &Path) -> Result<String, RegistrationError> {
    let exec =
        exec_quoted(binary).ok_or_else(|| RegistrationError::BinaryPath(binary.to_path_buf()))?;
    Ok(format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Second Life links (sl-client)\n\
         Exec={exec} -- %u\n\
         Terminal=false\n\
         NoDisplay=true\n\
         StartupNotify=true\n\
         StartupWMClass=sl-client-bevy-viewer\n\
         MimeType={};\n",
        SCHEME_TYPES.join(";")
    ))
}

/// Run a desktop tool to its end, and fail unless it succeeded.
fn run(tool: &'static str, command: &mut Command) -> Result<Output, RegistrationError> {
    let output = command
        .output()
        .map_err(|source| RegistrationError::Start { tool, source })?;
    if output.status.success() {
        return Ok(output);
    }
    Err(RegistrationError::Tool {
        tool,
        status: output.status,
        message: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
    })
}

/// Where the user's desktop entries are, and this binary.
#[derive(Debug, Clone)]
struct Registration {
    /// `$XDG_DATA_HOME/applications`.
    applications: PathBuf,
    /// The binary the entry starts.
    binary: PathBuf,
}

impl Registration {
    /// This process's.
    fn of_this_process() -> Result<Self, RegistrationError> {
        if !cfg!(target_os = "linux") {
            return Err(RegistrationError::Unsupported);
        }
        let directories = directories::BaseDirs::new().ok_or(RegistrationError::NoDirectory)?;
        Ok(Self {
            applications: directories.data_dir().join("applications"),
            binary: std::env::current_exe().map_err(RegistrationError::NoBinary)?,
        })
    }

    /// Write the entry, and answer where it is.
    fn write_entry(&self) -> Result<PathBuf, RegistrationError> {
        let entry = desktop_entry(&self.binary)?;
        fs_err::create_dir_all(&self.applications).map_err(RegistrationError::Entry)?;
        let file = self.applications.join(DESKTOP_FILE);
        fs_err::write(&file, entry).map_err(RegistrationError::Entry)?;
        Ok(file)
    }

    /// Write the entry and make it the default for both schemes.
    fn register(&self) -> Result<(), RegistrationError> {
        let _file = self.write_entry()?;
        // The cache a desktop may look entries up in. The default below names
        // the entry itself, so a machine without the tool still works.
        if let Err(error) = run(
            "update-desktop-database",
            Command::new("update-desktop-database").arg(&self.applications),
        ) {
            warn!("the desktop's entry cache was not updated: {error}");
        }
        run(
            "xdg-mime",
            Command::new("xdg-mime")
                .arg("default")
                .arg(DESKTOP_FILE)
                .args(SCHEME_TYPES),
        )?;
        Ok(())
    }

    /// What the desktop's answer `default`, a desktop entry's name, means:
    /// ours only while the entry still starts this binary.
    fn read_default(&self, default: &str) -> SlurlHandlerStatus {
        let default = default.trim();
        if default.is_empty() {
            return SlurlHandlerStatus::Nobody;
        }
        let ours = default == DESKTOP_FILE
            && fs_err::read_to_string(self.applications.join(DESKTOP_FILE))
                .ok()
                .zip(desktop_entry(&self.binary).ok())
                .is_some_and(|(written, wanted)| written == wanted);
        if ours {
            SlurlHandlerStatus::Ours
        } else {
            SlurlHandlerStatus::Other(default.to_owned())
        }
    }

    /// Ask the desktop which program opens `secondlife://` links.
    fn status(&self) -> Result<SlurlHandlerStatus, RegistrationError> {
        let [secondlife, _hop] = SCHEME_TYPES;
        let answer = run(
            "xdg-mime",
            Command::new("xdg-mime").args(["query", "default", secondlife]),
        )?;
        Ok(self.read_default(&String::from_utf8_lossy(&answer.stdout)))
    }
}

/// Carry `request` out. Starts other programs, so never on the frame's thread.
fn carry_out(request: SlurlHandlerRequest) -> Result<SlurlHandlerStatus, RegistrationError> {
    let registration = Registration::of_this_process()?;
    if request == SlurlHandlerRequest::Register {
        registration.register()?;
    }
    registration.status()
}

/// The request being carried out.
#[derive(Resource, Default)]
struct RunningRequest(Option<Task<SlurlHandlerStatus>>);

/// Start what was asked for, one at a time; a registration wins over a
/// question in the same frame, as it answers that too. What is asked while one
/// runs waits for it.
fn start_requests(
    mut requests: MessageReader<SlurlHandlerRequest>,
    backend: Res<SlurlHandlerBackend>,
    mut running: ResMut<RunningRequest>,
    mut status: ResMut<SlurlHandlerStatus>,
    mut waiting: Local<Option<SlurlHandlerRequest>>,
) {
    for request in requests.read() {
        if *waiting != Some(SlurlHandlerRequest::Register) {
            *waiting = Some(*request);
        }
    }
    if running.0.is_some() {
        return;
    }
    let Some(request) = waiting.take() else {
        return;
    };
    if *backend == SlurlHandlerBackend::Untouched {
        *status = SlurlHandlerStatus::Failed(RegistrationError::Unsupported.to_string());
        return;
    }
    *status = SlurlHandlerStatus::Working;
    running.0 = Some(IoTaskPool::get().spawn(async move {
        carry_out(request).unwrap_or_else(|error| {
            warn!("the desktop's Second Life links: {error}");
            SlurlHandlerStatus::Failed(error.to_string())
        })
    }));
}

/// Take the answer of the request being carried out, once there is one.
fn finish_requests(mut running: ResMut<RunningRequest>, mut status: ResMut<SlurlHandlerStatus>) {
    let Some(answer) = running
        .bypass_change_detection()
        .0
        .as_mut()
        .and_then(|task| block_on(poll_once(task)))
    else {
        return;
    };
    running.0 = None;
    *status = answer;
}

/// Answers [`SlurlHandlerRequest`]s through [`SlurlHandlerStatus`].
#[derive(Debug, Clone, Copy, Default)]
pub struct SlurlRegistrationPlugin;

impl Plugin for SlurlRegistrationPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SlurlHandlerBackend>()
            .init_resource::<SlurlHandlerStatus>()
            .init_resource::<RunningRequest>()
            .add_message::<SlurlHandlerRequest>()
            .add_systems(Update, (start_requests, finish_requests).chain());
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use bevy::prelude::*;
    use pretty_assertions::assert_eq;

    use super::{
        DESKTOP_FILE, Registration, SlurlHandlerBackend, SlurlHandlerRequest, SlurlHandlerStatus,
        SlurlRegistrationPlugin, desktop_entry, exec_quoted,
    };

    /// A boxed error, so a test can `?`.
    type TestError = Box<dyn core::error::Error>;

    /// The entry claims both schemes and hands the link over after `--`, so
    /// that no link can be read as an option.
    #[test]
    fn the_entry_claims_both_schemes() -> Result<(), TestError> {
        let entry = desktop_entry(Path::new("/opt/viewer/sl-client-bevy-viewer"))?;
        let lines: Vec<&str> = entry.lines().collect();
        assert_eq!(lines.first(), Some(&"[Desktop Entry]"));
        assert!(lines.contains(&"Exec=\"/opt/viewer/sl-client-bevy-viewer\" -- %u"));
        assert!(
            lines.contains(&"MimeType=x-scheme-handler/secondlife;x-scheme-handler/hop;"),
            "{entry}"
        );
        Ok(())
    }

    /// A path is quoted as the specification's two rounds of escaping ask, and
    /// one that no entry can carry is refused.
    #[test]
    fn a_path_is_quoted_for_the_entry() {
        for (path, quoted) in [
            ("/opt/my viewer/v", "\"/opt/my viewer/v\""),
            ("/opt/100%/v", "\"/opt/100%%/v\""),
            ("/opt/$a/v", r#""/opt/\\$a/v""#),
            (r"/opt/a\b/v", r#""/opt/a\\\\b/v""#),
        ] {
            assert_eq!(exec_quoted(Path::new(path)).as_deref(), Some(quoted));
        }
        assert_eq!(exec_quoted(Path::new("/opt/a\nExec=evil")), None);
    }

    /// The desktop's answer is ours only while the entry starts this binary.
    #[test]
    fn the_answer_names_who_opens_the_links() -> Result<(), TestError> {
        let root = std::env::temp_dir().join(format!("sl-slurl-entry-{}", std::process::id()));
        let registration = |binary: &str| Registration {
            applications: root.join("applications"),
            binary: PathBuf::from(binary),
        };
        let here = registration("/opt/a/viewer");
        assert_eq!(here.read_default("\n"), SlurlHandlerStatus::Nobody);
        assert_eq!(
            here.read_default(DESKTOP_FILE),
            SlurlHandlerStatus::Other(DESKTOP_FILE.to_owned()),
            "no entry is written yet"
        );
        let file = here.write_entry()?;
        assert_eq!(file, root.join("applications").join(DESKTOP_FILE));
        let ours = here.read_default(&format!("{DESKTOP_FILE}\n"));
        let moved = registration("/opt/b/viewer").read_default(DESKTOP_FILE);
        let other = here.read_default("secondlife-protocol.desktop\n");
        fs_err::remove_dir_all(&root)?;
        assert_eq!(ours, SlurlHandlerStatus::Ours);
        assert_eq!(moved, SlurlHandlerStatus::Other(DESKTOP_FILE.to_owned()));
        assert_eq!(
            other,
            SlurlHandlerStatus::Other("secondlife-protocol.desktop".to_owned())
        );
        Ok(())
    }

    /// A viewer with no window of its own changes nothing, and says so.
    #[test]
    fn a_viewer_without_a_window_leaves_the_desktop_alone() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, SlurlRegistrationPlugin))
            .insert_resource(SlurlHandlerBackend::Untouched);
        app.world_mut().write_message(SlurlHandlerRequest::Register);
        app.update();
        assert!(matches!(
            app.world().resource::<SlurlHandlerStatus>(),
            SlurlHandlerStatus::Failed(_)
        ));
    }
}
