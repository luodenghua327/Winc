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
