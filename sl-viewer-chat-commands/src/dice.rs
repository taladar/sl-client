//! The dice roll, the reference's `FSCmdLineRollDice` branch of
//! `cmd_line_chat` (`rolld [dice] [faces] [modifier type] [modifier]`).
//!
//! Up to 100 dice of up to 1000 faces each; no arguments roll one six-sided
//! die. One modifier at most, its type and its number as two words:
//!
//! - `+` / `-` add to or take from the total;
//! - `>` / `<` count the dice at or above / at or below the number as
//!   successes, and total only those;
//! - `!`, `!>` and `!<` explode: a die equal to / at or above / at or below
//!   the number is rolled again as well;
//! - `!p`, `!p>` and `!p<` penetrate: the same, with the extra die one less;
//! - `r`, `r>` and `r<` reroll: the die is replaced.
//!
//! A run of more than 1000 rolls stops with the reference's freeze guard.

use super::parse::leading_int;

/// The most dice one roll takes.
const MAX_DICE: i32 = 100;

/// The most faces a die may have.
const MAX_FACES: i32 = 1000;

/// The largest magnitude a modifier may have.
const MAX_MODIFIER: i32 = 1000;

/// How many rolls one command may make before the freeze guard stops it.
const FREEZE_GUARD: u32 = 1000;

/// One line a roll reports, before it is put into words.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::module_name_repetitions,
    reason = "named where the reports put it into words, beside the other \
              commands' lines"
)]
pub enum DiceLine {
    /// One die: its number in the roll, its faces and what it shows, `1d6-1`
    /// when a penetration took one off.
    Die {
        /// The die's number, from 1.
        index: i32,
        /// Its faces.
        faces: i32,
        /// What it rolled.
        value: i32,
        /// Whether it is a penetrating die, one less than it rolled.
        penetrated: bool,
    },
    /// The last die succeeded.
    Success,
    /// The last die exploded.
    Exploded,
    /// The last die penetrated.
    Penetrated,
    /// The last die is rolled again.
    Reroll,
    /// How many dice succeeded.
    Successes(i32),
    /// The total: `[dice]d[faces][modifier]: [result]`.
    Total {
        /// How many dice.
        dice: i32,
        /// Their faces.
        faces: i32,
        /// The modifier as typed (`+5`, `>15`), empty for none.
        modifier: String,
        /// The total.
        result: i32,
    },
    /// The dice or faces are out of range.
    Limits,
    /// The modifier is not one of the known types or out of range.
    ModifierInvalid,
    /// The rolls ran past the freeze guard.
    FreezeGuard,
}

/// The modifier types the reference accepts.
const MODIFIER_TYPES: [&str; 13] = [
    "+", "-", "<", ">", "!>", "!<", "!", "!p", "!p>", "!p<", "r", "r>", "r<",
];

/// Roll `args` (the words after the command), drawing each die from `roll`,
/// which answers a number in `0..faces`.
pub fn roll(args: &[&str], mut roll: impl FnMut(u32) -> u32) -> Vec<DiceLine> {
    let mut lines = Vec::new();
    let counts = args
        .first()
        .and_then(|dice| leading_int(dice))
        .zip(args.get(1).and_then(|faces| leading_int(faces)));
    let Some((dice, faces)) = counts else {
        // No (complete) count: one standard die, reported as the total only.
        let value = die(6, &mut roll);
        lines.push(DiceLine::Total {
            dice: 1,
            faces: 6,
            modifier: String::new(),
            result: value,
        });
        return lines;
    };
    if !(1..=MAX_DICE).contains(&dice) || !(1..=MAX_FACES).contains(&faces) {
        lines.push(DiceLine::Limits);
        return lines;
    }
    let modifier_type = args.get(2).map(|kind| kind.to_lowercase());
    let modifier = args.get(3).and_then(|number| leading_int(number));
    let (kind, modifier) = match (modifier_type, modifier) {
        (None, _) => (String::new(), 0),
        (Some(kind), Some(modifier))
            if MODIFIER_TYPES.contains(&kind.as_str())
                && (-MAX_MODIFIER..=MAX_MODIFIER).contains(&modifier) =>
        {
            (kind, modifier)
        }
        (Some(_kind), _invalid) => {
            lines.push(DiceLine::ModifierInvalid);
            return lines;
        }
    };
    // Whether a die showing `value` sets off the modifier family `base`:
    // `base` alone on the number, `base>` at or above it, `base<` at or below.
    let hit = |base: &str, value: i32| {
        (kind == base && value == modifier)
            || (kind == format!("{base}>") && value >= modifier)
            || (kind == format!("{base}<") && value <= modifier)
    };
    let mut result = 0_i32;
    let mut successes = 0_i32;
    let mut index = 1_i32;
    let mut rolls = 0_u32;
    let mut penetrating = false;
    while index <= dice {
        let mut value = die(faces, &mut roll);
        if penetrating {
            value = value.saturating_sub(1);
        }
        lines.push(DiceLine::Die {
            index,
            faces,
            value,
            penetrated: penetrating,
        });
        penetrating = false;
        result = result.saturating_add(value);
        index = index.saturating_add(1);
        if kind == "<" || kind == ">" {
            let success = if kind == "<" {
                value <= modifier
            } else {
                value >= modifier
            };
            if success {
                lines.push(DiceLine::Success);
                successes = successes.saturating_add(1);
            } else {
                result = result.saturating_sub(value);
            }
        } else if hit("!", value) {
            lines.push(DiceLine::Exploded);
            index = index.saturating_sub(1);
        } else if hit("!p", value) {
            lines.push(DiceLine::Penetrated);
            penetrating = true;
            index = index.saturating_sub(1);
        } else if hit("r", value) {
            result = result.saturating_sub(value);
            lines.push(DiceLine::Reroll);
            index = index.saturating_sub(1);
        }
        rolls = rolls.saturating_add(1);
        if rolls > FREEZE_GUARD {
            lines.push(DiceLine::FreezeGuard);
            return lines;
        }
    }
    match kind.as_str() {
        "+" => result = result.saturating_add(modifier),
        "-" => result = result.saturating_sub(modifier),
        "<" | ">" => lines.push(DiceLine::Successes(successes)),
        _other => {}
    }
    lines.push(DiceLine::Total {
        dice,
        faces,
        modifier: if kind.is_empty() {
            String::new()
        } else {
            format!("{kind}{modifier}")
        },
        result,
    });
    lines
}

