//! Importing a set from an AO notecard: the reference's `parseNotecard`.
//!
//! The notecard is the one a scripted ZHAO-II (or Firestorm-exported) AO
//! keeps beside its animations: one line per state, `[ State ]` followed by
//! the animations separated by `|`, where `a, b` makes a group that plays
//! together. The state may be named the Firestorm way (`[ Walking ]`) or the
//! ZHAO-II way (`[ Walk.N ]`); `#` starts a comment line. The animations are
//! looked up by name among the items in the notecard's own folder.

use sl_client_bevy::InventoryKey;

use crate::folders::next_group_name;
use crate::set::{Animation, AoSet, AoState, Step};

/// Something wrong with one line, said as the reference's notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportNotice {
    /// A line not starting with `[` (`AOImportNoStatePrefix`).
    NoStatePrefix {
        /// The line, counted from 1 in the notecard's text.
        line: usize,
    },
    /// A line with no `]` (`AOImportNoValidDelimiter`).
    NoValidDelimiter {
        /// The line, counted from 1 in the notecard's text.
        line: usize,
    },
    /// A state no set has (`AOImportStateNameNotFound`).
    StateNameNotFound {
        /// The name as written.
        name: String,
    },
    /// An animation not in the notecard's folder
    /// (`AOImportAnimationNotFound`).
    AnimationNotFound {
        /// The name as written.
        name: String,
    },
}

impl ImportNotice {
    /// The notice's template name.
    #[must_use]
    pub const fn template(&self) -> &'static str {
        match self {
            Self::NoStatePrefix { .. } => "AOImportNoStatePrefix",
            Self::NoValidDelimiter { .. } => "AOImportNoValidDelimiter",
            Self::StateNameNotFound { .. } => "AOImportStateNameNotFound",
            Self::AnimationNotFound { .. } => "AOImportAnimationNotFound",
        }
    }
}

/// What reading a notecard came to.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportResult {
    /// The set read, named after the notecard, or `None` when no line gave
    /// it an animation (`AOImportInvalid`).
    pub set: Option<AoSet>,
    /// The lines that could not be used, in order.
    pub notices: Vec<ImportNotice>,
}

/// Read `text`, the body of the notecard `name`, into a set; `item_named`
/// finds an item of the notecard's folder by its name (and its asset, which
/// may not be known).
#[must_use]
pub fn parse_notecard(
    name: &str,
    text: &str,
    mut item_named: impl FnMut(&str) -> Option<(InventoryKey, Option<sl_client_bevy::Uuid>)>,
) -> ImportResult {
    let mut set = AoSet::new(sl_client_bevy::Uuid::nil(), name);
    let mut notices = Vec::new();
    let mut valid = false;
    for (index, raw) in text.lines().enumerate() {
        let line_number = index.saturating_add(1);
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if !line.starts_with('[') {
            notices.push(ImportNotice::NoStatePrefix { line: line_number });
            continue;
        }
        let Some(end) = line.find(']') else {
            notices.push(ImportNotice::NoValidDelimiter { line: line_number });
            continue;
        };
        let state_name = line.get(1..end).unwrap_or_default().trim();
        let Some(state) = AoState::by_name(state_name) else {
            notices.push(ImportNotice::StateNameNotFound {
                name: state_name.to_owned(),
            });
            continue;
        };
        let rest = line.get(end.saturating_add(1)..).unwrap_or_default();
        let Some(data) = set.state_mut(state) else {
            continue;
        };
        for step_text in rest.split('|').filter(|step| !step.is_empty()) {
            let mut members = Vec::new();
            for member in step_text.split(',') {
                let member = member.trim();
                if member.is_empty() {
                    continue;
                }
                let Some((item_id, asset_id)) = item_named(member) else {
                    notices.push(ImportNotice::AnimationNotFound {
                        name: member.to_owned(),
                    });
                    continue;
                };
                members.push(Animation {
                    name: member.to_owned(),
                    asset_id,
                    item_id,
                    original_id: item_id,
                    sort_order: i32::try_from(members.len()).unwrap_or(i32::MAX),
                });
            }
            if members.is_empty() {
                continue;
            }
            let is_group = members.len() > 1;
            let step_name = if is_group {
                next_group_name(data)
            } else {
                members
                    .first()
                    .map(|member| member.name.clone())
                    .unwrap_or_default()
            };
            data.steps.push(Step {
                name: step_name,
                inventory_id: sl_client_bevy::Uuid::nil(),
                sort_order: i32::try_from(data.steps.len()).unwrap_or(i32::MAX),
                is_group,
                members,
            });
            valid = true;
        }
    }
    ImportResult {
        set: valid.then_some(set),
        notices,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_client_bevy::Uuid;

    use super::*;
    use crate::set::StateData;

    /// The notecard folder's items: `Walk A` … as numbered items.
    fn folder(name: &str) -> Option<(InventoryKey, Option<Uuid>)> {
        let number = match name {
            "Walk A" => 1,
            "Walk B" => 2,
            "Stand 1" => 3,
            "Stand 2" => 4,
            _other => return None,
        };
        Some((InventoryKey::from(Uuid::from_u128(number)), None))
    }

    /// The step names of `state` in `set`.
    fn step_names(set: &AoSet, state: AoState) -> Vec<(String, usize)> {
        set.state(state)
            .map(|data: &StateData| {
                data.steps
                    .iter()
                    .map(|step| (step.name.clone(), step.members.len()))
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn zhao_and_firestorm_state_names_both_import() {
        let text = "# my AO\n[ Walk.N ]Walk A|Walk B\n[ Standing ] Stand 1 , Stand 2 | Stand 1\n\n";
        let result = parse_notecard("Imported", text, folder);
        assert_eq!(result.notices, Vec::new());
        let set = result
            .set
            .unwrap_or_else(|| AoSet::new(Uuid::nil(), "none"));
        assert_eq!(set.name, "Imported");
        assert_eq!(
            step_names(&set, AoState::Walking),
            vec![("Walk A".to_owned(), 1), ("Walk B".to_owned(), 1)]
        );
        assert_eq!(
            step_names(&set, AoState::Standing),
            vec![("Group 1".to_owned(), 2), ("Stand 1".to_owned(), 1)]
        );
    }

    #[test]
    fn bad_lines_are_named_and_skipped() {
        let text = "Walk A\n[ Walking Walk A\n[ Strolling ]Walk A\n[ Walking ]Missing|Walk B";
        let result = parse_notecard("Set", text, folder);
        assert_eq!(
            result.notices,
            vec![
                ImportNotice::NoStatePrefix { line: 1 },
                ImportNotice::NoValidDelimiter { line: 2 },
                ImportNotice::StateNameNotFound {
                    name: "Strolling".to_owned()
                },
                ImportNotice::AnimationNotFound {
                    name: "Missing".to_owned()
                },
            ]
        );
        let set = result
            .set
            .unwrap_or_else(|| AoSet::new(Uuid::nil(), "none"));
        assert_eq!(
            step_names(&set, AoState::Walking),
            vec![("Walk B".to_owned(), 1)]
        );
    }

    #[test]
    fn a_notecard_with_nothing_usable_is_invalid() {
        let result = parse_notecard("Set", "[ Walking ]Missing\n", folder);
        assert_eq!(result.set, None);
        assert_eq!(
            result.notices.first().map(ImportNotice::template),
            Some("AOImportAnimationNotFound")
        );
    }
}
