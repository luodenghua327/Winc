//! OHOS keycode mapping (P1 fork addition).
//!
//! Maps `OH_NativeXComponent_KeyCode` values (see the SDK header
//! `ace/xcomponent/native_xcomponent_key_event.h`) to winit's key model, following the
//! Android backend's `keycodes.rs` conventions. Character mapping is US QWERTY; OHOS
//! reports no layout information through this interface.

use crate::keyboard::{
    Key, KeyCode, KeyLocation, NamedKey, NativeKey, NativeKeyCode, PhysicalKey,
};
use smol_str::SmolStr;

/// One OHOS keycode mapped to winit's key model.
pub struct MappedKey {
    /// The physical key.
    pub code: PhysicalKey,
    /// Keyboard location of the physical key.
    pub location: KeyLocation,
    /// Logical key without modifiers (unshifted; letters lowercase).
    pub base: Key,
    /// Logical key with Shift applied (letters uppercase; CapsLock is applied by the caller).
    pub shifted: Key,
}

/// The fallback for unmapped keys.
fn unidentified() -> Key {
    Key::Unidentified(NativeKey::Unidentified)
}

fn char_key(code: KeyCode, base: &str, shifted: &str) -> MappedKey {
    MappedKey {
        code: PhysicalKey::Code(code),
        location: KeyLocation::Standard,
        base: Key::Character(SmolStr::new(base)),
        shifted: Key::Character(SmolStr::new(shifted)),
    }
}

fn char_key_numpad(code: KeyCode, base: &str) -> MappedKey {
    MappedKey {
        code: PhysicalKey::Code(code),
        location: KeyLocation::Numpad,
        base: Key::Character(SmolStr::new(base)),
        shifted: Key::Character(SmolStr::new(base)),
    }
}

fn named_key(code: KeyCode, named: NamedKey) -> MappedKey {
    MappedKey {
        code: PhysicalKey::Code(code),
        location: KeyLocation::Standard,
        base: Key::Named(named),
        shifted: Key::Named(named),
    }
}

fn named_key_loc(code: KeyCode, named: NamedKey, location: KeyLocation) -> MappedKey {
    MappedKey {
        code: PhysicalKey::Code(code),
        location,
        base: Key::Named(named),
        shifted: Key::Named(named),
    }
}

/// Physical-key-only mapping for keys winit has no [`NamedKey`] for (JIS extra keys).
fn phys_only(code: KeyCode) -> MappedKey {
    MappedKey {
        code: PhysicalKey::Code(code),
        location: KeyLocation::Standard,
        base: unidentified(),
        shifted: unidentified(),
    }
}

fn modifier_key(code: KeyCode, named: NamedKey, location: KeyLocation) -> MappedKey {
    named_key_loc(code, named, location)
}

const LETTER_CODES: [KeyCode; 26] = [
    KeyCode::KeyA,
    KeyCode::KeyB,
    KeyCode::KeyC,
    KeyCode::KeyD,
    KeyCode::KeyE,
    KeyCode::KeyF,
    KeyCode::KeyG,
    KeyCode::KeyH,
    KeyCode::KeyI,
    KeyCode::KeyJ,
    KeyCode::KeyK,
    KeyCode::KeyL,
    KeyCode::KeyM,
    KeyCode::KeyN,
    KeyCode::KeyO,
    KeyCode::KeyP,
    KeyCode::KeyQ,
    KeyCode::KeyR,
    KeyCode::KeyS,
    KeyCode::KeyT,
    KeyCode::KeyU,
    KeyCode::KeyV,
    KeyCode::KeyW,
    KeyCode::KeyX,
    KeyCode::KeyY,
    KeyCode::KeyZ,
];

const DIGIT_CODES: [KeyCode; 10] = [
    KeyCode::Digit0,
    KeyCode::Digit1,
    KeyCode::Digit2,
    KeyCode::Digit3,
    KeyCode::Digit4,
    KeyCode::Digit5,
    KeyCode::Digit6,
    KeyCode::Digit7,
    KeyCode::Digit8,
    KeyCode::Digit9,
];

/// Shifted digit row on US QWERTY, index = digit.
const DIGIT_SHIFT: [char; 10] = [')', '!', '@', '#', '$', '%', '^', '&', '*', '('];

const NUMPAD_CODES: [KeyCode; 10] = [
    KeyCode::Numpad0,
    KeyCode::Numpad1,
    KeyCode::Numpad2,
    KeyCode::Numpad3,
    KeyCode::Numpad4,
    KeyCode::Numpad5,
    KeyCode::Numpad6,
    KeyCode::Numpad7,
    KeyCode::Numpad8,
    KeyCode::Numpad9,
];

