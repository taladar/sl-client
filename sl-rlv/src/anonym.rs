//! The **anonymiser** — the one place a name or a location is rewritten
//! before the user sees it.
//!
//! `@shownames` and `@showloc` cannot be enforced by refusing anything: the
//! chat, the hover text and the notices arrive regardless, carrying the very
//! names and places the restriction is about. So the reference rewrites them,
//! everywhere, through three helpers in `RlvUtil` and one in `RlvStrings`:
//!
//! - [`anonym`] — the stand-in for a resident's name: one of 28 phrases ("A
//!   resident", "That stranger", …), picked by a hash of the legacy name so
//!   one person reads the same way every time they speak;
//! - [`filter_names`] — every nearby resident's display name and legacy name
//!   in a piece of free text, replaced by their anonym (or by nothing, for
//!   `@shownearby`'s "there is nobody here");
//! - [`filter_location`] — every known region's name and the current parcel's
//!   name, replaced by "(Hidden region)" / "(Hidden parcel)";
//! - [`filter_mentions`] — a chat mention link (`secondlife:///app/agent/
//!   <id>/mention`) to a hidden resident, replaced by `@` and their anonym.
//!
//! Every match is a whole word, case-insensitively, as the reference's
//! `\b<name>\b` regex with `icase` makes it.
//!
//! What decides *whose* name is hidden is [`RlvInfoHiding`]; these functions
//! only do the rewriting, so a caller with a fixed answer (a test, a headless
//! bot) can use them without a state machine.
//!
//! Reference (Firestorm, read-only): `rlvcommon.cpp` (`RlvStrings::getAnonym`,
//! `RlvUtil::filterLocation`, `RlvUtil::filterNames`,
//! `RlvUtil::filterMentions`), `skins/default/xui/en/rlva_strings.xml` (the
//! anonym array and the `hidden_*` strings).

use std::borrow::Cow;

use regex::{NoExpand, Regex, RegexBuilder};
use uuid::Uuid;

use crate::display::RlvInfoHiding;

/// The phrases a hidden resident's name is replaced by, in the reference's
/// order (`rlva_strings.xml`, its anonym array); [`anonym`] picks one by hash,
/// so the order is part of which phrase a name maps to.
pub const ANONYM_NAMES: [&str; 28] = [
    "A resident",
    "This resident",
    "That resident",
    "An individual",
    "This individual",
    "That individual",
    "A person",
    "This person",
    "That person",
    "A stranger",
    "This stranger",
    "That stranger",
    "A being",
    "This being",
    "That being",
    "An agent",
    "This agent",
    "That agent",
    "A soul",
    "This soul",
    "That soul",
    "Somebody",
    "Some people",
    "Someone",
    "Mysterious one",
    "An unknown being",
    "Unidentified one",
    "An unknown person",
];

/// What a hidden region's name reads as (`hidden_region`).
pub const HIDDEN_REGION: &str = "(Hidden region)";

/// What a hidden parcel's name reads as (`hidden_parcel`).
pub const HIDDEN_PARCEL: &str = "(Hidden parcel)";

/// What any other hidden location detail reads as (`hidden_generic`).
pub const HIDDEN_GENERIC: &str = "(Hidden)";

/// The stand-in for the resident whose legacy name is `legacy_name`
/// (`RlvStrings::getAnonym`).
///
/// The reference sums the name's bytes as C `char`s — signed on every
/// platform it ships for, so a byte above `0x7f` subtracts — into an unsigned
/// 32-bit total and takes it modulo the number of phrases. Copying that
/// exactly is what makes a resident read as the same phrase here as in the
/// reference, which matters to anyone comparing notes across viewers.
#[must_use]
pub fn anonym(legacy_name: &str) -> &'static str {
    let hash = legacy_name.bytes().fold(0_u32, |hash, byte| {
        hash.wrapping_add(i32::from(i8::from_ne_bytes([byte])).cast_unsigned())
    });
    let count = u32::try_from(ANONYM_NAMES.len()).unwrap_or(u32::MAX);
    hash.checked_rem(count)
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| ANONYM_NAMES.get(index))
        .copied()
        .unwrap_or("Someone")
}