/// One die of `faces` faces, `1..=faces`.
fn die(faces: i32, roll: &mut impl FnMut(u32) -> u32) -> i32 {
    let faces = u32::try_from(faces).unwrap_or(1).max(1);
    let value = roll(faces).min(faces.saturating_sub(1));
    i32::try_from(value).unwrap_or(0).saturating_add(1)
}

#[cfg(test)]
mod tests {
    use super::{DiceLine, roll};
    use pretty_assertions::assert_eq;

    /// A roller answering `values` in turn (each already `0`-based), then 0.
    fn fixed(values: &[u32]) -> impl FnMut(u32) -> u32 + use<> {
        let owned = values.to_vec();
        let mut values = owned.into_iter();
        move |_faces| values.next().unwrap_or(0)
    }

    /// The total line of `dice`d`faces` with `modifier` and `result`.
    fn total(dice: i32, faces: i32, modifier: &str, result: i32) -> DiceLine {
        DiceLine::Total {
            dice,
            faces,
            modifier: modifier.to_owned(),
            result,
        }
    }

    /// A plain die line.
    const fn die(index: i32, faces: i32, value: i32) -> DiceLine {
        DiceLine::Die {
            index,
            faces,
            value,
            penetrated: false,
        }
    }

    /// No arguments, or only one, roll one six-sided die and report the total
    /// alone.
    #[test]
    fn no_count_rolls_one_standard_die() {
        assert_eq!(roll(&[], fixed(&[3])), vec![total(1, 6, "", 4)]);
        assert_eq!(roll(&["3"], fixed(&[5])), vec![total(1, 6, "", 6)]);
    }

    /// Each die is reported, then the total; a bonus is added after.
    #[test]
    fn dice_are_summed_with_a_bonus() {
        assert_eq!(
            roll(&["2", "20", "+", "5"], fixed(&[9, 0])),
            vec![die(1, 20, 10), die(2, 20, 1), total(2, 20, "+5", 16)]
        );
    }

    /// Successes count only the dice that make it.
    #[test]
    fn successes_total_only_the_dice_that_succeed() {
        assert_eq!(
            roll(&["3", "10", ">", "6"], fixed(&[7, 1, 5])),
            vec![
                die(1, 10, 8),
                DiceLine::Success,
                die(2, 10, 2),
                die(3, 10, 6),
                DiceLine::Success,
                DiceLine::Successes(2),
                total(3, 10, ">6", 14),
            ]
        );
    }

    /// An exploding die rolls again and both count; a penetrating one's
    /// extra die is one less.
    #[test]
    fn explosions_and_penetrations_add_dice() {
        assert_eq!(
            roll(&["1", "6", "!", "6"], fixed(&[5, 2])),
            vec![
                die(1, 6, 6),
                DiceLine::Exploded,
                die(1, 6, 3),
                total(1, 6, "!6", 9),
            ]
        );
        assert_eq!(
            roll(&["1", "6", "!p>", "5"], fixed(&[5, 3])),
            vec![
                die(1, 6, 6),
                DiceLine::Penetrated,
                DiceLine::Die {
                    index: 1,
                    faces: 6,
                    value: 3,
                    penetrated: true,
                },
                total(1, 6, "!p>5", 9),
            ]
        );
    }

    /// A reroll replaces the die.
    #[test]
    fn rerolls_replace_the_die() {
        assert_eq!(
            roll(&["1", "6", "r<", "2"], fixed(&[0, 4])),
            vec![
                die(1, 6, 1),
                DiceLine::Reroll,
                die(1, 6, 5),
                total(1, 6, "r<2", 5),
            ]
        );
    }

    /// Out-of-range counts, a bad modifier and an endless explosion are each
    /// refused.
    #[test]
    fn refusals() {
        assert_eq!(roll(&["0", "6"], fixed(&[])), vec![DiceLine::Limits]);
        assert_eq!(roll(&["101", "6"], fixed(&[])), vec![DiceLine::Limits]);
        assert_eq!(roll(&["1", "1001"], fixed(&[])), vec![DiceLine::Limits]);
        assert_eq!(
            roll(&["1", "6", "*", "2"], fixed(&[])),
            vec![DiceLine::ModifierInvalid]
        );
        assert_eq!(
            roll(&["1", "6", "+"], fixed(&[])),
            vec![DiceLine::ModifierInvalid]
        );
        assert_eq!(
            roll(&["1", "6", "+", "1001"], fixed(&[])),
            vec![DiceLine::ModifierInvalid]
        );
        let endless = roll(&["1", "6", "!>", "0"], fixed(&[]));
        assert_eq!(endless.last(), Some(&DiceLine::FreezeGuard));
    }
}
