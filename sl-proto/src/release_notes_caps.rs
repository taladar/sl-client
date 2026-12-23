//! What a region's `ServerReleaseNotes` capability names: the simulator's
//! release-notes page.
//!
//! The capability is a GET the region answers with a redirect, and the page
//! is the redirect's `Location:` header, not a body. The reference viewer
//! (`LLFloaterAbout::fetchServerReleaseNotesCoro`) asks with redirects off and
//! shows that header, since a browser outside the viewer cannot open the
//! capability URL itself. An HTTP runtime hands the session only a tagged
//! LLSD reply, so both runtimes put what they read into one small map built
//! here, [`server_release_notes_answer`] or [`server_release_notes_failure`],
//! and the session reads it back as a [`ServerReleaseNotes`].

use std::collections::HashMap;

use sl_wire::Llsd;

/// The answer map's key for the HTTP status the region answered with.
const STATUS_KEY: &str = "status";

/// The answer map's key for the `Location:` header, where there was one.
const LOCATION_KEY: &str = "location";

/// The answer map's key for why the request got no answer at all.
const ERROR_KEY: &str = "error";

/// What a region's `ServerReleaseNotes` capability answered.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ServerReleaseNotes {
    /// The redirect named a page: the `Location:` header, verbatim.
    Page(String),
    /// The region answered, but named no page: an answer without a
    /// `Location:` header (or with an empty one).
    NoPage {
        /// The HTTP status of the answer.
        status: u16,
    },
    /// The request got no answer: a transport failure, said in words.
    Unanswered {
        /// Why.
        reason: String,
    },
}

impl ServerReleaseNotes {
    /// The page, when the region named one.
    #[must_use]
    pub fn page(&self) -> Option<&str> {
        match self {
            Self::Page(page) => Some(page),
            Self::NoPage { .. } | Self::Unanswered { .. } => None,
        }
    }

    /// Reads a runtime's answer map back, as built by
    /// [`server_release_notes_answer`] or [`server_release_notes_failure`].
    /// A body that is neither is read as a failure that says so.
    #[must_use]
    pub fn from_answer(body: &Llsd) -> Self {
        if let Some(reason) = body.get(ERROR_KEY).and_then(Llsd::as_str) {
            return Self::Unanswered {
                reason: reason.to_owned(),
            };
        }
        let status = match body.get(STATUS_KEY) {
            Some(Llsd::Integer(status)) => u16::try_from(*status).ok(),
            _ => None,
        };
        let Some(status) = status else {
            return Self::Unanswered {
                reason: "the runtime's answer stated no status".to_owned(),
            };
        };
        match body.get(LOCATION_KEY).and_then(Llsd::as_str) {
            Some(page) if !page.trim().is_empty() => Self::Page(page.trim().to_owned()),
            _ => Self::NoPage { status },
        }
    }
}

/// The answer map a runtime hands the session for an answer of `status`
/// carrying the `Location:` header `location`, if it had one.
#[must_use]
pub fn server_release_notes_answer(status: u16, location: Option<&str>) -> Llsd {
    let mut map = HashMap::from([(STATUS_KEY.to_owned(), Llsd::Integer(i32::from(status)))]);
    if let Some(location) = location {
        let _previous = map.insert(LOCATION_KEY.to_owned(), Llsd::String(location.to_owned()));
    }
    Llsd::Map(map)
}

/// The answer map a runtime hands the session when the request got no answer,
/// with `reason` saying why.
#[must_use]
pub fn server_release_notes_failure(reason: &str) -> Llsd {
    Llsd::Map(HashMap::from([(
        ERROR_KEY.to_owned(),
        Llsd::String(reason.to_owned()),
    )]))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_wire::Llsd;

    use super::{ServerReleaseNotes, server_release_notes_answer, server_release_notes_failure};

    /// A redirect's `Location:` is the page, read back verbatim.
    #[test]
    fn a_redirect_names_its_page() {
        let answer =
            server_release_notes_answer(302, Some("http://opensimulator.org/wiki/0.9.2.1_Release"));
        let notes = ServerReleaseNotes::from_answer(&answer);
        assert_eq!(
            notes,
            ServerReleaseNotes::Page("http://opensimulator.org/wiki/0.9.2.1_Release".to_owned())
        );
        assert_eq!(
            notes.page(),
            Some("http://opensimulator.org/wiki/0.9.2.1_Release")
        );
    }

    /// An answer without a `Location:`, or with a blank one, names no page and
    /// keeps its status.
    #[test]
    fn an_answer_without_a_location_names_no_page() {
        assert_eq!(
            ServerReleaseNotes::from_answer(&server_release_notes_answer(404, None)),
            ServerReleaseNotes::NoPage { status: 404 }
        );
        assert_eq!(
            ServerReleaseNotes::from_answer(&server_release_notes_answer(302, Some("  "))),
            ServerReleaseNotes::NoPage { status: 302 }
        );
    }

    /// A request that got no answer says why.
    #[test]
    fn a_failure_says_why() {
        let notes =
            ServerReleaseNotes::from_answer(&server_release_notes_failure("connection refused"));
        assert_eq!(
            notes,
            ServerReleaseNotes::Unanswered {
                reason: "connection refused".to_owned()
            }
        );
        assert_eq!(notes.page(), None);
    }

    /// A body that is not a runtime's answer map is a failure that says so,
    /// not a silent "no page".
    #[test]
    fn a_body_of_another_shape_is_a_failure() {
        assert!(matches!(
            ServerReleaseNotes::from_answer(&Llsd::Undef),
            ServerReleaseNotes::Unanswered { .. }
        ));
    }
}
