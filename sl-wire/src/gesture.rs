//! The gesture asset body (`AssetType::Gesture`): what a gesture is bound to,
//! the chat word that fires it, and the steps it plays.
//!
//! The format is `LLMultiGesture::serialize` /
//! `deserialize` (`indra/llcharacter/llmultigesture.cpp`) written through
//! `LLDataPackerAsciiBuffer` without field names: one value a line, in this
//! order —
//!
//! ```text
//! 2                                     version (GESTURE_VERSION)
//! 255                                   key the gesture is bound to (KEY_NONE)
//! 0                                     modifier mask
//! /hey                                  trigger word
//! Hey!                                  replacement text
//! 2                                     step count
//! 0                                     step type: animation
//! Wave                                  animation name
//! 9b29cd61-c45b-5689-ded2-91756b8d76a9  animation asset id
//! 0                                     flags (1: stop rather than start)
//! 1                                     step type: sound
//! hey_male.wav                          sound name
//! 3a3fa800-81a0-6b88-d671-6faf0b457a72  sound asset id
//! 0                                     flags
//! ```
//!
//! A chat step is its text and flags, a wait step its seconds (`%f`, six
//! decimals) and flags. The body ends in a NUL: every Linden library gesture
//! does, and so does the default gesture Second Life gives a new item. The
//! reader stops at the first NUL and also takes a body without one.
//!
//! Two details of the reference reader are kept: an animation name loses one
//! trailing carriage return ("an earlier version of the gesture code added
//! `\r` to the end of the animation names"; Second Life's own default gesture
//! still carries one), and a line is at most 511 bytes, so the writer refuses
//! a longer text rather than write a body the reference reads out of step.

use uuid::Uuid;

use crate::error::WireError;

/// The only gesture version the reference reads or writes (`GESTURE_VERSION`).
const GESTURE_VERSION: i32 = 2;

/// The longest line the reference reads (`%511[^\n]` into a 512-byte buffer).
const MAX_LINE_BYTES: usize = 511;

/// `STEP_ANIMATION`.
const STEP_ANIMATION: i32 = 0;
/// `STEP_SOUND`.
const STEP_SOUND: i32 = 1;
/// `STEP_CHAT`.
const STEP_CHAT: i32 = 2;
/// `STEP_WAIT`.
const STEP_WAIT: i32 = 3;

/// The key a gesture is bound to: the reference's `KEY`, a keyboard code
/// (`indra_constants.h`: `KEY_F2` is `0xA2`, and so on).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GestureKey(pub u8);

impl GestureKey {
    /// `KEY_NONE`: the gesture is not bound to a key, only to its trigger.
    pub const NONE: Self = Self(0xFF);
}

/// The flags of an animation step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AnimationStepFlags {
    /// The raw flags, unknown bits included, so a body re-encodes as it came.
    bits: u32,
}

impl AnimationStepFlags {
    /// No flag: the step starts the animation.
    pub const START: Self = Self { bits: 0 };
    /// `ANIM_FLAG_STOP`: the step stops the animation instead of starting it.
    pub const STOP: Self = Self { bits: 0x01 };

    /// The flags from their raw value, unknown bits kept.
    #[must_use]
    pub const fn from_bits(bits: u32) -> Self {
        Self { bits }
    }

    /// The raw value.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.bits
    }

    /// Whether every bit of `other` is set.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.bits & other.bits == other.bits
    }
}

/// The flags of a wait step: what the gesture waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WaitStepFlags {
    /// The raw flags, unknown bits included, so a body re-encodes as it came.
    bits: u32,
}

impl WaitStepFlags {
    /// `WAIT_FLAG_TIME`: the step's seconds.
    pub const TIME: Self = Self { bits: 0x01 };
    /// `WAIT_FLAG_ALL_ANIM`: until the animations the gesture started end.
    pub const ALL_ANIMATIONS: Self = Self { bits: 0x02 };
    /// `WAIT_FLAG_KEY_RELEASE`: until the key the gesture is bound to is let go.
    pub const KEY_RELEASE: Self = Self { bits: 0x04 };

    /// The flags from their raw value, unknown bits kept.
    #[must_use]
    pub const fn from_bits(bits: u32) -> Self {
        Self { bits }
    }

