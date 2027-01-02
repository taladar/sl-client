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
//! that keeps the setting true, and writes [`MaturityCeiling`]. Anything else
//! that wants the preference changed asks it to ([`SetMaturityPreference`]) and
//! hears what the grid then stored ([`MaturityPreferenceSettled`]).
//!
//! A grid that refuses the agent something for its rating says so in an alert,
//! which [`MaturityRefusal`] reads.

use bevy::prelude::*;
use sl_client_bevy::{AlertInfo, Maturity};
use sl_viewer_settings::ViewerSettings;

/// The account-scoped maturity preference: `"PG"`, `"M"` or `"A"` (the wire's
/// `access_prefs.max` short strings).
pub const SETTING_PREFERRED_MATURITY: &str = "PreferredMaturity";

/// The highest rating the account is entitled to (the login's
/// `agent_access_max`), or `None` before a login has stated one.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MaturityCeiling(pub Option<Maturity>);

/// A request to change the maturity preference to this rating, and to send it
/// to the grid even when the viewer believes the grid has it already.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetMaturityPreference(pub Maturity);

/// A [`SetMaturityPreference`] was carried out or given up.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaturityPreferenceSettled {
    /// The rating that was asked for.
    pub asked: Maturity,
    /// The rating the grid has stored, as far as it said.
    pub stored: Maturity,
}

/// What a grid refused the agent because of its maturity rating.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RefusedForMaturity {
    /// Going over a border into a region (`RegionEntryAccessBlocked`).
    RegionEntry,
    /// Claiming land (`LandClaimAccessBlocked`).
    LandClaim,
    /// Buying land (`LandBuyAccessBlocked`).
    LandBuy,
    /// A teleport (`TeleportEntryAccessBlocked`, or the `RegionTPAccessBlocked`
    /// that Second Life sends, measured on aditi).
    Teleport,
}

/// A refusal for a maturity rating, read from the alert that came with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaturityRefusal {
    /// What was refused.
    pub refused: RefusedForMaturity,
    /// The rating of the place: Moderate or Adult.
    pub rating: Maturity,
}

impl MaturityRefusal {
    /// The refusal `alert` states, or `None` for any other alert and for one
    /// that names no rating above General (the `_region_access` parameter):
    /// there is then nothing to choose a remedy by.
    #[must_use]
    pub fn from_alert(alert: &AlertInfo) -> Option<Self> {
        let refused = match alert.message.trim() {
            "RegionEntryAccessBlocked" => RefusedForMaturity::RegionEntry,
            "LandClaimAccessBlocked" => RefusedForMaturity::LandClaim,
            "LandBuyAccessBlocked" => RefusedForMaturity::LandBuy,
            "TeleportEntryAccessBlocked" | "RegionTPAccessBlocked" => RefusedForMaturity::Teleport,
            _other => return None,
        };
        let access = alert
            .parameters()
            .into_iter()
            .find(|(name, _value)| name == "_region_access")
            .and_then(|(_name, value)| value.parse::<u8>().ok())?;
        match Maturity::from_sim_access(access) {
            rating @ (Maturity::Mature | Maturity::Adult) => Some(Self { refused, rating }),
            _unrated_or_general => None,
        }
    }
}

/// Whether an account entitled to ratings up to `ceiling` may choose to be
/// shown `rating`.
///
/// A ceiling no grid stated (`None`, or an unknown one) holds nothing back.
#[must_use]
pub const fn may_choose_maturity(rating: Maturity, ceiling: Option<Maturity>) -> bool {
    match ceiling {
        None | Some(Maturity::Unknown) => true,
        Some(ceiling) => rating.permitted_by(ceiling),
    }
}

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
    use super::{
        MaturityCeiling, MaturityRefusal, RefusedForMaturity, SETTING_PREFERRED_MATURITY,
        highest_shown_maturity,
    };
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{AlertInfo, Maturity};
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

    /// An alert keyed `key` naming `access`, as Second Life sends it.
    fn alert(key: &str, access: &str) -> AlertInfo {
        AlertInfo {
            message: key.to_owned(),
            extra_params: format!(
                "<? LLSD/XML ?>\n<llsd><map><key>_region_access</key>\
                 <integer>{access}</integer></map></llsd>\n"
            ),
        }
    }

    /// The refusals aditi sends, for a border and for a teleport, are read with
    /// the rating they name.
    #[test]
    fn a_refusal_names_what_was_refused_and_the_rating() {
        assert_eq!(
            MaturityRefusal::from_alert(&alert("RegionEntryAccessBlocked", "21")),
            Some(MaturityRefusal {
                refused: RefusedForMaturity::RegionEntry,
                rating: Maturity::Mature,
            })
        );
        assert_eq!(
            MaturityRefusal::from_alert(&alert("RegionTPAccessBlocked", "42")),
            Some(MaturityRefusal {
                refused: RefusedForMaturity::Teleport,
                rating: Maturity::Adult,
            })
        );
    }

    /// Another alert, a rating that excludes nobody and a refusal that names
    /// no rating are not ones to choose a remedy for.
    #[test]
    fn an_alert_without_a_rating_is_no_maturity_refusal() {
        assert_eq!(
            MaturityRefusal::from_alert(&alert("TPCancelled", "42")),
            None
        );
        assert_eq!(
            MaturityRefusal::from_alert(&alert("RegionEntryAccessBlocked", "13")),
            None
        );
        assert_eq!(
            MaturityRefusal::from_alert(&AlertInfo {
                message: "RegionEntryAccessBlocked".to_owned(),
                extra_params: String::new(),
            }),
            None
        );
    }
}
