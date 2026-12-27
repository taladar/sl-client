//! A gesture's key: the reference's `KEY` code its asset stores, and the
//! physical keys that press it.
//!
//! A gesture asset names its key the way the reference's keyboard layer
//! translates one (`LLKeyboard::mTranslateKeyMap`): a letter as its upper-case
//! ASCII code, a digit or a punctuation key as its character, and the other
//! keys as the `KEY_*` codes of `indra_constants.h` from `KEY_SPECIAL` up. The
//! table here is the Windows translation (`llkeyboardwin32.cpp`), the one most
//! gestures were saved under: the key left of `=` is `-`, `/` is
//! `KEY_DIVIDE`, and the keypad's digits are the digits.
//!
//! Keys are physical here, as everywhere in the viewer's input layer, so a
//! letter is the key in that place on a US layout; following the user's layout
//! is `viewer-input-keyboard-layout-bindings`.

use bevy::prelude::KeyCode;
use sl_client_bevy::GestureKey;
use sl_viewer_world_api::{KeyChord, KeyMask};

/// The physical keys and the reference's code for each.
const KEYS: &[(KeyCode, u8)] = &[
    (KeyCode::KeyA, b'A'),
    (KeyCode::KeyB, b'B'),
    (KeyCode::KeyC, b'C'),
    (KeyCode::KeyD, b'D'),
    (KeyCode::KeyE, b'E'),
    (KeyCode::KeyF, b'F'),
    (KeyCode::KeyG, b'G'),
    (KeyCode::KeyH, b'H'),
    (KeyCode::KeyI, b'I'),
    (KeyCode::KeyJ, b'J'),
    (KeyCode::KeyK, b'K'),
    (KeyCode::KeyL, b'L'),
    (KeyCode::KeyM, b'M'),
    (KeyCode::KeyN, b'N'),
    (KeyCode::KeyO, b'O'),
    (KeyCode::KeyP, b'P'),
    (KeyCode::KeyQ, b'Q'),
    (KeyCode::KeyR, b'R'),
    (KeyCode::KeyS, b'S'),
    (KeyCode::KeyT, b'T'),
    (KeyCode::KeyU, b'U'),
    (KeyCode::KeyV, b'V'),
    (KeyCode::KeyW, b'W'),
    (KeyCode::KeyX, b'X'),
    (KeyCode::KeyY, b'Y'),
    (KeyCode::KeyZ, b'Z'),
    (KeyCode::Digit0, b'0'),
    (KeyCode::Digit1, b'1'),
    (KeyCode::Digit2, b'2'),
    (KeyCode::Digit3, b'3'),
    (KeyCode::Digit4, b'4'),
    (KeyCode::Digit5, b'5'),
    (KeyCode::Digit6, b'6'),
    (KeyCode::Digit7, b'7'),
    (KeyCode::Digit8, b'8'),
    (KeyCode::Digit9, b'9'),
    (KeyCode::Numpad0, b'0'),
    (KeyCode::Numpad1, b'1'),
    (KeyCode::Numpad2, b'2'),
    (KeyCode::Numpad3, b'3'),
    (KeyCode::Numpad4, b'4'),
    (KeyCode::Numpad5, b'5'),
    (KeyCode::Numpad6, b'6'),
    (KeyCode::Numpad7, b'7'),
    (KeyCode::Numpad8, b'8'),
    (KeyCode::Numpad9, b'9'),
    (KeyCode::Space, b' '),
    (KeyCode::Semicolon, b';'),
    (KeyCode::Equal, b'='),
    (KeyCode::Comma, b','),
    (KeyCode::Minus, b'-'),
    (KeyCode::Period, b'.'),
    (KeyCode::Backquote, b'`'),
    (KeyCode::BracketLeft, b'['),
    (KeyCode::Backslash, b'\\'),
    (KeyCode::BracketRight, b']'),
    (KeyCode::Quote, b'\''),
    // `KEY_RETURN` .. `KEY_DELETE`.
    (KeyCode::Enter, 0x81),
    (KeyCode::NumpadEnter, 0x81),
    (KeyCode::ArrowLeft, 0x82),
    (KeyCode::ArrowRight, 0x83),
    (KeyCode::ArrowUp, 0x84),
    (KeyCode::ArrowDown, 0x85),
    (KeyCode::Escape, 0x86),
    (KeyCode::Backspace, 0x87),
    (KeyCode::Delete, 0x88),
    // `KEY_HOME` .. `KEY_PAGE_DOWN`.
    (KeyCode::Home, 0x8C),
    (KeyCode::End, 0x8D),
    (KeyCode::PageUp, 0x8E),
    (KeyCode::PageDown, 0x8F),
    // `KEY_INSERT` .. `KEY_CONTEXT_MENU`.
    (KeyCode::Insert, 0x92),
    (KeyCode::CapsLock, 0x93),
    (KeyCode::Tab, 0x94),
    (KeyCode::NumpadAdd, 0x95),
    (KeyCode::NumpadSubtract, 0x96),
    (KeyCode::NumpadMultiply, 0x97),
    (KeyCode::NumpadDivide, 0x98),
    (KeyCode::Slash, 0x98),
    (KeyCode::ContextMenu, 0x99),
    // `KEY_F1` .. `KEY_F12`.
    (KeyCode::F1, 0xA1),
    (KeyCode::F2, 0xA2),
    (KeyCode::F3, 0xA3),
    (KeyCode::F4, 0xA4),
    (KeyCode::F5, 0xA5),
    (KeyCode::F6, 0xA6),
    (KeyCode::F7, 0xA7),
    (KeyCode::F8, 0xA8),
    (KeyCode::F9, 0xA9),
    (KeyCode::F10, 0xAA),
    (KeyCode::F11, 0xAB),
    (KeyCode::F12, 0xAC),
];