    /// The raw value.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.bits
    }

    /// Whether every bit of `other` is set.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.bits & other.bits == other.bits
    }
}

/// One step of a gesture, played in order.
#[derive(Debug, Clone, PartialEq)]
pub enum GestureStep {
    /// Start or stop an animation (`LLGestureStepAnimation`).
    Animation {
        /// The animation's name, a label only: the asset id is what plays.
        name: String,
        /// The animation asset.
        asset_id: Uuid,
        /// Whether the step starts or stops it.
        flags: AnimationStepFlags,
    },
    /// Play a sound (`LLGestureStepSound`).
    Sound {
        /// The sound's name, a label only.
        name: String,
        /// The sound asset.
        asset_id: Uuid,
        /// No flag is defined; kept so a body re-encodes as it came.
        flags: u32,
    },
    /// Say a line in local chat (`LLGestureStepChat`).
    Chat {
        /// The line.
        text: String,
        /// No flag is defined; kept so a body re-encodes as it came.
        flags: u32,
    },
    /// Wait before the next step (`LLGestureStepWait`).
    Wait {
        /// How long, when the flags hold [`WaitStepFlags::TIME`]. Written with
        /// six decimals, as the reference's `%f` does, so finer values do not
        /// survive a save.
        seconds: f32,
        /// What the step waits for.
        flags: WaitStepFlags,
    },
}

/// A decoded gesture asset (`LLMultiGesture`).
#[derive(Debug, Clone, PartialEq)]
pub struct GestureAsset {
    /// The key the gesture is bound to, or [`GestureKey::NONE`].
    pub key: GestureKey,
    /// The modifier mask held with the key (`MASK`: 1 control, 2 alt,
    /// 4 shift).
    pub mask: u32,
    /// The chat word that fires the gesture; empty for none.
    pub trigger: String,
    /// What the trigger word is replaced with in the chat line that fired it;
    /// empty to drop the word.
    pub replacement: String,
    /// The steps, in the order they play.
    pub steps: Vec<GestureStep>,
}

/// The lines of a gesture body, read one field at a time.
struct Lines<'body> {
    /// The lines not read yet.
    lines: core::str::Split<'body, char>,
}

