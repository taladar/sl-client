//! A chat line's gesture trigger: the reference's
//! `LLGestureMgr::triggerAndReviseString`.
//!
//! The line is split at spaces. The first word that is some active gesture's
//! trigger (compared ignoring ASCII case, as `compareInsensitive` does) fires
//! that gesture — one of them at random when several share the trigger — and
//! is replaced in the line by the gesture's replacement text: kept as typed
//! when the replacement only differs in case, dropped when the gesture has
//! none. Only the first trigger counts; later words pass through, even
//! another gesture's trigger. A line that fired a gesture comes back with its
//! runs of spaces made single, as the reference's does; one that fired none
//! is left exactly as it was.

use sl_client_bevy::{GestureAsset, InventoryKey};

/// What a line fired.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Triggered {
    /// The gesture the trigger fired.
    pub item: InventoryKey,
    /// The line with the trigger replaced. It may be empty, or start with a
    /// space where the dropped trigger was the first word; the sender trims
    /// it, as the reference's does.
    pub revised: String,
}

/// Find the gesture `line` fires among `gestures` and revise the line, or
/// `None` when no word is a trigger. `pick` chooses among `n` gestures sharing
/// the trigger, returning an index below `n`.
pub fn trigger_and_revise<'a>(
    line: &str,
    gestures: impl Iterator<Item = (InventoryKey, &'a GestureAsset)> + Clone,
    mut pick: impl FnMut(usize) -> usize,
) -> Option<Triggered> {
    let mut fired = None;
    let mut revised = String::new();
    let mut first = true;
    for word in line.split(' ').filter(|word| !word.is_empty()) {
        let mut replaced = false;
        if fired.is_none() {
            let matching: Vec<(InventoryKey, &GestureAsset)> = gestures
                .clone()
                .filter(|(_item, gesture)| gesture.trigger.eq_ignore_ascii_case(word))
                .collect();
            if !matching.is_empty() {
                let index = pick(matching.len()).min(matching.len().saturating_sub(1));
                if let Some(&(item, gesture)) = matching.get(index) {
                    if !gesture.replacement.is_empty() {
                        if !first {
                            revised.push(' ');
                        }
                        // Keep the user's capitalisation where it is only that.
                        if word.eq_ignore_ascii_case(&gesture.replacement) {
                            revised.push_str(word);
                        } else {
                            revised.push_str(&gesture.replacement);
                        }
                    }
                    fired = Some(item);
                    replaced = true;
                }
            }
        }
        if !replaced {
            if !first {
                revised.push(' ');
            }
            revised.push_str(word);
        }
        first = false;
    }
    fired.map(|item| Triggered { item, revised })
}

#[cfg(test)]
mod tests {
    use super::{Triggered, trigger_and_revise};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{GestureAsset, GestureKey, InventoryKey, Uuid};

    /// A gesture with `trigger` and `replacement` and no steps.
    fn gesture(trigger: &str, replacement: &str) -> GestureAsset {
        GestureAsset {
            key: GestureKey::NONE,
            mask: 0,
            trigger: trigger.to_owned(),
            replacement: replacement.to_owned(),
            steps: Vec::new(),
        }
    }

    /// The item `n`.
    fn item(n: u128) -> InventoryKey {
        InventoryKey::from(Uuid::from_u128(n))
    }

    /// Revise `line` against `gestures`, always picking the first match.
    fn revise(line: &str, gestures: &[(InventoryKey, GestureAsset)]) -> Option<Triggered> {
        trigger_and_revise(
            line,
            gestures.iter().map(|(key, gesture)| (*key, gesture)),
            |_n| 0,
        )
    }

    /// A trigger anywhere in the line is replaced, ignoring its case.
    #[test]
    fn a_trigger_is_replaced_ignoring_case() {
        let gestures = [(item(1), gesture("/hey", "Hey!"))];
        assert_eq!(
            revise("well /HEY there", &gestures),
            Some(Triggered {
                item: item(1),
                revised: "well Hey! there".to_owned()
            })
        );
    }

    /// A trigger without a replacement is dropped from the line.
    #[test]
    fn a_trigger_without_replacement_is_dropped() {
        let gestures = [(item(1), gesture("/wave", ""))];
        assert_eq!(
            revise("/wave", &gestures),
            Some(Triggered {
                item: item(1),
                revised: String::new()
            })
        );
        assert_eq!(
            revise("/wave  to  you", &gestures).map(|fired| fired.revised),
            Some(" to you".to_owned())
        );
    }

    /// A replacement that differs only in case keeps the word as typed.
    #[test]
    fn a_replacement_differing_in_case_keeps_the_word() {
        let gestures = [(item(1), gesture("lol", "LOL"))];
        assert_eq!(
            revise("Lol", &gestures).map(|fired| fired.revised),
            Some("Lol".to_owned())
        );
    }

    /// Only the first trigger fires; a later one passes through.
    #[test]
    fn only_the_first_trigger_fires() {
        let gestures = [(item(1), gesture("/a", "A")), (item(2), gesture("/b", "B"))];
        assert_eq!(
            revise("/b /a", &gestures),
            Some(Triggered {
                item: item(2),
                revised: "B /a".to_owned()
            })
        );
    }

    /// A line with no trigger fires nothing.
    #[test]
    fn a_line_without_trigger_fires_nothing() {
        let gestures = [(item(1), gesture("/hey", "Hey!"))];
        assert_eq!(revise("hey there", &gestures), None);
        assert_eq!(revise("", &gestures), None);
    }

    /// A gesture with no trigger is never fired by a word.
    #[test]
    fn an_empty_trigger_never_fires() {
        let gestures = [(item(1), gesture("", "x"))];
        assert_eq!(revise("a  b", &gestures), None);
    }

    /// Several gestures sharing a trigger are picked among.
    #[test]
    fn shared_triggers_are_picked_among() {
        let gestures = [
            (item(1), gesture("/hi", "one")),
            (item(2), gesture("/hi", "two")),
        ];
        let fired = trigger_and_revise(
            "/hi",
            gestures.iter().map(|(key, gesture)| (*key, gesture)),
            |n| {
                assert_eq!(n, 2);
                1
            },
        );
        assert_eq!(
            fired,
            Some(Triggered {
                item: item(2),
                revised: "two".to_owned()
            })
        );
    }
}