const FN_KEYS: [(KeyCode, NamedKey); 24] = [
    (KeyCode::F1, NamedKey::F1),
    (KeyCode::F2, NamedKey::F2),
    (KeyCode::F3, NamedKey::F3),
    (KeyCode::F4, NamedKey::F4),
    (KeyCode::F5, NamedKey::F5),
    (KeyCode::F6, NamedKey::F6),
    (KeyCode::F7, NamedKey::F7),
    (KeyCode::F8, NamedKey::F8),
    (KeyCode::F9, NamedKey::F9),
    (KeyCode::F10, NamedKey::F10),
    (KeyCode::F11, NamedKey::F11),
    (KeyCode::F12, NamedKey::F12),
    (KeyCode::F13, NamedKey::F13),
    (KeyCode::F14, NamedKey::F14),
    (KeyCode::F15, NamedKey::F15),
    (KeyCode::F16, NamedKey::F16),
    (KeyCode::F17, NamedKey::F17),
    (KeyCode::F18, NamedKey::F18),
    (KeyCode::F19, NamedKey::F19),
    (KeyCode::F20, NamedKey::F20),
    (KeyCode::F21, NamedKey::F21),
    (KeyCode::F22, NamedKey::F22),
    (KeyCode::F23, NamedKey::F23),
    (KeyCode::F24, NamedKey::F24),
];