/// The legacy name the reference hashes (`LLAvatarName::getLegacyName`):
/// `"First Last"`, with the `Resident` surname kept.
#[must_use]
pub fn legacy_name(first: &str, last: &str) -> String {
    format!("{first} {last}")
}

/// One resident a piece of text may name: who they are and the two names
/// they may be called by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlvKnownName {
    /// The resident.
    pub id: Uuid,
    /// Their display name.
    pub display: String,
    /// Their legacy name, `"First Last"`.
    pub legacy: String,
}

impl RlvKnownName {
    /// A resident called `display`, legacy name `legacy`.
    #[must_use]
    pub fn new(id: Uuid, display: impl Into<String>, legacy: impl Into<String>) -> Self {
        Self {
            id,
            display: display.into(),
            legacy: legacy.into(),
        }
    }
}

/// A case-insensitive whole-word matcher for `literal`, or `None` for one the
/// regex engine refuses (only a pathologically long name could be).
fn whole_word(literal: &str) -> Option<Regex> {
    RegexBuilder::new(&format!(r"\b{}\b", regex::escape(literal)))
        .case_insensitive(true)
        .build()
        .ok()
}

/// `text` with every whole-word, case-insensitive occurrence of `literal`
/// replaced by `replacement`.
fn replace_word(text: &mut String, literal: &str, replacement: &str) {
    if literal.is_empty() {
        // An empty pattern matches at every word boundary; the reference
        // would scatter the placeholder through the text. Nothing to hide.
        return;
    }
    if let Some(matcher) = whole_word(literal)
        && let Cow::Owned(replaced) = matcher.replace_all(text, NoExpand(replacement))
    {
        *text = replaced;
    }
}

/// Hide the names of the residents in `nearby` that `hiding` says may not be
/// shown, in free text (`RlvUtil::filterNames`), and any mention link to one.
///
/// Each hidden resident's display name and legacy name become their
/// [`anonym`] — or, with `clear`, nothing at all, which is what
/// `@shownearby` asks of hover text: it may not even say *somebody* is near.
/// `clear` also ignores the `@shownames` exceptions, as the reference's
/// "aggressive culling" does. A name of two bytes or fewer is left alone (it
/// would match inside ordinary words), and of the two names the longer one
/// is replaced first when it contains the other, so "Jo Smith" does not end
/// up as "A resident Smith".
///
/// `filter_legacy` is the reference's switch for replacing the legacy name
/// too; every caller but the nearby chat's sender name passes `true`.
pub fn filter_names(
    text: &mut String,
    hiding: &RlvInfoHiding,
    own: Uuid,
    nearby: &[RlvKnownName],
    filter_legacy: bool,
    clear: bool,
) {
    for resident in nearby {
        if !clear && hiding.can_show_name(resident.id, own) {
            continue;
        }
        let replacement = if clear { "" } else { anonym(&resident.legacy) };
        let display_too = resident.display.len() > 2;
        let legacy_too = filter_legacy && resident.legacy.len() > 2;
        let legacy_contains_display = resident
            .legacy
            .to_lowercase()
            .contains(&resident.display.to_lowercase());
        if legacy_contains_display {
            if legacy_too {
                replace_word(text, &resident.legacy, replacement);
            }
            if display_too {
                replace_word(text, &resident.display, replacement);
            }
        } else {
            if display_too {
                replace_word(text, &resident.display, replacement);
            }
            if legacy_too {
                replace_word(text, &resident.legacy, replacement);
            }
        }
    }
    filter_mentions(text, hiding, own, |id| {
        nearby
            .iter()
            .find(|resident| resident.id == id)
            .map(|resident| resident.legacy.clone())
    });
}

