//! How a set lives in the inventory: the folder names of `aoengine.cpp`.
//!
//! The overrider keeps every set in `#Firestorm/#AO`, so it travels with the
//! account and Firestorm reads the same sets. A set is a folder whose name
//! carries its options after colons, each state a folder in it, each group or
//! track a folder in its state's, and each animation a link whose description
//! is its place in the list:
//!
//! - set: `<name>[:SO][:SM][:DM][:**]` — override sits, be smart, no stands in
//!   mouselook, the default set;
//! - state: `<state>[:CT<seconds>][:CY][:RN]` — cycle time, cycle, random;
//! - group: `<name>:OR<place>`;
//! - track: `<name>:TR[:CT<seconds>][:CY][:RN]`.

use std::fmt::Write as _;

use crate::set::{AoSet, StateData, Track};

/// The folder in the inventory root that holds Firestorm's folders
/// (`ROOT_FIRESTORM_FOLDER`).
pub const ROOT_FIRESTORM_FOLDER: &str = "#Firestorm";

/// The folder in it that holds the sets (`ROOT_AO_FOLDER`).
pub const ROOT_AO_FOLDER: &str = "#AO";

/// A folder name's parts (`LLStringUtil::getTokens(name, ":")`, which drops
/// empty ones).
#[must_use]
pub fn tokens(name: &str) -> Vec<&str> {
    name.split(':').filter(|token| !token.is_empty()).collect()
}

/// A set folder's name and options.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the four flags are the folder name's four independent options"
)]
pub struct SetFolder {
    /// The set's name.
    pub name: String,
    /// `:SO`.
    pub sit_override: bool,
    /// `:SM`.
    pub smart: bool,
    /// `:DM`.
    pub mouselook_stand_disable: bool,
    /// `:**`.
    pub default: bool,
    /// The options it did not know, for the log.
    pub unknown: Vec<String>,
}

/// Read a set folder's name (`AOEngine::update`), `None` for a name that is
/// nothing but colons.
#[must_use]
pub fn parse_set_folder(name: &str) -> Option<SetFolder> {
    let parts = tokens(name);
    let (first, options) = parts.split_first()?;
    let mut folder = SetFolder {
        name: (*first).to_owned(),
        ..SetFolder::default()
    };
    for option in options {
        match *option {
            "SO" => folder.sit_override = true,
            "SM" => folder.smart = true,
            "DM" => folder.mouselook_stand_disable = true,
            "**" => folder.default = true,
            other => folder.unknown.push(other.to_owned()),
        }
    }
    Some(folder)
}

/// A set's folder name (`getSetFolderName`, plus `:**` for the default set
/// as `saveSet` adds it).
#[must_use]
pub fn set_folder_name(set: &AoSet, default: bool) -> String {
    let mut name = set.name.clone();
    if set.sit_override {
        name.push_str(":SO");
    }
    if set.smart {
        name.push_str(":SM");
    }
    if set.mouselook_stand_disable {
        name.push_str(":DM");
    }
    if default {
        name.push_str(":**");
    }
    name
}

/// The cycling options a state or track folder carries.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CycleOptions {
    /// `:CY`.
    pub cycle: bool,
    /// `:RN`.
    pub random: bool,
    /// `:CT<seconds>`.
    pub cycle_time: f32,
}

/// Read the cycling options after a state or track folder's name; `:TR` is
/// passed over and anything else is named in the second half.
#[must_use]
pub fn parse_cycle_options(options: &[&str]) -> (CycleOptions, Vec<String>) {
    let mut parsed = CycleOptions::default();
    let mut unknown = Vec::new();
    for option in options {
        match *option {
            "TR" => {}
            "CY" => parsed.cycle = true,
            "RN" => parsed.random = true,
            other => match other.strip_prefix("CT") {
                // `convertToF32` leaves the value alone when it fails.
                Some(seconds) => {
                    if let Ok(seconds) = seconds.trim().parse::<f32>() {
                        parsed.cycle_time = seconds;
                    }
                }
                None => unknown.push(other.to_owned()),
            },
        }
    }
    (parsed, unknown)
}

/// The `:CT…:CY:RN` tail of a state or track folder.
fn cycle_suffix(cycle: bool, random: bool, cycle_time: f32) -> String {
    let mut suffix = String::new();
    if cycle_time > 0.0 {
        let _written = write!(suffix, ":CT{cycle_time:.2}");
    }
    if cycle {
        suffix.push_str(":CY");
    }
    if random {
        suffix.push_str(":RN");
    }
    suffix
}

/// A state's folder name (`getStateFolderName`).
#[must_use]
pub fn state_folder_name(state: &StateData) -> String {
    format!(
        "{}{}",
        state.state.name(),
        cycle_suffix(state.cycle, state.random, state.cycle_time)
    )
}

/// A track's folder name (`getTrackFolderName`).
#[must_use]
pub fn track_folder_name(track: &Track) -> String {
    format!(
        "{}:TR{}",
        track.name,
        cycle_suffix(track.cycle, track.random, track.cycle_time)
    )
}

/// A group's folder name (`getGroupFolderName`): the place travels in the
/// name, since a folder has no description.
#[must_use]
pub fn group_folder_name(name: &str, sort_order: i32) -> String {
    format!("{name}:OR{sort_order}")
}

/// Whether a subfolder of a state folder is a track (any `:TR` option).
#[must_use]
pub fn is_track_folder(options: &[&str]) -> bool {
    options.contains(&"TR")
}

