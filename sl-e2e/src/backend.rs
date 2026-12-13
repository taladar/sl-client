//! Which way a stage runs its viewers: as processes, or as Apps in the test
//! process — chosen by the environment, never by rewriting a test. Each
//! `#[stage_test]` test pins one backend ([`pinned`]), so that a stage's
//! runs on the two backends are two nextest tests.

use core::cell::Cell;
use core::fmt;

use crate::error::StageError;

/// The environment variable that picks the backends a stage runs on.
pub const BACKEND_VARIABLE: &str = "SL_E2E_BACKEND";

/// How a stage's viewers run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// Each viewer is the real binary, `--headless --automation-socket`,
    /// reached over its socket.
    Process,
    /// Each viewer is the viewer's own builder's App, stepped on a
    /// thread of its own by an in-process host and reached over its link.
    InProcess,
}

impl Backend {
    /// The backend's name: in `SL_E2E_BACKEND`, in the artifact directory, in
    /// errors.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Process => "process",
            Self::InProcess => "in-process",
        }
    }

    /// The backends `value` (an `SL_E2E_BACKEND` value) names; unset is
    /// `both`, so a test covers both unless told otherwise.
    ///
    /// # Errors
    ///
    /// [`StageError::BackendVariable`] for anything but `process`,
    /// `in-process` or `both`.
    pub fn selected(value: Option<&str>) -> Result<Vec<Self>, StageError> {
        match value.map(str::trim) {
            None | Some("both" | "") => Ok(vec![Self::InProcess, Self::Process]),
            Some("process") => Ok(vec![Self::Process]),
            Some("in-process") => Ok(vec![Self::InProcess]),
            Some(other) => Err(StageError::BackendVariable(other.to_owned())),
        }
    }

    /// The backends the environment selects.
    ///
    /// # Errors
    ///
    /// As [`selected`](Self::selected).
    pub fn from_env() -> Result<Vec<Self>, StageError> {
        Self::selected(std::env::var(BACKEND_VARIABLE).ok().as_deref())
    }

    /// The backend this thread's test is pinned to ([`pinned`]), if any.
    #[must_use]
    pub fn pin() -> Option<Self> {
        PINNED.with(Cell::get)
    }
}

thread_local! {
    /// The backend [`pinned`] runs this thread's test on.
    static PINNED: Cell<Option<Backend>> = const { Cell::new(None) };
}

/// Restores the pin that was in place when it was made.
struct PinGuard(Option<Backend>);

impl Drop for PinGuard {
    fn drop(&mut self) {
        PINNED.with(|pin| pin.set(self.0));
    }
}

/// Run `test` with every stage it runs pinned to `backend`: what each test
/// `#[stage_test]` makes calls, so that one nextest test is one backend's
/// run. A stage runs on the pinned backend alone, and skips — saying so —
/// where `SL_E2E_BACKEND` or the stage's own
/// [`backends`](crate::StageBuilder::backends) leave it out.
pub fn pinned<R>(backend: Backend, test: impl FnOnce() -> R) -> R {
    let _restore = PinGuard(PINNED.with(|pin| pin.replace(Some(backend))));
    test()
}

/// The backends a stage runs on, out of those `selected` by the stage or
/// `SL_E2E_BACKEND`, under the pin `pin`: the pinned one alone, or `Err`
/// with why it skips when `selected` leaves it out.
pub(crate) fn under_pin(
    selected: Vec<Backend>,
    pin: Option<Backend>,
) -> Result<Vec<Backend>, String> {
    match pin {
        None => Ok(selected),
        Some(pin) if selected.contains(&pin) => Ok(vec![pin]),
        Some(pin) => Err(format!(
            "this test runs on the {pin} backend, which the stage's backends or \
             {BACKEND_VARIABLE} leave out"
        )),
    }
}

impl fmt::Display for Backend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{Backend, pinned, under_pin};
    use crate::error::StageError;

    /// Unset runs both, in-process first; each name runs its own; anything
    /// else is refused rather than silently running one.
    #[test]
    fn the_variable_selects_the_backends() -> Result<(), StageError> {
        assert_eq!(
            Backend::selected(None)?,
            [Backend::InProcess, Backend::Process]
        );
        assert_eq!(
            Backend::selected(Some("both"))?,
            [Backend::InProcess, Backend::Process]
        );
        assert_eq!(Backend::selected(Some("process"))?, [Backend::Process]);
        assert_eq!(
            Backend::selected(Some(" in-process "))?,
            [Backend::InProcess]
        );
        assert!(matches!(
            Backend::selected(Some("inprocess")),
            Err(StageError::BackendVariable(value)) if value == "inprocess"
        ));
        Ok(())
    }

    /// Unpinned, a stage runs on what was selected; pinned, on the pinned
    /// backend alone, or not at all where the selection leaves it out; and
    /// the pin holds only while its test runs.
    #[test]
    fn a_pin_narrows_the_selection_to_its_backend() {
        let both = vec![Backend::InProcess, Backend::Process];
        assert_eq!(under_pin(both.clone(), None), Ok(both.clone()));
        assert_eq!(
            under_pin(both, Some(Backend::Process)),
            Ok(vec![Backend::Process])
        );
        assert!(
            under_pin(vec![Backend::InProcess], Some(Backend::Process)).is_err(),
            "a pin the selection leaves out skips"
        );
        assert_eq!(Backend::pin(), None);
        let inside = pinned(Backend::InProcess, || {
            pinned(Backend::Process, Backend::pin)
        });
        assert_eq!(inside, Some(Backend::Process));
        assert_eq!(Backend::pin(), None, "the pin ends with its test");
    }
}
