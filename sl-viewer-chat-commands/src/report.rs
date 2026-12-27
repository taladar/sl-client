//! What a command reports, and the words for it — the reference's
//! `FSCommon::report_cmdline_result` lines, one variant per string.

use sl_viewer_ui_core::i18n::{TransArgs, Translator};

use crate::dice::DiceLine;

/// The prefix the reference puts before a die's verdict line.
const VERDICT_PREFIX: &str = "  ^-- ";

/// One line a command reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Report {
    /// `dd`: the draw distance set, in whole metres.
    DrawDistanceSet(String),
    /// `dd` from a gesture.
    DrawDistanceGestureObsolete,
    /// `bw`: the bandwidth set, kbps.
    BandwidthSet(i32),
    /// `/touch`, `/siton`: no such object in view.
    ObjectNotFound(String),
    /// `/touch`: touched.
    Touched(String),
    /// `/siton`: sat.
    SatOn(String),
    /// `/standup`.
    StandingUp,
    /// `/zoffset` alone.
    HoverUsage,
    /// `offertp`: offered, naming the avatar by its SLURL.
    TeleportOffered(String),
    /// `key2name`: the key and its name.
    KeyToName {
        /// The key.
        key: String,
        /// The name.
        name: String,
    },
    /// `calc`: the expression and its value.
    CalcResult {
        /// The expression, upper-cased.
        expression: String,
        /// The value.
        result: String,
    },
    /// `calc`: no value.
    CalcFailed,
    /// `calc`: a `RAND(…)` out of range.
    CalcRandError(String),
    /// No current region.
    NoValidRegion,
    /// `trkpos` alone.
    TrackUsage,
    /// `trkpos <…>` that does not parse.
    TrackParseError,
    /// `trkpos <pos>`.
    TrackLocation {
        /// The region's name.
        region: String,
        /// The position, `<x, y, z>`.
        position: String,
    },
    /// `trkpos <name>`.
    TrackAvatar(String),
    /// `trkpos <name>` matching nobody.
    TrackNotFound(String),
    /// `cpcampos`.
    CameraCopied(String),
    /// `pstcampos`.
    CameraPasted(String),
    /// `pstcampos` that does not parse.
    CameraParseError,
    /// `pstcampos` beyond the draw distance.
    CameraOutsideDrawDistance,
    /// A dice roll's line.
    Dice(DiceLine),
    /// `cao on`, when it was off.
    AoEnabled,
    /// `cao off`, when it was on.
    AoDisabled,
}

impl Report {
    /// The line in the viewer's language. `roll_command` is the dice
    /// command's configured word, which the modifier help quotes.
    pub(crate) fn text(&self, translator: &Translator, roll_command: &str) -> String {
        let one = |key: &str, name: &'static str, value: &str| {
            translator.format(key, &TransArgs::new().text(name, value))
        };
        match self {
            Self::DrawDistanceSet(distance) => {
                one("cmd-line-draw-distance-set", "distance", distance)
            }
            Self::DrawDistanceGestureObsolete => {
                translator.get("cmd-line-draw-distance-gesture-obsolete")
            }
            Self::BandwidthSet(kbps) => translator.format(
                "cmd-line-bandwidth-set",
                &TransArgs::new().int("value", i64::from(*kbps)),
            ),
            Self::ObjectNotFound(key) => one("cmd-line-object-not-found", "key", key),
            Self::Touched(key) => one("cmd-line-touched", "key", key),
            Self::SatOn(key) => one("cmd-line-sat-on", "key", key),
            Self::StandingUp => translator.get("cmd-line-standing-up"),
            Self::HoverUsage => translator.get("cmd-line-zoffset-usage"),
            Self::TeleportOffered(name) => one("cmd-line-teleport-offered", "name", name),
            Self::KeyToName { key, name } => translator.format(
                "cmd-line-key-to-name",
                &TransArgs::new().text("key", key).text("name", name),
            ),
            Self::CalcResult { expression, result } => translator.format(
                "cmd-line-calc-result",
                &TransArgs::new()
                    .text("expression", expression)
                    .text("result", result),
            ),
            Self::CalcFailed => translator.get("cmd-line-calc-failed"),
            Self::CalcRandError(rand) => one("cmd-line-calc-rand-error", "rand", rand),
            Self::NoValidRegion => translator.get("cmd-line-no-valid-region"),
            Self::TrackUsage => translator.get("cmd-line-track-usage"),
            Self::TrackParseError => translator.get("cmd-line-track-parse-error"),
            Self::TrackLocation { region, position } => translator.format(
                "cmd-line-track-location",
                &TransArgs::new()
                    .text("region", region)
                    .text("position", position),
            ),
            Self::TrackAvatar(name) => one("cmd-line-track-avatar", "name", name),
            Self::TrackNotFound(name) => one("cmd-line-track-not-found", "name", name),
            Self::CameraCopied(pose) => one("cmd-line-camera-copied", "position", pose),
            Self::CameraPasted(pose) => one("cmd-line-camera-pasted", "position", pose),
            Self::CameraParseError => translator.get("cmd-line-camera-parse-error"),
            Self::CameraOutsideDrawDistance => {
                translator.get("cmd-line-camera-outside-draw-distance")
            }
            Self::Dice(line) => dice_text(line, translator, roll_command),
            Self::AoEnabled => translator.get("cmd-line-ao-enabled"),
            Self::AoDisabled => translator.get("cmd-line-ao-disabled"),
        }
    }
}

/// A dice roll's line in the viewer's language.
fn dice_text(line: &DiceLine, translator: &Translator, roll_command: &str) -> String {
    let verdict = |key: &str| format!("{VERDICT_PREFIX}{}", translator.get(key));
    match line {
        DiceLine::Die {
            index,
            faces,
            value,
            penetrated,
        } => translator.format(
            if *penetrated {
                "cmd-line-dice-die-penetrated"
            } else {
                "cmd-line-dice-die"
            },
            &TransArgs::new()
                .int("index", i64::from(*index))
                .int("faces", i64::from(*faces))
                .int("value", i64::from(*value)),
        ),
        DiceLine::Success => verdict("cmd-line-dice-success"),
        DiceLine::Exploded => verdict("cmd-line-dice-exploded"),
        DiceLine::Penetrated => verdict("cmd-line-dice-penetrated"),
        DiceLine::Reroll => verdict("cmd-line-dice-reroll"),
        DiceLine::Successes(count) => translator.format(
            "cmd-line-dice-successes",
            &TransArgs::new().int("count", i64::from(*count)),
        ),
        DiceLine::Total {
            dice,
            faces,
            modifier,
            result,
        } => translator.format(
            "cmd-line-dice-total",
            &TransArgs::new()
                .int("dice", i64::from(*dice))
                .int("faces", i64::from(*faces))
                .text("modifier", modifier)
                .int("result", i64::from(*result)),
        ),
        DiceLine::Limits => translator.get("cmd-line-dice-limits"),
        DiceLine::ModifierInvalid => translator.format(
            "cmd-line-dice-modifier-invalid",
            &TransArgs::new().text("command", roll_command),
        ),
        DiceLine::FreezeGuard => translator.get("cmd-line-dice-freeze-guard"),
    }
}