/// The reference's code for the physical `key`, or `None` for a key no
/// gesture can name (a modifier, a key the reference does not translate).
#[must_use]
pub fn gesture_key(key: KeyCode) -> Option<GestureKey> {
    KEYS.iter()
        .find(|(code, _gesture)| *code == key)
        .map(|&(_code, gesture)| GestureKey(gesture))
}

/// The chords that press a gesture bound to `key` with `mask`: one per
/// physical key the reference's code stands for, none for
/// [`GestureKey::NONE`] or a code no key translates to.
pub fn chords(key: GestureKey, mask: u32) -> impl Iterator<Item = KeyChord> {
    let mask = KeyMask::from_bits(mask);
    KEYS.iter()
        .filter(move |&&(_code, gesture)| gesture == key.0)
        .map(move |&(code, _gesture)| KeyChord { key: code, mask })
}

/// The reference's names for the keys that are not a printable character
/// (`LLKeyboard`'s `addKeyName` table).
const KEY_NAMES: &[(u8, &str)] = &[
    (b' ', "Space"),
    (0x81, "Enter"),
    (0x82, "Left"),
    (0x83, "Right"),
    (0x84, "Up"),
    (0x85, "Down"),
    (0x86, "Esc"),
    (0x87, "Backsp"),
    (0x88, "Del"),
    (0x8C, "Home"),
    (0x8D, "End"),
    (0x8E, "PgUp"),
    (0x8F, "PgDn"),
    (0x94, "Tab"),
    (0x95, "Add"),
    (0x96, "Subtract"),
    (0x97, "Multiply"),
    (0x98, "Divide"),
    (0xA1, "F1"),
    (0xA2, "F2"),
    (0xA3, "F3"),
    (0xA4, "F4"),
    (0xA5, "F5"),
    (0xA6, "F6"),
    (0xA7, "F7"),
    (0xA8, "F8"),
    (0xA9, "F9"),
    (0xAA, "F10"),
    (0xAB, "F11"),
    (0xAC, "F12"),
];

/// The key's name as the reference spells it (`LLKeyboard::stringFromKey`):
/// a named key's name, otherwise its character; empty for
/// [`GestureKey::NONE`].
#[must_use]
pub fn key_label(key: GestureKey) -> String {
    if key == GestureKey::NONE {
        return String::new();
    }
    KEY_NAMES
        .iter()
        .find(|(code, _name)| *code == key.0)
        .map_or_else(
            || char::from(key.0).to_string(),
            |(_code, name)| (*name).to_owned(),
        )
}