/// Maps an `OH_NativeXComponent_KeyCode` to winit's key model. Unknown codes map to
/// [`PhysicalKey::Unidentified`] with [`Key::Unidentified`] logical keys.
pub fn map_keycode(keycode: i32) -> MappedKey {
    // KEY_A = 2017 .. KEY_Z = 2042
    if (2017..=2042).contains(&keycode) {
        let idx = (keycode - 2017) as usize;
        let lower = (b'a' + idx as u8) as char;
        let upper = (b'A' + idx as u8) as char;
        return MappedKey {
            code: PhysicalKey::Code(LETTER_CODES[idx]),
            location: KeyLocation::Standard,
            base: Key::Character(SmolStr::new(lower.to_string())),
            shifted: Key::Character(SmolStr::new(upper.to_string())),
        };
    }

    // KEY_0 = 2000 .. KEY_9 = 2009
    if (2000..=2009).contains(&keycode) {
        let idx = (keycode - 2000) as usize;
        let digit = (b'0' + idx as u8) as char;
        return char_key(
            DIGIT_CODES[idx],
            &digit.to_string(),
            &DIGIT_SHIFT[idx].to_string(),
        );
    }

    // KEY_NUMPAD_0 = 2103 .. KEY_NUMPAD_9 = 2112 (NumLock assumed on)
    if (2103..=2112).contains(&keycode) {
        let idx = (keycode - 2103) as usize;
        let digit = (b'0' + idx as u8) as char;
        return char_key_numpad(NUMPAD_CODES[idx], &digit.to_string());
    }

    // KEY_F1 = 2090 .. KEY_F12 = 2101
    if (2090..=2101).contains(&keycode) {
        let (code, named) = FN_KEYS[(keycode - 2090) as usize];
        return named_key(code, named);
    }

    // KEY_F13 = 2816 .. KEY_F24 = 2827
    if (2816..=2827).contains(&keycode) {
        let (code, named) = FN_KEYS[(keycode - 2816) as usize + 12];
        return named_key(code, named);
    }

    match keycode {
        // KEY_SPACE = 2050
        2050 => named_key(KeyCode::Space, NamedKey::Space),
        // KEY_ENTER = 2054
        2054 => named_key(KeyCode::Enter, NamedKey::Enter),
        // KEY_DEL = 2055 is Backspace (Android naming)
        2055 => named_key(KeyCode::Backspace, NamedKey::Backspace),
        // KEY_FORWARD_DEL = 2071
        2071 => named_key(KeyCode::Delete, NamedKey::Delete),
        // KEY_TAB = 2049
        2049 => named_key(KeyCode::Tab, NamedKey::Tab),
        // KEY_ESCAPE = 2070
        2070 => named_key(KeyCode::Escape, NamedKey::Escape),
        // KEY_INSERT = 2083
        2083 => named_key(KeyCode::Insert, NamedKey::Insert),
        // KEY_MOVE_HOME = 2081 / KEY_MOVE_END = 2082
        2081 => named_key(KeyCode::Home, NamedKey::Home),
        2082 => named_key(KeyCode::End, NamedKey::End),
        // KEY_PAGE_UP = 2068 / KEY_PAGE_DOWN = 2069
        2068 => named_key(KeyCode::PageUp, NamedKey::PageUp),
        2069 => named_key(KeyCode::PageDown, NamedKey::PageDown),

        // Arrow keys (DPAD_* on OHOS).
        // KEY_DPAD_UP = 2012 / KEY_DPAD_DOWN = 2013 / KEY_DPAD_LEFT = 2014 / KEY_DPAD_RIGHT = 2015
        2012 => named_key(KeyCode::ArrowUp, NamedKey::ArrowUp),
        2013 => named_key(KeyCode::ArrowDown, NamedKey::ArrowDown),
        2014 => named_key(KeyCode::ArrowLeft, NamedKey::ArrowLeft),
        2015 => named_key(KeyCode::ArrowRight, NamedKey::ArrowRight),

        // Punctuation (US layout).
        // KEY_COMMA = 2043 / KEY_PERIOD = 2044
        2043 => char_key(KeyCode::Comma, ",", "<"),
        2044 => char_key(KeyCode::Period, ".", ">"),
        // KEY_GRAVE = 2056
        2056 => char_key(KeyCode::Backquote, "`", "~"),
        // KEY_MINUS = 2057 / KEY_EQUALS = 2058
        2057 => char_key(KeyCode::Minus, "-", "_"),
        2058 => char_key(KeyCode::Equal, "=", "+"),
        // KEY_LEFT_BRACKET = 2059 / KEY_RIGHT_BRACKET = 2060
        2059 => char_key(KeyCode::BracketLeft, "[", "{"),
        2060 => char_key(KeyCode::BracketRight, "]", "}"),
        // KEY_BACKSLASH = 2061
        2061 => char_key(KeyCode::Backslash, "\\", "|"),
        // KEY_SEMICOLON = 2062 / KEY_APOSTROPHE = 2063
        2062 => char_key(KeyCode::Semicolon, ";", ":"),
        2063 => char_key(KeyCode::Quote, "'", "\""),
        // KEY_SLASH = 2064
        2064 => char_key(KeyCode::Slash, "/", "?"),

        // Numpad keys.
        // KEY_NUMPAD_DIVIDE = 2113 / KEY_NUMPAD_MULTIPLY = 2114 / KEY_NUMPAD_SUBTRACT = 2115
        // KEY_NUMPAD_ADD = 2116 / KEY_NUMPAD_DOT = 2117 / KEY_NUMPAD_ENTER = 2119
        2113 => char_key_numpad(KeyCode::NumpadDivide, "/"),
        2114 => char_key_numpad(KeyCode::NumpadMultiply, "*"),
        2115 => char_key_numpad(KeyCode::NumpadSubtract, "-"),
        2116 => char_key_numpad(KeyCode::NumpadAdd, "+"),
        2117 => char_key_numpad(KeyCode::NumpadDecimal, "."),
        2119 => named_key_loc(KeyCode::NumpadEnter, NamedKey::Enter, KeyLocation::Numpad),
        // KEY_NUM_LOCK = 2102
        2102 => named_key(KeyCode::NumLock, NamedKey::NumLock),

        // Lock keys.
        // KEY_CAPS_LOCK = 2074 / KEY_SCROLL_LOCK = 2075
        2074 => named_key(KeyCode::CapsLock, NamedKey::CapsLock),
        2075 => named_key(KeyCode::ScrollLock, NamedKey::ScrollLock),

        // Modifiers.
        // KEY_SHIFT_LEFT = 2047 / KEY_SHIFT_RIGHT = 2048
        2047 => modifier_key(KeyCode::ShiftLeft, NamedKey::Shift, KeyLocation::Left),
        2048 => modifier_key(KeyCode::ShiftRight, NamedKey::Shift, KeyLocation::Right),
        // KEY_CTRL_LEFT = 2072 / KEY_CTRL_RIGHT = 2073
        2072 => modifier_key(KeyCode::ControlLeft, NamedKey::Control, KeyLocation::Left),
        2073 => modifier_key(KeyCode::ControlRight, NamedKey::Control, KeyLocation::Right),
        // KEY_ALT_LEFT = 2045 / KEY_ALT_RIGHT = 2046
        2045 => modifier_key(KeyCode::AltLeft, NamedKey::Alt, KeyLocation::Left),
        2046 => modifier_key(KeyCode::AltRight, NamedKey::Alt, KeyLocation::Right),
        // KEY_META_LEFT = 2076 / KEY_META_RIGHT = 2077 (kbks names these Super*;
        // see the note on `KeyCode`: the spec's "Meta" keys are "Super" here).
        2076 => modifier_key(KeyCode::SuperLeft, NamedKey::Meta, KeyLocation::Left),
        2077 => modifier_key(KeyCode::SuperRight, NamedKey::Meta, KeyLocation::Right),

        // Misc.
        // KEY_MENU = 2067
        2067 => named_key(KeyCode::ContextMenu, NamedKey::ContextMenu),
        // KEY_SYSRQ = 2079 / KEY_BREAK = 2080
        2079 => named_key(KeyCode::PrintScreen, NamedKey::PrintScreen),
        2080 => named_key(KeyCode::Pause, NamedKey::Pause),
        // KEY_102ND = 2602 (ISO key between Left Shift and Z on 102-key layouts)
        2602 => phys_only(KeyCode::IntlBackslash),
        // Japanese keys (for completeness; unused on P1 hardware).
        // KEY_ZENKAKU_HANKAKU = 2601 / KEY_RO = 2603 / KEY_HENKAN = 2606 / KEY_MUHENKAN = 2608
        2601 => named_key(KeyCode::KanaMode, NamedKey::KanaMode),
        2603 => phys_only(KeyCode::IntlRo),
        2606 => named_key(KeyCode::Convert, NamedKey::Convert),
        2608 => named_key(KeyCode::NonConvert, NamedKey::NonConvert),
        // KEY_YEN = 2615
        2615 => phys_only(KeyCode::IntlYen),

        // Media keys surfaced by laptop keyboards.
        // KEY_VOLUME_UP = 16 / KEY_VOLUME_DOWN = 17 / KEY_VOLUME_MUTE = 22
        16 => named_key(KeyCode::AudioVolumeUp, NamedKey::AudioVolumeUp),
        17 => named_key(KeyCode::AudioVolumeDown, NamedKey::AudioVolumeDown),
        22 => named_key(KeyCode::AudioVolumeMute, NamedKey::AudioVolumeMute),

        _ => MappedKey {
            code: PhysicalKey::Unidentified(NativeKeyCode::Unidentified),
            location: KeyLocation::Standard,
            base: unidentified(),
            shifted: unidentified(),
        },
    }
}