/// Hide where the user is, in free text (`RlvUtil::filterLocation`): every
/// name in `regions` (the regions the viewer is connected to) becomes
/// [`HIDDEN_REGION`] and `parcel` (the parcel the user stands on) becomes
/// [`HIDDEN_PARCEL`].
pub fn filter_location<'name>(
    text: &mut String,
    regions: impl IntoIterator<Item = &'name str>,
    parcel: Option<&str>,
) {
    filter_location_with(text, regions, parcel, HIDDEN_REGION, HIDDEN_PARCEL);
}

/// [`filter_location`] with the placeholders given — a viewer's translation
/// of "(Hidden region)" and "(Hidden parcel)".
pub fn filter_location_with<'name>(
    text: &mut String,
    regions: impl IntoIterator<Item = &'name str>,
    parcel: Option<&str>,
    hidden_region: &str,
    hidden_parcel: &str,
) {
    for region in regions {
        replace_word(text, region, hidden_region);
    }
    if let Some(parcel) = parcel {
        replace_word(text, parcel, hidden_parcel);
    }
}

/// The chat mention link the reference rewrites: an agent link ending in
/// `/mention`, under either SLURL scheme (`APP_HEADER_REGEX`).
///
/// The reference looks ahead for a `/`, a `?` or the end of the text after
/// `mention`, so a mention followed by a space — the ordinary case in a chat
/// line — slips through it with the real name. This ends the link at any word
/// boundary instead, which covers its three and the space.
fn mention_link() -> Option<Regex> {
    Regex::new(
        r"((x-grid-location-info://[-\w\.]+/app)|(secondlife:///app))/agent/([0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12})/mention\b",
    )
    .ok()
}