impl<'body> Lines<'body> {
    /// The next line, named `field` in the error when the body has ended.
    fn text(&mut self, field: &'static str) -> Result<&'body str, WireError> {
        self.lines
            .next()
            .ok_or_else(|| WireError::TruncatedGesture {
                field: field.into(),
            })
    }

    /// The next line as a number. Surrounding white space is ignored, as the
    /// reference's `sscanf` ignores it (a stray `\r` included).
    fn number<T: core::str::FromStr>(&mut self, field: &'static str) -> Result<T, WireError> {
        let line = self.text(field)?;
        line.trim()
            .parse()
            .map_err(|_error| WireError::InvalidScalar {
                field: field.into(),
                value: line.to_owned(),
            })
    }

    /// The next line as an asset id.
    fn uuid(&mut self, field: &'static str) -> Result<Uuid, WireError> {
        let line = self.text(field)?;
        line.trim()
            .parse()
            .map_err(|_error| WireError::InvalidUuid {
                field: field.into(),
                value: line.to_owned(),
            })
    }

    /// The next step, its type line included.
    fn step(&mut self) -> Result<GestureStep, WireError> {
        let step_type: i32 = self.number("step type")?;
        Ok(match step_type {
            STEP_ANIMATION => {
                let name = self.text("animation name")?;
                GestureStep::Animation {
                    name: name.strip_suffix('\r').unwrap_or(name).to_owned(),
                    asset_id: self.uuid("animation asset id")?,
                    flags: AnimationStepFlags::from_bits(self.number("animation flags")?),
                }
            }
            STEP_SOUND => GestureStep::Sound {
                name: self.text("sound name")?.to_owned(),
                asset_id: self.uuid("sound asset id")?,
                flags: self.number("sound flags")?,
            },
            STEP_CHAT => GestureStep::Chat {
                text: self.text("chat text")?.to_owned(),
                flags: self.number("chat flags")?,
            },
            STEP_WAIT => GestureStep::Wait {
                seconds: self.number("wait seconds")?,
                flags: WaitStepFlags::from_bits(self.number("wait flags")?),
            },
            other => return Err(WireError::UnknownGestureStep { step_type: other }),
        })
    }
}

/// Appends `value` and the line break after it.
fn push_line(out: &mut String, value: impl core::fmt::Display) {
    out.push_str(&value.to_string());
    out.push('\n');
}

/// Appends a text field as one line, or refuses one the reference would not
/// read back as that field.
fn push_text(out: &mut String, field: &'static str, text: &str) -> Result<(), WireError> {
    if text.contains(['\n', '\0']) || text.len() > MAX_LINE_BYTES {
        return Err(WireError::UnencodableGestureText {
            field: field.into(),
            value: text.to_owned(),
        });
    }
    push_line(out, text);
    Ok(())
}

impl GestureAsset {
    /// Decodes a gesture asset body.
    ///
    /// Reads up to the first NUL, or the whole body when it has none; what
    /// follows the last step is ignored, as the reference ignores it.
    ///
    /// # Errors
    ///
    /// [`WireError::UnsupportedGestureVersion`] for a version other than 2,
    /// [`WireError::TruncatedGesture`] naming the first missing line,
    /// [`WireError::InvalidScalar`] / [`WireError::InvalidUuid`] for a line
    /// that does not read as its field (the body as a whole when it is not
    /// UTF-8), [`WireError::ValueOutOfRange`] for a negative step count, and
    /// [`WireError::UnknownGestureStep`] for a step type the reference does
    /// not know.
    pub fn from_bytes(body: &[u8]) -> Result<Self, WireError> {
        let body = body.split(|&byte| byte == 0).next().unwrap_or_default();
        let text = core::str::from_utf8(body).map_err(|_error| WireError::InvalidScalar {
            field: "gesture body".into(),
            value: String::from_utf8_lossy(body).into_owned(),
        })?;
        // The last field is always a number, so the final line break ends a
        // line rather than starting an empty one.
        let text = text.strip_suffix('\n').unwrap_or(text);
        let mut lines = Lines {
            lines: text.split('\n'),
        };
        let version: i32 = lines.number("version")?;
        if version != GESTURE_VERSION {
            return Err(WireError::UnsupportedGestureVersion { version });
        }
        let key = GestureKey(lines.number("key")?);
        let mask = lines.number("mask")?;
        let trigger = lines.text("trigger")?.to_owned();
        let replacement = lines.text("replacement")?.to_owned();
        let count: i32 = lines.number("step count")?;
        let count = usize::try_from(count).map_err(|_error| WireError::ValueOutOfRange {
            field: "step count".into(),
            value: i64::from(count),
        })?;
        let steps = core::iter::repeat_with(|| lines.step())
            .take(count)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            key,
            mask,
            trigger,
            replacement,
            steps,
        })
    }

    /// Encodes the gesture as the reference writes it, ending in the NUL the
    /// library's gestures and Second Life's default gesture end in.
    ///
    /// # Errors
    ///
    /// [`WireError::UnencodableGestureText`] for a text that cannot be one
    /// line (a line break or NUL in it, or longer than 511 bytes), and
    /// [`WireError::InvalidScalar`] for a wait that is not a finite number.
    pub fn to_bytes(&self) -> Result<Vec<u8>, WireError> {
        let mut out = String::new();
        push_line(&mut out, GESTURE_VERSION);
        push_line(&mut out, self.key.0);
        push_line(&mut out, self.mask);
        push_text(&mut out, "trigger", &self.trigger)?;
        push_text(&mut out, "replacement", &self.replacement)?;
        push_line(&mut out, self.steps.len());
        for step in &self.steps {
            match step {
                GestureStep::Animation {
                    name,
                    asset_id,
                    flags,
                } => {
                    push_line(&mut out, STEP_ANIMATION);
                    push_text(&mut out, "animation name", name)?;
                    push_line(&mut out, asset_id);
                    push_line(&mut out, flags.bits());
                }
                GestureStep::Sound {
                    name,
                    asset_id,
                    flags,
                } => {
                    push_line(&mut out, STEP_SOUND);
                    push_text(&mut out, "sound name", name)?;
                    push_line(&mut out, asset_id);
                    push_line(&mut out, flags);
                }
                GestureStep::Chat { text, flags } => {
                    push_line(&mut out, STEP_CHAT);
                    push_text(&mut out, "chat text", text)?;
                    push_line(&mut out, flags);
                }
                GestureStep::Wait { seconds, flags } => {
                    if !seconds.is_finite() {
                        return Err(WireError::InvalidScalar {
                            field: "wait seconds".into(),
                            value: seconds.to_string(),
                        });
                    }
                    push_line(&mut out, STEP_WAIT);
                    push_line(&mut out, format_args!("{seconds:.6}"));
                    push_line(&mut out, flags.bits());
                }
            }
        }
        let mut bytes = out.into_bytes();
        bytes.push(0);
        Ok(bytes)
    }
}