// P1 test batch (winit/PATCHES.md): table tests pinning the keycode mapping consumed
// by the C++ bridge (xcomp.cpp forwards raw OH_NativeXComponent_KeyCode values).
#[cfg(test)]
mod tests {
    use super::*;

    fn assert_char_key(
        mapped: &MappedKey,
        code: KeyCode,
        location: KeyLocation,
        base: &str,
        shifted: &str,
    ) {
        assert_eq!(mapped.code, PhysicalKey::Code(code));
        assert_eq!(mapped.location, location);
        assert_eq!(mapped.base, Key::Character(SmolStr::new(base)));
        assert_eq!(mapped.shifted, Key::Character(SmolStr::new(shifted)));
    }

    fn assert_named_key(
        mapped: &MappedKey,
        code: KeyCode,
        location: KeyLocation,
        named: NamedKey,
    ) {
        assert_eq!(mapped.code, PhysicalKey::Code(code));
        assert_eq!(mapped.location, location);
        assert_eq!(mapped.base, Key::Named(named));
        assert_eq!(mapped.shifted, Key::Named(named));
    }

    fn assert_unidentified(mapped: &MappedKey) {
        assert_eq!(mapped.code, PhysicalKey::Unidentified(NativeKeyCode::Unidentified));
        assert_eq!(mapped.base, Key::Unidentified(NativeKey::Unidentified));
        assert_eq!(mapped.shifted, Key::Unidentified(NativeKey::Unidentified));
    }

    #[test]
    fn letters_map_contiguous_block() {
        for i in 0..26u32 {
            let lower = (b'a' + i as u8) as char;
            let upper = (b'A' + i as u8) as char;
            let mapped = map_keycode(2017 + i as i32);
            assert_char_key(
                &mapped,
                LETTER_CODES[i as usize],
                KeyLocation::Standard,
                &lower.to_string(),
                &upper.to_string(),
            );
        }
        // Block boundaries: KEY_Z (2042) is the last letter; 2043 is comma.
        assert_eq!(map_keycode(2042).code, PhysicalKey::Code(KeyCode::KeyZ));
        assert_char_key(&map_keycode(2043), KeyCode::Comma, KeyLocation::Standard, ",", "<");
    }