/// Replace every mention link to a resident whose name may not be shown by
/// `@` and their anonym (`RlvUtil::filterMentions`). `legacy_of` gives a
/// resident's legacy name when the viewer knows it; one it does not know is
/// hashed by its id, as the reference hashes the id string.
///
/// A link to someone whose name may be shown is left whole, so the transcript
/// keeps it clickable.
pub fn filter_mentions(
    text: &mut String,
    hiding: &RlvInfoHiding,
    own: Uuid,
    legacy_of: impl Fn(Uuid) -> Option<String>,
) {
    if !hiding.names_hidden() {
        return;
    }
    let Some(matcher) = mention_link() else {
        return;
    };
    let replaced = matcher.replace_all(text, |caps: &regex::Captures<'_>| {
        let whole = caps.get(0).map_or("", |whole| whole.as_str());
        let id = caps.get(4).and_then(|id| Uuid::parse_str(id.as_str()).ok());
        match id {
            Some(id) if hiding.can_show_name(id, own) => whole.to_owned(),
            _ => {
                let hashed = id
                    .and_then(&legacy_of)
                    .unwrap_or_else(|| id.unwrap_or_default().to_string());
                format!("@{}", anonym(&hashed))
            }
        }
    });
    if let Cow::Owned(replaced) = replaced {
        *text = replaced;
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use uuid::Uuid;

    use super::{
        ANONYM_NAMES, HIDDEN_PARCEL, HIDDEN_REGION, RlvKnownName, anonym, filter_location,
        filter_mentions, filter_names,
    };
    use crate::parse_chat_line;
    use crate::state::RlvState;

    /// The error every test returns.
    type TestError = Box<dyn std::error::Error>;

    /// The user.
    const OWN: Uuid = Uuid::from_u128(2);
    /// A resident in the region.
    const JO: Uuid = Uuid::from_u128(0x10);
    /// A resident the collar lets through.
    const FRIEND: Uuid = Uuid::from_u128(0x11);

    /// What `@shownames` held by a collar hides, with `FRIEND` excepted.
    fn shownames() -> Result<super::RlvInfoHiding, TestError> {
        let mut state = RlvState::new();
        let line = format!("@shownames=n,shownames:{FRIEND}=n");
        for command in parse_chat_line(&line).ok_or("not an RLV line")? {
            state.apply(Uuid::from_u128(1), &command?);
        }
        Ok(state.info_hiding())
    }

    /// The residents nearby.
    fn nearby() -> Vec<RlvKnownName> {
        vec![
            RlvKnownName::new(JO, "Jo", "jo.smith Resident"),
            RlvKnownName::new(FRIEND, "Pal", "Pal Friendly"),
            RlvKnownName::new(Uuid::from_u128(0x12), "Ann Example", "Ann Example"),
        ]
    }

    #[test]
    fn an_anonym_is_the_reference_hash_of_the_legacy_name() {
        // "Test Resident": the byte sum is 1278, and 1278 % 28 is 18.
        assert_eq!(anonym("Test Resident"), ANONYM_NAMES[18]);
        assert_eq!(anonym(""), ANONYM_NAMES[0]);
        // A byte above 0x7f counts as a negative C char: "é" is c3 a9, which
        // adds -61 - 87 = -148 to "e"'s 101; the total wraps.
        let wrapped = 101_u32.wrapping_sub(148) % 28;
        assert_eq!(
            Some(anonym("eé")),
            ANONYM_NAMES
                .get(usize::try_from(wrapped).unwrap_or(0))
                .copied()
        );
    }

    #[test]
    fn hidden_names_are_replaced_as_whole_words_in_any_case() -> Result<(), TestError> {
        let hiding = shownames()?;
        let mut text = "ann example waved at Pal; Annex was quiet".to_owned();
        filter_names(&mut text, &hiding, OWN, &nearby(), true, false);
        assert_eq!(
            text,
            format!("{} waved at Pal; Annex was quiet", anonym("Ann Example"))
        );
        Ok(())
    }

    #[test]
    fn a_short_name_is_left_alone_and_the_legacy_name_goes_first() -> Result<(), TestError> {
        let hiding = shownames()?;
        let mut text = "Jo and jo.smith Resident".to_owned();
        filter_names(&mut text, &hiding, OWN, &nearby(), true, false);
        assert_eq!(text, format!("Jo and {}", anonym("jo.smith Resident")));
        Ok(())
    }

    #[test]
    fn clearing_removes_every_name_even_the_excepted() -> Result<(), TestError> {
        let hiding = shownames()?;
        let mut text = "Pal Friendly is here".to_owned();
        filter_names(&mut text, &hiding, OWN, &nearby(), true, true);
        assert_eq!(text, " is here");
        Ok(())
    }

    #[test]
    fn nothing_is_filtered_without_shownames() {
        let mut text = "Ann Example".to_owned();
        filter_names(
            &mut text,
            &RlvState::new().info_hiding(),
            OWN,
            &nearby(),
            true,
            false,
        );
        assert_eq!(text, "Ann Example");
    }

    #[test]
    fn regions_and_the_parcel_are_hidden() {
        let mut text =
            "Welcome to Default Region, at the default region's Sandbox Park.".to_owned();
        filter_location(&mut text, ["Default Region", "East"], Some("Sandbox Park"));
        assert_eq!(
            text,
            format!("Welcome to {HIDDEN_REGION}, at the {HIDDEN_REGION}'s {HIDDEN_PARCEL}.")
        );
        let mut untouched = "Eastern".to_owned();
        filter_location(&mut untouched, ["East"], Some(""));
        assert_eq!(untouched, "Eastern");
    }

    #[test]
    fn a_mention_of_a_hidden_resident_becomes_their_anonym() -> Result<(), TestError> {
        let hiding = shownames()?;
        let mut text = format!(
            "hi secondlife:///app/agent/{JO}/mention and secondlife:///app/agent/{FRIEND}/mention"
        );
        filter_mentions(&mut text, &hiding, OWN, |id| {
            (id == JO).then(|| "jo.smith Resident".to_owned())
        });
        assert_eq!(
            text,
            format!(
                "hi @{} and secondlife:///app/agent/{FRIEND}/mention",
                anonym("jo.smith Resident")
            )
        );
        Ok(())
    }
}
