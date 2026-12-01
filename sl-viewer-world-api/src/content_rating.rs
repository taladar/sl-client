//! Which content ratings the account is shown.
//!
//! Two facts decide it, and neither is enough alone: the rating the resident
//! **asked for** (the `PreferredMaturity` setting) and the rating the account
//! is **entitled to** (the login's `agent_access_max`). The reference viewer
//! asks both at once (`LLAgentAccess::canAccessMature` / `canAccessAdult`), and
//! every surface that filters by rating asks it the same way, so the rule is
//! stated once here: search composes its queries with it and the world map
//! picks its layers by it.
//!
//! The Preferences window's general tab owns the conversation with the grid
//! that keeps the setting true, and writes [`MaturityCeiling`].

use bevy::prelude::*;
use sl_client_bevy::Maturity;
use sl_viewer_settings::ViewerSettings;

/// The account-scoped maturity preference: `"PG"`, `"M"` or `"A"` (the wire's
/// `access_prefs.max` short strings).
pub const SETTING_PREFERRED_MATURITY: &str = "PreferredMaturity";

/// The highest rating the account is entitled to (the login's
/// `agent_access_max`), or `None` before a login has stated one.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MaturityCeiling(pub Option<Maturity>);

/// The highest rating the account is shown: its preference, held to its
/// ceiling.
///
/// A preference that cannot be read (no settings, or an unknown value) is
/// General, the setting's own default. A ceiling that is missing or unknown
/// holds nothing back: a grid that never stated one must not lock its
/// residents to General.
#[must_use]
pub fn highest_shown_maturity(
    settings: Option<&ViewerSettings>,
    ceiling: Option<&MaturityCeiling>,
) -> Maturity {
    let stored =
        settings.and_then(|settings| settings.store().get_str(SETTING_PREFERRED_MATURITY).ok());
    let preferred = match Maturity::from_login_access(stored) {
        Maturity::Unknown => Maturity::Pg,
        rated => rated,
    };
    match ceiling.and_then(|ceiling| ceiling.0) {
        None | Some(Maturity::Unknown) => preferred,
        Some(ceiling) if preferred.permitted_by(ceiling) => preferred,
        Some(ceiling) => ceiling,
    }
}

#[cfg(test)]
mod tests {
    use super::{MaturityCeiling, SETTING_PREFERRED_MATURITY, highest_shown_maturity};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::Maturity;
    use sl_settings::{SettingValue, SettingsStore};
    use sl_viewer_settings::ViewerSettings;

    /// Settings whose preference is `preferred`.
    fn preferring(preferred: &str) -> ViewerSettings {
        let mut store = SettingsStore::new();
        store
            .register(
                SETTING_PREFERRED_MATURITY,
                SettingValue::String(preferred.to_owned()),
                "rating",
            )
            .ok();
        ViewerSettings::from_store_for_test(store)
    }

    /// The lower of the preference and the ceiling is what is shown.
    #[test]
    fn the_preference_is_held_to_the_ceiling() {
        let shown = |preferred: &str, ceiling: Maturity| {
            highest_shown_maturity(
                Some(&preferring(preferred)),
                Some(&MaturityCeiling(Some(ceiling))),
            )
        };
        assert_eq!(shown("PG", Maturity::Adult), Maturity::Pg);
        assert_eq!(shown("M", Maturity::Adult), Maturity::Mature);
        assert_eq!(shown("A", Maturity::Adult), Maturity::Adult);
        assert_eq!(shown("A", Maturity::Mature), Maturity::Mature);
        assert_eq!(shown("A", Maturity::Pg), Maturity::Pg);
    }

    /// An unstated ceiling holds nothing back; an unreadable preference is
    /// General.
    #[test]
    fn what_is_unknown_falls_back_the_safe_way() {
        let adult = preferring("A");
        assert_eq!(highest_shown_maturity(Some(&adult), None), Maturity::Adult);
        assert_eq!(
            highest_shown_maturity(
                Some(&adult),
                Some(&MaturityCeiling(Some(Maturity::Unknown)))
            ),
            Maturity::Adult
        );
        assert_eq!(highest_shown_maturity(None, None), Maturity::Pg);
        assert_eq!(
            highest_shown_maturity(Some(&preferring("made-up")), None),
            Maturity::Pg
        );
    }
}
