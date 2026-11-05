//! Key name resolution and vendor default profiles.

use crate::config::{Action, DialConfig, DialGroup, KeyMapping};
use evdev::KeyCode;

fn keys(names: &[&str]) -> Action {
    Action::Keys {
        keys: names.iter().map(|s| (*s).to_string()).collect(),
    }
}

fn hold(names: &[&str]) -> Action {
    Action::Hold {
        keys: names.iter().map(|s| (*s).to_string()).collect(),
    }
}

/// Resolve a key name to an evdev key code.
///
/// Names are case-insensitive and accept a few common aliases. Both
/// `"LEFTCTRL"` and `"CTRL"` work.
pub fn keycode(name: &str) -> Option<KeyCode> {
    let normalized = name.trim().to_ascii_uppercase().replace(['-', ' '], "_");
    let code = match normalized.as_str() {
        "CTRL" | "CONTROL" | "LEFT_CTRL" | "LEFTCTRL" => KeyCode::KEY_LEFTCTRL,
        "RIGHT_CTRL" | "RIGHTCTRL" => KeyCode::KEY_RIGHTCTRL,
        "SHIFT" | "LEFT_SHIFT" | "LEFTSHIFT" => KeyCode::KEY_LEFTSHIFT,
        "RIGHT_SHIFT" | "RIGHTSHIFT" => KeyCode::KEY_RIGHTSHIFT,
        "ALT" | "LEFT_ALT" | "LEFTALT" => KeyCode::KEY_LEFTALT,
        "RIGHT_ALT" | "RIGHTALT" => KeyCode::KEY_RIGHTALT,
        "META" | "SUPER" | "WIN" | "LEFT_META" | "LEFTMETA" => KeyCode::KEY_LEFTMETA,
        "RIGHT_META" | "RIGHTMETA" => KeyCode::KEY_RIGHTMETA,

        "ESC" | "ESCAPE" => KeyCode::KEY_ESC,
        "TAB" => KeyCode::KEY_TAB,
        "ENTER" | "RETURN" => KeyCode::KEY_ENTER,
        "SPACE" => KeyCode::KEY_SPACE,
        "BACKSPACE" => KeyCode::KEY_BACKSPACE,
        "DELETE" | "DEL" => KeyCode::KEY_DELETE,
        "INSERT" | "INS" => KeyCode::KEY_INSERT,
        "HOME" => KeyCode::KEY_HOME,
        "END" => KeyCode::KEY_END,
        "PAGEUP" | "PGUP" => KeyCode::KEY_PAGEUP,
        "PAGEDOWN" | "PGDN" => KeyCode::KEY_PAGEDOWN,
        "UP" => KeyCode::KEY_UP,
        "DOWN" => KeyCode::KEY_DOWN,
        "LEFT" => KeyCode::KEY_LEFT,
        "RIGHT" => KeyCode::KEY_RIGHT,
        "CAPSLOCK" => KeyCode::KEY_CAPSLOCK,
        "SYSRQ" | "PRINT" => KeyCode::KEY_SYSRQ,
        "PAUSE" => KeyCode::KEY_PAUSE,
        "SCROLLLOCK" => KeyCode::KEY_SCROLLLOCK,

        "MINUS" | "-" => KeyCode::KEY_MINUS,
        "EQUAL" | "=" | "PLUS" | "+" => KeyCode::KEY_EQUAL,
        "LEFTBRACE" | "[" => KeyCode::KEY_LEFTBRACE,
        "RIGHTBRACE" | "]" => KeyCode::KEY_RIGHTBRACE,
        "SEMICOLON" | ";" => KeyCode::KEY_SEMICOLON,
        "APOSTROPHE" | "'" => KeyCode::KEY_APOSTROPHE,
        "GRAVE" | "`" => KeyCode::KEY_GRAVE,
        "BACKSLASH" | "\\" => KeyCode::KEY_BACKSLASH,
        "COMMA" | "," => KeyCode::KEY_COMMA,
        "DOT" | "." => KeyCode::KEY_DOT,
        "SLASH" | "/" => KeyCode::KEY_SLASH,

        "F1" => KeyCode::KEY_F1,
        "F2" => KeyCode::KEY_F2,
        "F3" => KeyCode::KEY_F3,
        "F4" => KeyCode::KEY_F4,
        "F5" => KeyCode::KEY_F5,
        "F6" => KeyCode::KEY_F6,
        "F7" => KeyCode::KEY_F7,
        "F8" => KeyCode::KEY_F8,
        "F9" => KeyCode::KEY_F9,
        "F10" => KeyCode::KEY_F10,
        "F11" => KeyCode::KEY_F11,
        "F12" => KeyCode::KEY_F12,

        s if s.len() == 1 && s.as_bytes()[0].is_ascii_alphabetic() => {
            let c = s.as_bytes()[0];
            match c {
                b'A' => KeyCode::KEY_A,
                b'B' => KeyCode::KEY_B,
                b'C' => KeyCode::KEY_C,
                b'D' => KeyCode::KEY_D,
                b'E' => KeyCode::KEY_E,
                b'F' => KeyCode::KEY_F,
                b'G' => KeyCode::KEY_G,
                b'H' => KeyCode::KEY_H,
                b'I' => KeyCode::KEY_I,
                b'J' => KeyCode::KEY_J,
                b'K' => KeyCode::KEY_K,
                b'L' => KeyCode::KEY_L,
                b'M' => KeyCode::KEY_M,
                b'N' => KeyCode::KEY_N,
                b'O' => KeyCode::KEY_O,
                b'P' => KeyCode::KEY_P,
                b'Q' => KeyCode::KEY_Q,
                b'R' => KeyCode::KEY_R,
                b'S' => KeyCode::KEY_S,
                b'T' => KeyCode::KEY_T,
                b'U' => KeyCode::KEY_U,
                b'V' => KeyCode::KEY_V,
                b'W' => KeyCode::KEY_W,
                b'X' => KeyCode::KEY_X,
                b'Y' => KeyCode::KEY_Y,
                b'Z' => KeyCode::KEY_Z,
                _ => return None,
            }
        }
        s if s.len() == 1 && s.as_bytes()[0].is_ascii_digit() => {
            let c = s.as_bytes()[0];
            match c {
                b'0' => KeyCode::KEY_0,
                b'1' => KeyCode::KEY_1,
                b'2' => KeyCode::KEY_2,
                b'3' => KeyCode::KEY_3,
                b'4' => KeyCode::KEY_4,
                b'5' => KeyCode::KEY_5,
                b'6' => KeyCode::KEY_6,
                b'7' => KeyCode::KEY_7,
                b'8' => KeyCode::KEY_8,
                b'9' => KeyCode::KEY_9,
                _ => return None,
            }
        }
        _ => return None,
    };
    Some(code)
}