#[cfg(test)]
mod test {
    use pretty_assertions::assert_eq;

    use super::*;

    /// Second Life's default gesture for a new item, as aditi served it: a
    /// wave whose name still carries the old `\r`, then a sound.
    const SECOND_LIFE_DEFAULT: &[u8] = b"2\n255\n0\n/hey\nHey!\n2\n0\nWave\r\n\
9b29cd61-c45b-5689-ded2-91756b8d76a9\n0\n1\nhey_male.wav\n\
3a3fa800-81a0-6b88-d671-6faf0b457a72\n0\n\0";

    /// One step of every type, with flags set where any are defined.
    fn every_step() -> GestureAsset {
        GestureAsset {
            key: GestureKey(0xA2),
            mask: 0x05,
            trigger: "/every".to_owned(),
            replacement: "every step".to_owned(),
            steps: vec![
                GestureStep::Animation {
                    name: "twist".to_owned(),
                    asset_id: Uuid::from_u128(0x1234),
                    flags: AnimationStepFlags::START,
                },
                GestureStep::Wait {
                    seconds: 1.5,
                    flags: WaitStepFlags::TIME,
                },
                GestureStep::Animation {
                    name: "twist".to_owned(),
                    asset_id: Uuid::from_u128(0x1234),
                    flags: AnimationStepFlags::STOP,
                },
                GestureStep::Sound {
                    name: "chime".to_owned(),
                    asset_id: Uuid::from_u128(0x5678),
                    flags: 0,
                },
                GestureStep::Wait {
                    seconds: 0.0,
                    flags: WaitStepFlags::ALL_ANIMATIONS,
                },
                GestureStep::Chat {
                    text: "said by the gesture".to_owned(),
                    flags: 0,
                },
            ],
        }
    }

    #[test]
    fn the_second_life_default_gesture_decodes() -> Result<(), Box<dyn core::error::Error>> {
        let gesture = GestureAsset::from_bytes(SECOND_LIFE_DEFAULT)?;
        assert_eq!(
            gesture,
            GestureAsset {
                key: GestureKey::NONE,
                mask: 0,
                trigger: "/hey".to_owned(),
                replacement: "Hey!".to_owned(),
                steps: vec![
                    GestureStep::Animation {
                        name: "Wave".to_owned(),
                        asset_id: "9b29cd61-c45b-5689-ded2-91756b8d76a9".parse()?,
                        flags: AnimationStepFlags::START,
                    },
                    GestureStep::Sound {
                        name: "hey_male.wav".to_owned(),
                        asset_id: "3a3fa800-81a0-6b88-d671-6faf0b457a72".parse()?,
                        flags: 0,
                    },
                ],
            }
        );
        Ok(())
    }

    /// The reference drops the `\r` when it reads the name, so a save writes
    /// the name without it; every other byte comes back as it was.
    #[test]
    fn re_encoding_drops_only_the_carriage_return() -> Result<(), WireError> {
        let bytes = GestureAsset::from_bytes(SECOND_LIFE_DEFAULT)?.to_bytes()?;
        let without_return: Vec<u8> = SECOND_LIFE_DEFAULT
            .iter()
            .copied()
            .filter(|&byte| byte != b'\r')
            .collect();
        assert_eq!(bytes, without_return);
        Ok(())
    }