/// The key with its modifiers as the reference writes an accelerator
/// (`LLKeyboard::stringFromAccelerator`): `Ctrl+`, `Alt+` and `Shift+` in
/// that order, then the key; empty for [`GestureKey::NONE`].
#[must_use]
pub fn chord_label(key: GestureKey, mask: u32) -> String {
    if key == GestureKey::NONE {
        return String::new();
    }
    let mask = KeyMask::from_bits(mask);
    let mut label = String::new();
    for (modifier, name) in [
        (KeyMask::CONTROL, "Ctrl+"),
        (KeyMask::ALT, "Alt+"),
        (KeyMask::SHIFT, "Shift+"),
    ] {
        if mask.contains(modifier) {
            label.push_str(name);
        }
    }
    label.push_str(&key_label(key));
    label
}

/// The keys a gesture can be bound to in the editor, each once, in code
/// order: the codes a physical key here presses (the reference's list also
/// offers the lower-case letters, which no key ever sends).
#[must_use]
pub fn bindable_keys() -> Vec<GestureKey> {
    let mut codes: Vec<u8> = KEYS.iter().map(|&(_key, code)| code).collect();
    codes.sort_unstable();
    codes.dedup();
    codes.into_iter().map(GestureKey).collect()
}

#[cfg(test)]
mod tests {
    use super::{KEYS, bindable_keys, chord_label, chords, gesture_key, key_label};
    use bevy::prelude::KeyCode;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::GestureKey;
    use sl_viewer_world_api::{KeyChord, KeyMask};

    /// The function keys are the reference's `KEY_F1` on, a letter its
    /// upper-case character.
    #[test]
    fn keys_are_the_reference_codes() {
        assert_eq!(gesture_key(KeyCode::F2), Some(GestureKey(0xA2)));
        assert_eq!(gesture_key(KeyCode::F12), Some(GestureKey(0xAC)));
        assert_eq!(gesture_key(KeyCode::KeyQ), Some(GestureKey(b'Q')));
        assert_eq!(gesture_key(KeyCode::ShiftLeft), None);
    }

    /// Every physical key in the table has one code, and every code a key
    /// stands for leads back to it.
    #[test]
    fn the_table_round_trips() {
        for &(code, gesture) in KEYS {
            assert_eq!(
                KEYS.iter().filter(|(other, _)| *other == code).count(),
                1,
                "{code:?} is in the table once"
            );
            assert!(
                chords(GestureKey(gesture), 0).any(|chord| chord.key == code),
                "{gesture:#x} leads back to {code:?}"
            );
        }
    }

    /// Keys are named as the reference names them, with the modifiers in its
    /// order.
    #[test]
    fn keys_are_labelled_as_the_reference_labels_them() {
        assert_eq!(key_label(GestureKey(0xA2)), "F2");
        assert_eq!(key_label(GestureKey(b'Q')), "Q");
        assert_eq!(key_label(GestureKey(b' ')), "Space");
        assert_eq!(key_label(GestureKey::NONE), "");
        assert_eq!(
            chord_label(
                GestureKey(0xA2),
                KeyMask::SHIFT.bits() | KeyMask::CONTROL.bits()
            ),
            "Ctrl+Shift+F2"
        );
        assert_eq!(chord_label(GestureKey(b'1'), 0), "1");
        assert_eq!(chord_label(GestureKey::NONE, KeyMask::SHIFT.bits()), "");
    }

    /// The editor offers every code once, in code order.
    #[test]
    fn bindable_keys_are_unique() {
        let keys = bindable_keys();
        assert!(
            keys.iter()
                .zip(keys.iter().skip(1))
                .all(|(first, second)| first.0 < second.0)
        );
        assert!(keys.contains(&GestureKey(0xA2)));
        assert!(!keys.contains(&GestureKey::NONE));
    }

    /// A code two keys translate to is pressed by either, with the gesture's
    /// modifiers; an unbound gesture has no chord.
    #[test]
    fn a_gesture_key_has_a_chord_per_physical_key() {
        let shift = KeyMask::SHIFT.bits();
        assert_eq!(
            chords(GestureKey(b'1'), shift).collect::<Vec<_>>(),
            vec![
                KeyChord {
                    key: KeyCode::Digit1,
                    mask: KeyMask::SHIFT
                },
                KeyChord {
                    key: KeyCode::Numpad1,
                    mask: KeyMask::SHIFT
                },
            ]
        );
        assert_eq!(chords(GestureKey::NONE, 0).count(), 0);
    }
}
