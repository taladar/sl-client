//! The keys the active gestures are bound to, between the gesture runtime that
//! knows them and the input layer that sees the keyboard.
//!
//! A gesture asset carries a key and a modifier mask of its own
//! (`LLMultiGesture::mKey` / `mMask`), and the reference fires the gesture when
//! that chord is pressed, ahead of the `keys.xml` bindings: a key a gesture
//! takes does not walk the avatar while it does (`LLViewerInput::scanKey` skips
//! a key `LLGestureMgr::triggerGesture` handled).
//!
//! `sl-viewer-gestures` publishes the chords of the active, loaded gestures as
//! [`GestureKeyBindings`]; the input layer in `sl-viewer-world-view` resolves a
//! bound chord as a gesture target instead of its action and writes each press
//! and release of one as a [`GestureKeyInput`], in [`GestureKeyDispatch`], which
//! the runtime reads after.

use std::collections::HashSet;

use bevy::prelude::*;

/// The modifier keys held with a key: the reference's `MASK`, with its bit
/// values (`MASK_CONTROL` 1, `MASK_ALT` 2, `MASK_SHIFT` 4), so a gesture's mask
/// compares as it is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct KeyMask(u32);

impl KeyMask {
    /// No modifier.
    pub const NONE: Self = Self(0);
    /// `MASK_CONTROL`.
    pub const CONTROL: Self = Self(0x1);
    /// `MASK_ALT`.
    pub const ALT: Self = Self(0x2);
    /// `MASK_SHIFT`.
    pub const SHIFT: Self = Self(0x4);
    /// `MASK_NORMALKEYS`: the bits a chord is compared on.
    const NORMAL_KEYS: u32 = 0x7;

    /// The mask from its stored value, kept to the three modifier bits as the
    /// reference compares it.
    #[must_use]
    pub const fn from_bits(bits: u32) -> Self {
        Self(bits & Self::NORMAL_KEYS)
    }

    /// The stored value.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Whether every modifier of `other` is held.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// The modifiers held on `keyboard` (either side of each).
    #[must_use]
    pub fn held(keyboard: &ButtonInput<KeyCode>) -> Self {
        let mut bits = 0;
        if keyboard.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]) {
            bits |= Self::CONTROL.0;
        }
        if keyboard.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]) {
            bits |= Self::ALT.0;
        }
        if keyboard.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]) {
            bits |= Self::SHIFT.0;
        }
        Self(bits)
    }
}

/// A key pressed with exactly these modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyChord {
    /// The physical key.
    pub key: KeyCode,
    /// The modifiers held with it.
    pub mask: KeyMask,
}

/// The chords the active, loaded gestures are bound to, written by the
/// gesture runtime (empty while gestures are switched off, when the reference's
/// `triggerGesture` lets every key through).
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct GestureKeyBindings {
    /// The bound chords.
    chords: HashSet<KeyChord>,
}

impl GestureKeyBindings {
    /// The bindings of `chords`.
    #[must_use]
    pub fn new(chords: impl IntoIterator<Item = KeyChord>) -> Self {
        Self {
            chords: chords.into_iter().collect(),
        }
    }

    /// Whether a gesture is bound to `chord`.
    #[must_use]
    pub fn binds(&self, chord: KeyChord) -> bool {
        self.chords.contains(&chord)
    }

    /// Whether no gesture is bound to a key.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.chords.is_empty()
    }
}

/// A gesture's chord pressed or let go (the reference's `triggerGesture` /
/// `triggerGestureRelease`).
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct GestureKeyInput {
    /// The chord. A release carries the chord its press did, so letting go of
    /// a modifier first still ends the gesture's wait for the key.
    pub chord: KeyChord,
    /// Pressed, or let go.
    pub pressed: bool,
}

/// The set the input layer writes [`GestureKeyInput`] in; the gesture runtime
/// runs after it, so a press plays in the frame it happened.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GestureKeyDispatch;