/// A group folder's place (`:OR<n>`), `-1` for none.
#[must_use]
pub fn group_sort_order(options: &[&str]) -> (i32, Vec<String>) {
    let mut order = -1;
    let mut unknown = Vec::new();
    for option in options {
        match option.strip_prefix("OR") {
            Some(number) => {
                if let Ok(number) = number.parse::<i32>() {
                    order = number;
                }
            }
            None => unknown.push((*option).to_owned()),
        }
    }
    (order, unknown)
}

/// A link's place from its description (`convertToS32`), `-1` for none.
#[must_use]
pub fn sort_order_of(description: &str) -> i32 {
    description.trim().parse::<i32>().unwrap_or(-1)
}

/// A name made fit for a folder (`sanitiseFolderName`): no `:` or `|`, only
/// printable ASCII, trimmed; `fallback` when nothing is left.
#[must_use]
pub fn sanitise_folder_name(name: &str, fallback: &str) -> String {
    let clean: String = name
        .chars()
        .filter(|character| *character != ':' && *character != '|')
        .filter(|character| (' '..='~').contains(character))
        .collect();
    let clean = clean.trim();
    if clean.is_empty() {
        fallback.to_owned()
    } else {
        clean.to_owned()
    }
}

/// Whether a set or group name may be used (`validateASCIIPrintableNoPipe`
/// and no `:`): printable ASCII with no `|` or `:`.
#[must_use]
pub fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().all(|character| {
            (' '..='~').contains(&character) && character != '|' && character != ':'
        })
}

/// The first free `Group <n>` of a state (`nextGroupName`).
#[must_use]
pub fn next_group_name(state: &StateData) -> String {
    first_free("Group", |candidate| {
        state
            .steps
            .iter()
            .any(|step| step.is_group && step.name == candidate)
    })
}

/// The first free `Track <n>` of a state (`nextTrackName`).
#[must_use]
pub fn next_track_name(state: &StateData) -> String {
    first_free("Track", |candidate| {
        state.tracks.iter().any(|track| track.name == candidate)
    })
}

/// `<prefix> 1`, `<prefix> 2`, … up to the first one not `taken`.
fn first_free(prefix: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut number: u32 = 1;
    loop {
        let candidate = format!("{prefix} {number}");
        if !taken(&candidate) {
            return candidate;
        }
        number = number.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_client_bevy::Uuid;

    use super::*;
    use crate::set::{AoState, Step};

    #[test]
    fn set_folders_round_trip_their_options() {
        let parsed = parse_set_folder("My AO:SO:DM:**:XX");
        assert_eq!(
            parsed,
            Some(SetFolder {
                name: "My AO".to_owned(),
                sit_override: true,
                smart: false,
                mouselook_stand_disable: true,
                default: true,
                unknown: vec!["XX".to_owned()],
            })
        );
        let mut set = AoSet::new(Uuid::nil(), "My AO");
        set.sit_override = true;
        set.smart = true;
        assert_eq!(set_folder_name(&set, true), "My AO:SO:SM:**");
        assert_eq!(set_folder_name(&set, false), "My AO:SO:SM");
        assert_eq!(parse_set_folder(":::"), None);
    }

    #[test]
    fn state_and_track_folders_carry_their_cycling() {
        let mut state = StateData::new(AoState::Walking);
        assert_eq!(state_folder_name(&state), "Walking");
        state.cycle = true;
        state.random = true;
        state.cycle_time = 12.5;
        assert_eq!(state_folder_name(&state), "Walking:CT12.50:CY:RN");
        let parts = tokens("Walking:CT12.50:CY:RN");
        let (options, unknown) = parse_cycle_options(parts.get(1..).unwrap_or_default());
        assert_eq!(
            options,
            CycleOptions {
                cycle: true,
                random: true,
                cycle_time: 12.5
            }
        );
        assert!(unknown.is_empty());

        let mut track = Track::new("Tail", Uuid::nil());
        assert_eq!(track_folder_name(&track), "Tail:TR");
        track.cycle = true;
        track.cycle_time = 3.0;
        assert_eq!(track_folder_name(&track), "Tail:TR:CT3.00:CY");
        assert!(is_track_folder(&tokens("Tail:TR:CY")));
        assert!(!is_track_folder(&tokens("Group 1:OR2")));
    }

    #[test]
    fn groups_keep_their_place_in_the_name() {
        assert_eq!(group_folder_name("Group 1", 3), "Group 1:OR3");
        assert_eq!(group_sort_order(&["OR3"]), (3, Vec::new()));
        assert_eq!(
            group_sort_order(&["ORx", "ZZ"]),
            (-1, vec!["ZZ".to_owned()])
        );
        assert_eq!(sort_order_of(" 4 "), 4);
        assert_eq!(sort_order_of("first"), -1);
    }

    #[test]
    fn names_are_cleaned_and_checked() {
        assert_eq!(sanitise_folder_name(" a:b|c\u{e9} ", "Group"), "abc");
        assert_eq!(sanitise_folder_name("::", "Group"), "Group");
        assert!(is_valid_name("Walks 2"));
        assert!(!is_valid_name("a:b"));
        assert!(!is_valid_name("a|b"));
        assert!(!is_valid_name("gr\u{fc}n"));
        assert!(!is_valid_name(""));
    }

    #[test]
    fn the_next_group_and_track_names_skip_the_taken_ones() {
        let mut state = StateData::new(AoState::Standing);
        assert_eq!(next_group_name(&state), "Group 1");
        state.steps.push(Step {
            name: "Group 1".to_owned(),
            inventory_id: Uuid::nil(),
            sort_order: 0,
            is_group: true,
            members: Vec::new(),
        });
        assert_eq!(next_group_name(&state), "Group 2");
        state.tracks.push(Track::new("Track 1", Uuid::nil()));
        state.tracks.push(Track::new("Track 2", Uuid::nil()));
        assert_eq!(next_track_name(&state), "Track 3");
    }
}