/// Resolve a mouse button name to an evdev key code.
pub fn mouse_button(name: &str) -> Option<KeyCode> {
    let normalized = name.trim().to_ascii_uppercase();
    match normalized.as_str() {
        "LEFT" | "PRIMARY" => Some(KeyCode::BTN_LEFT),
        "RIGHT" | "SECONDARY" => Some(KeyCode::BTN_RIGHT),
        "MIDDLE" | "AUXILIARY" => Some(KeyCode::BTN_MIDDLE),
        "SIDE" | "BACK" => Some(KeyCode::BTN_SIDE),
        "EXTRA" | "FORWARD" => Some(KeyCode::BTN_EXTRA),
        _ => None,
    }
}

fn dial_groups() -> Vec<DialGroup> {
    vec![
        DialGroup {
            cw: keys(&["LEFTCTRL", "EQUAL"]),
            ccw: keys(&["LEFTCTRL", "MINUS"]),
        },
        DialGroup {
            cw: keys(&["RIGHTBRACE"]),
            ccw: keys(&["LEFTBRACE"]),
        },
        DialGroup {
            cw: Action::Wheel { value: 1 },
            ccw: Action::Wheel { value: -1 },
        },
    ]
}

/// Vendor default keymap for a profile.
pub fn default_keymap(profile: &str, key_count: u8) -> Vec<KeyMapping> {
    let mut mappings = match profile {
        "a15pro" => vec![
            (1, keys(&["F5"])),
            (2, keys(&["I"])),
            (3, keys(&["V"])),
            (4, keys(&["LEFTCTRL", "Z"])),
            (5, hold(&["LEFTCTRL"])),
            (6, hold(&["LEFTSHIFT"])),
            (7, hold(&["LEFTALT"])),
            (8, keys(&["DELETE"])),
            (9, keys(&["RIGHTBRACE"])),
            (10, keys(&["LEFTBRACE"])),
            (11, keys(&["LEFTCTRL", "MINUS"])),
            (12, keys(&["LEFTCTRL", "EQUAL"])),
        ],
        "hk860" => vec![
            (1, keys(&["LEFTCTRL", "Z"])),
            (2, keys(&["B"])),
            (3, keys(&["E"])),
            (4, keys(&["I"])),
            (5, keys(&["SPACE"])),
            (6, keys(&["LEFTCTRL", "LEFTSHIFT", "N"])),
            (7, keys(&["LEFTCTRL", "S"])),
            (8, keys(&["X"])),
            (9, keys(&["LEFTCTRL", "T"])),
            (10, Action::None),
        ],
        _ => Vec::new(),
    };

    mappings.retain(|(index, _)| *index <= key_count);
    mappings
        .into_iter()
        .map(|(index, action)| KeyMapping { index, action })
        .collect()
}

/// Vendor default dial configuration for a profile.
pub fn default_dial(profile: &str, key_count: u8) -> DialConfig {
    let switch_key = match profile {
        "hk860" if key_count >= 10 => Some(10),
        _ => Some(0),
    };
    DialConfig {
        switch_key,
        invert: false,
        cw: None,
        ccw: None,
        groups: dial_groups(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_aliases_and_letters() {
        assert_eq!(keycode("ctrl"), Some(KeyCode::KEY_LEFTCTRL));
        assert_eq!(keycode("Ctrl"), Some(KeyCode::KEY_LEFTCTRL));
        assert_eq!(keycode("LEFTCTRL"), Some(KeyCode::KEY_LEFTCTRL));
        assert_eq!(keycode("a"), Some(KeyCode::KEY_A));
        assert_eq!(keycode("F5"), Some(KeyCode::KEY_F5));
        assert_eq!(keycode("]"), Some(KeyCode::KEY_RIGHTBRACE));
        assert_eq!(keycode("nope"), None);
    }

    #[test]
    fn a15_defaults_match_vendor_profile() {
        let keys = default_keymap("a15pro", 12);
        assert_eq!(keys.len(), 12);
        assert_eq!(keys[0].action, self::keys(&["F5"]));
        assert_eq!(keys[4].action, hold(&["LEFTCTRL"]));
        assert_eq!(default_dial("a15pro", 12).groups.len(), 3);
    }

    #[test]
    fn hk860_defaults_have_ten_keys_and_switch() {
        let keys = default_keymap("hk860", 10);
        assert_eq!(keys.len(), 10);
        assert_eq!(keys[4].action, self::keys(&["SPACE"]));
        assert_eq!(default_dial("hk860", 10).switch_key, Some(10));
    }
}