    #[test]
    fn digits_map_contiguous_block() {
        for i in 0..10u32 {
            let digit = (b'0' + i as u8) as char;
            let shifted = DIGIT_SHIFT[i as usize];
            let mapped = map_keycode(2000 + i as i32);
            assert_char_key(
                &mapped,
                DIGIT_CODES[i as usize],
                KeyLocation::Standard,
                &digit.to_string(),
                &shifted.to_string(),
            );
        }
        // US QWERTY shift row spot checks.
        assert_char_key(&map_keycode(2001), KeyCode::Digit1, KeyLocation::Standard, "1", "!");
        assert_char_key(&map_keycode(2009), KeyCode::Digit9, KeyLocation::Standard, "9", "(");
        assert_char_key(&map_keycode(2000), KeyCode::Digit0, KeyLocation::Standard, "0", ")");
    }

    #[test]
    fn numpad_digits_map_contiguous_block() {
        for i in 0..10u32 {
            let digit = (b'0' + i as u8) as char;
            let mapped = map_keycode(2103 + i as i32);
            // NumLock assumed on: base == shifted, Numpad location.
            assert_char_key(
                &mapped,
                NUMPAD_CODES[i as usize],
                KeyLocation::Numpad,
                &digit.to_string(),
                &digit.to_string(),
            );
        }
    }

    #[test]
    fn function_keys_map_two_ranges() {
        // F1..F12 live at 2090..=2101.
        for (i, (code, named)) in FN_KEYS.iter().enumerate().take(12) {
            assert_named_key(
                &map_keycode(2090 + i as i32),
                *code,
                KeyLocation::Standard,
                *named,
            );
        }
        // F13..F24 live at 2816..=2827.
        for (i, (code, named)) in FN_KEYS.iter().enumerate().skip(12) {
            assert_named_key(
                &map_keycode(2816 + (i - 12) as i32),
                *code,
                KeyLocation::Standard,
                *named,
            );
        }
        assert_eq!(map_keycode(2090).base, Key::Named(NamedKey::F1));
        assert_eq!(map_keycode(2101).base, Key::Named(NamedKey::F12));
        assert_eq!(map_keycode(2816).base, Key::Named(NamedKey::F13));
        assert_eq!(map_keycode(2827).base, Key::Named(NamedKey::F24));
    }

    #[test]
    fn named_keys_map() {
        assert_named_key(&map_keycode(2050), KeyCode::Space, KeyLocation::Standard, NamedKey::Space);
        assert_named_key(&map_keycode(2054), KeyCode::Enter, KeyLocation::Standard, NamedKey::Enter);
        assert_named_key(
            &map_keycode(2055),
            KeyCode::Backspace,
            KeyLocation::Standard,
            NamedKey::Backspace,
        );
        assert_named_key(&map_keycode(2071), KeyCode::Delete, KeyLocation::Standard, NamedKey::Delete);
        assert_named_key(&map_keycode(2049), KeyCode::Tab, KeyLocation::Standard, NamedKey::Tab);
        assert_named_key(&map_keycode(2070), KeyCode::Escape, KeyLocation::Standard, NamedKey::Escape);
        assert_named_key(&map_keycode(2083), KeyCode::Insert, KeyLocation::Standard, NamedKey::Insert);
        assert_named_key(&map_keycode(2081), KeyCode::Home, KeyLocation::Standard, NamedKey::Home);
        assert_named_key(&map_keycode(2082), KeyCode::End, KeyLocation::Standard, NamedKey::End);
        assert_named_key(&map_keycode(2068), KeyCode::PageUp, KeyLocation::Standard, NamedKey::PageUp);
        assert_named_key(&map_keycode(2069), KeyCode::PageDown, KeyLocation::Standard, NamedKey::PageDown);
        // Arrows (DPAD_* on OHOS).
        assert_named_key(&map_keycode(2012), KeyCode::ArrowUp, KeyLocation::Standard, NamedKey::ArrowUp);
        assert_named_key(
            &map_keycode(2013),
            KeyCode::ArrowDown,
            KeyLocation::Standard,
            NamedKey::ArrowDown,
        );
        assert_named_key(
            &map_keycode(2014),
            KeyCode::ArrowLeft,
            KeyLocation::Standard,
            NamedKey::ArrowLeft,
        );
        assert_named_key(
            &map_keycode(2015),
            KeyCode::ArrowRight,
            KeyLocation::Standard,
            NamedKey::ArrowRight,
        );
    }

