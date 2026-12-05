//! Where and how a runtime sends the agent's maturity preference.
//!
//! The reference viewer sets it through `UpdateAgentInformation`
//! (`LLAgent::sendMaturityPreferenceToServer`), POSTing
//! `{ access_prefs: { max } }` and reading the stored preference back from the
//! same shape. `AgentPreferences` takes the identical body and answers with
//! the whole stored set, so a region that withholds the first is sent the same
//! body there. [`maturity_preference_post`] makes that choice once for both
//! runtimes.

use crate::session::{CAP_AGENT_PREFERENCES, CAP_UPDATE_AGENT_INFORMATION};
use crate::types::Maturity;

/// The capabilities a maturity change can go to, in the order they are tried:
/// the reference's own, then the general preferences one.
const MATURITY_PREFERENCE_CAPS: [&str; 2] = [CAP_UPDATE_AGENT_INFORMATION, CAP_AGENT_PREFERENCES];

/// One capability POST a runtime makes on the session's behalf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapPost {
    /// The capability's name, which also tags its reply for
    /// [`Session::handle_caps_event`](crate::Session::handle_caps_event).
    pub cap: &'static str,
    /// The capability's URL.
    pub url: String,
    /// The LLSD/XML body.
    pub body: String,
}

/// The POST that sets the maturity preference to `maturity`, given the
/// region's capability URLs by name: to `UpdateAgentInformation` where the
/// region grants it, else to `AgentPreferences`.
///
/// `None` when the region grants neither, or when `maturity` is
/// [`Maturity::Unknown`], which names no rating to send.
#[must_use]
pub fn maturity_preference_post(
    maturity: Maturity,
    url_of: impl Fn(&str) -> Option<String>,
) -> Option<CapPost> {
    let max = maturity.to_login_access()?;
    let (cap, url) = MATURITY_PREFERENCE_CAPS
        .into_iter()
        .find_map(|cap| url_of(cap).map(|url| (cap, url)))?;
    Some(CapPost {
        cap,
        url,
        body: sl_wire::build_agent_preferences_request(&sl_wire::AgentPreferences {
            max_access_pref: Some(max.to_owned()),
            ..sl_wire::AgentPreferences::default()
        }),
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{CapPost, maturity_preference_post};
    use crate::session::{CAP_AGENT_PREFERENCES, CAP_UPDATE_AGENT_INFORMATION};
    use crate::types::Maturity;

    /// A region granting the named capabilities, each at a URL naming it.
    fn granting(names: &'static [&'static str]) -> impl Fn(&str) -> Option<String> {
        move |cap| {
            names
                .contains(&cap)
                .then(|| format!("https://sim.example/{cap}"))
        }
    }

    /// The `max` a body carries under `access_prefs`.
    fn max_of(post: &CapPost) -> Result<Option<String>, String> {
        let body = sl_wire::parse_llsd_xml(&post.body).map_err(|error| error.to_string())?;
        sl_wire::parse_agent_preferences(&body)
            .map(|preferences| preferences.max_access_pref)
            .map_err(|error| error.to_string())
    }

    #[test]
    fn goes_to_update_agent_information_where_granted() -> Result<(), String> {
        let post = maturity_preference_post(
            Maturity::Pg,
            granting(&[CAP_AGENT_PREFERENCES, CAP_UPDATE_AGENT_INFORMATION]),
        )
        .ok_or("no post")?;
        assert_eq!(post.cap, CAP_UPDATE_AGENT_INFORMATION);
        assert_eq!(post.url, "https://sim.example/UpdateAgentInformation");
        assert_eq!(max_of(&post)?, Some("PG".to_owned()));
        Ok(())
    }

    #[test]
    fn falls_back_to_agent_preferences() -> Result<(), String> {
        let post = maturity_preference_post(Maturity::Adult, granting(&[CAP_AGENT_PREFERENCES]))
            .ok_or("no post")?;
        assert_eq!(post.cap, CAP_AGENT_PREFERENCES);
        assert_eq!(max_of(&post)?, Some("A".to_owned()));
        Ok(())
    }

    #[test]
    fn sends_nothing_without_either_capability_or_a_rating() {
        assert_eq!(
            maturity_preference_post(Maturity::Mature, granting(&[])),
            None
        );
        assert_eq!(
            maturity_preference_post(Maturity::Unknown, granting(&[CAP_UPDATE_AGENT_INFORMATION])),
            None
        );
    }
}