    #[test]
    fn every_step_type_round_trips() -> Result<(), WireError> {
        let gesture = every_step();
        let bytes = gesture.to_bytes()?;
        assert_eq!(
            String::from_utf8_lossy(&bytes),
            "2\n162\n5\n/every\nevery step\n6\n\
             0\ntwist\n00000000-0000-0000-0000-000000001234\n0\n\
             3\n1.500000\n1\n\
             0\ntwist\n00000000-0000-0000-0000-000000001234\n1\n\
             1\nchime\n00000000-0000-0000-0000-000000005678\n0\n\
             3\n0.000000\n2\n\
             2\nsaid by the gesture\n0\n\0"
        );
        assert_eq!(GestureAsset::from_bytes(&bytes)?, gesture);
        Ok(())
    }

    /// A body without the NUL reads the same, and an empty trigger and
    /// replacement are lines of their own.
    #[test]
    fn a_body_without_its_nul_decodes() -> Result<(), WireError> {
        let gesture = GestureAsset::from_bytes(b"2\n0\n0\n\n\n0\n")?;
        assert_eq!(
            gesture,
            GestureAsset {
                key: GestureKey(0),
                mask: 0,
                trigger: String::new(),
                replacement: String::new(),
                steps: Vec::new(),
            }
        );
        Ok(())
    }

    #[test]
    fn malformed_bodies_are_refused() -> Result<(), String> {
        let cases: [(&[u8], WireError); 6] = [
            (
                b"1\n0\n0\n\n\n0\n",
                WireError::UnsupportedGestureVersion { version: 1 },
            ),
            (
                b"2\n0\n0\n\n\n1\n4\n",
                WireError::UnknownGestureStep { step_type: 4 },
            ),
            (
                b"2\n0\n0\n/t\n",
                WireError::TruncatedGesture {
                    field: "replacement".into(),
                },
            ),
            (
                b"2\n0\n0\n\n\n2\n2\nhi\n0\n",
                WireError::TruncatedGesture {
                    field: "step type".into(),
                },
            ),
            (
                b"2\n0\n0\n\n\n-1\n",
                WireError::ValueOutOfRange {
                    field: "step count".into(),
                    value: -1,
                },
            ),
            (
                b"2\n0\n0\n\n\n1\n0\nwave\nnot-an-id\n0\n",
                WireError::InvalidUuid {
                    field: "animation asset id".into(),
                    value: "not-an-id".to_owned(),
                },
            ),
        ];
        for (body, expected) in cases {
            match GestureAsset::from_bytes(body) {
                Err(error) if error == expected => {}
                other => {
                    return Err(format!(
                        "{:?} read as {other:?}, wanted {expected:?}",
                        String::from_utf8_lossy(body)
                    ));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn unwritable_gestures_are_refused() -> Result<(), String> {
        let mut broken_line = every_step();
        broken_line.steps.push(GestureStep::Chat {
            text: "two\nlines".to_owned(),
            flags: 0,
        });
        let mut long_trigger = every_step();
        long_trigger.trigger = "x".repeat(MAX_LINE_BYTES.saturating_add(1));
        let mut endless_wait = every_step();
        endless_wait.steps.push(GestureStep::Wait {
            seconds: f32::INFINITY,
            flags: WaitStepFlags::TIME,
        });
        for (gesture, field) in [
            (broken_line, "chat text"),
            (long_trigger, "trigger"),
            (endless_wait, "wait seconds"),
        ] {
            match gesture.to_bytes() {
                Err(
                    WireError::UnencodableGestureText { field: refused, .. }
                    | WireError::InvalidScalar { field: refused, .. },
                ) if refused == field => {}
                other => return Err(format!("{field}: wrote {other:?}")),
            }
        }
        Ok(())
    }

    #[test]
    fn flags_name_their_bits() {
        assert!(AnimationStepFlags::from_bits(0x03).contains(AnimationStepFlags::STOP));
        assert!(!AnimationStepFlags::START.contains(AnimationStepFlags::STOP));
        let flags = WaitStepFlags::from_bits(0x05);
        assert!(flags.contains(WaitStepFlags::TIME));
        assert!(flags.contains(WaitStepFlags::KEY_RELEASE));
        assert!(!flags.contains(WaitStepFlags::ALL_ANIMATIONS));
        assert_eq!(flags.bits(), 0x05);
    }
}