    #[test]
    fn modifier_keys_map_sides() {
        assert_named_key(&map_keycode(2047), KeyCode::ShiftLeft, KeyLocation::Left, NamedKey::Shift);
        assert_named_key(
            &map_keycode(2048),
            KeyCode::ShiftRight,
            KeyLocation::Right,
            NamedKey::Shift,
        );
        assert_named_key(
            &map_keycode(2072),
            KeyCode::ControlLeft,
            KeyLocation::Left,
            NamedKey::Control,
        );
        assert_named_key(
            &map_keycode(2073),
            KeyCode::ControlRight,
            KeyLocation::Right,
            NamedKey::Control,
        );
        assert_named_key(&map_keycode(2045), KeyCode::AltLeft, KeyLocation::Left, NamedKey::Alt);
        assert_named_key(&map_keycode(2046), KeyCode::AltRight, KeyLocation::Right, NamedKey::Alt);
        // kbks names these Super*; the logical key is Meta.
        assert_named_key(&map_keycode(2076), KeyCode::SuperLeft, KeyLocation::Left, NamedKey::Meta);
        assert_named_key(&map_keycode(2077), KeyCode::SuperRight, KeyLocation::Right, NamedKey::Meta);
        // Lock keys.
        assert_named_key(
            &map_keycode(2074),
            KeyCode::CapsLock,
            KeyLocation::Standard,
            NamedKey::CapsLock,
        );
        assert_named_key(
            &map_keycode(2075),
            KeyCode::ScrollLock,
            KeyLocation::Standard,
            NamedKey::ScrollLock,
        );
    }

    #[test]
    fn punctuation_maps_us_layout() {
        assert_char_key(&map_keycode(2043), KeyCode::Comma, KeyLocation::Standard, ",", "<");
        assert_char_key(&map_keycode(2044), KeyCode::Period, KeyLocation::Standard, ".", ">");
        assert_char_key(&map_keycode(2056), KeyCode::Backquote, KeyLocation::Standard, "`", "~");
        assert_char_key(&map_keycode(2057), KeyCode::Minus, KeyLocation::Standard, "-", "_");
        assert_char_key(&map_keycode(2058), KeyCode::Equal, KeyLocation::Standard, "=", "+");
        assert_char_key(&map_keycode(2059), KeyCode::BracketLeft, KeyLocation::Standard, "[", "{");
        assert_char_key(&map_keycode(2060), KeyCode::BracketRight, KeyLocation::Standard, "]", "}");
        assert_char_key(&map_keycode(2061), KeyCode::Backslash, KeyLocation::Standard, "\\", "|");
        assert_char_key(&map_keycode(2062), KeyCode::Semicolon, KeyLocation::Standard, ";", ":");
        assert_char_key(&map_keycode(2063), KeyCode::Quote, KeyLocation::Standard, "'", "\"");
        assert_char_key(&map_keycode(2064), KeyCode::Slash, KeyLocation::Standard, "/", "?");
    }

    #[test]
    fn numpad_specials_map() {
        assert_char_key(
            &map_keycode(2113),
            KeyCode::NumpadDivide,
            KeyLocation::Numpad,
            "/",
            "/",
        );
        assert_char_key(
            &map_keycode(2114),
            KeyCode::NumpadMultiply,
            KeyLocation::Numpad,
            "*",
            "*",
        );
        assert_char_key(
            &map_keycode(2115),
            KeyCode::NumpadSubtract,
            KeyLocation::Numpad,
            "-",
            "-",
        );
        assert_char_key(&map_keycode(2116), KeyCode::NumpadAdd, KeyLocation::Numpad, "+", "+");
        assert_char_key(
            &map_keycode(2117),
            KeyCode::NumpadDecimal,
            KeyLocation::Numpad,
            ".",
            ".",
        );
        assert_named_key(
            &map_keycode(2119),
            KeyCode::NumpadEnter,
            KeyLocation::Numpad,
            NamedKey::Enter,
        );
        assert_named_key(
            &map_keycode(2102),
            KeyCode::NumLock,
            KeyLocation::Standard,
            NamedKey::NumLock,
        );
    }

    #[test]
    fn unknown_keycode_is_unidentified() {
        assert_unidentified(&map_keycode(9999));
        assert_unidentified(&map_keycode(0));
        assert_unidentified(&map_keycode(-1));
    }
}
