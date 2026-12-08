// Copyright (C) 2026  Braiins Forge s.r.o.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.
//
// Braiins Systems s.r.o. and Braiins Forge s.r.o. each reserve the right
// to grant any party a license to this program, or any part thereof,
// under any terms, and such a grant shall be considered distinct from
// the grant above.

//! Keyboard layout definitions.
//!
//! Letter rows are generated from AnySoftKeyboard XML (Apache 2.0).
//! Bottom row and symbols layers are shared across all layouts and defined here.
//! See: <https://github.com/AnySoftKeyboard/AnySoftKeyboard/tree/main/addons/languages>

/// A complete keyboard layout with multiple layers.
#[derive(Debug)]
pub struct KeyboardLayout {
    /// Language / region name (e.g. "US English", "Czech").
    pub name: &'static str,
    /// Layout variant (e.g. "QWERTY", "QWERTZ", "AZERTY").
    pub variant: &'static str,
    /// Rows of keys for the letters layer (base). Includes bottom row.
    pub letters: &'static [&'static [Key]],
    /// Rows of keys for the letters layer (shifted). Includes bottom row.
    pub letters_shifted: &'static [&'static [Key]],
    /// Rows of keys for the symbols layer's first page.
    pub symbols: &'static [&'static [Key]],
    /// Rows of keys for the symbols layer's second page (more symbols).
    pub symbols_second: &'static [&'static [Key]],
}

/// A single key definition.
#[derive(Debug, Clone, Copy)]
pub struct Key {
    /// Display label on the key.
    pub label: &'static str,
    /// Long-press popup characters. First char is shown as hint in top-right corner.
    /// Empty string if no popups available.
    pub popup: &'static str,
    /// Width in relative units (1.0 = standard key width).
    pub width: f32,
    /// What the key does when pressed.
    pub code: KeyCode,
}

/// What a key does when pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyCode {
    /// Emit a character.
    Char(char),
    /// Backspace / delete.
    Backspace,
    /// Enter / return (confirms input in our case).
    Enter,
    /// Space bar.
    Space,
    /// Move the cursor one character back.
    CursorLeft,
    /// Move the cursor one character on.
    CursorRight,
    /// Toggle shift / caps lock.
    Shift,
    /// Switch to a different layer.
    SwitchLayer(LayerId),
    /// Turn the symbols layer between its first and second page.
    TurnSymbolsPage,
    /// The phone pad key of this digit, which types
    /// its [`PhoneDigit::cycle`], one press at a time.
    MultiTap(PhoneDigit),
}

/// A phone pad's digit key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneDigit {
    One,
    Two,
    Three,
    Four,
    Five,
    Six,
    Seven,
    Eight,
    Nine,
    Zero,
}

impl PhoneDigit {
    /// The key of the digit `ch`, if it is one.
    #[must_use]
    pub const fn from_char(ch: char) -> Option<Self> {
        Some(match ch {
            '1' => Self::One,
            '2' => Self::Two,
            '3' => Self::Three,
            '4' => Self::Four,
            '5' => Self::Five,
            '6' => Self::Six,
            '7' => Self::Seven,
            '8' => Self::Eight,
            '9' => Self::Nine,
            '0' => Self::Zero,
            _ => return None,
        })
    }

    /// What repeated presses of the key type in turn:
    /// its letters by ITU-T E.161, then the digit itself.
    ///
    /// `1` carries common punctuation and `0` a space, as phones do.
    #[must_use]
    pub const fn cycle(self) -> &'static str {
        match self {
            Self::One => ".,?!'-@1",
            Self::Two => "abc2",
            Self::Three => "def3",
            Self::Four => "ghi4",
            Self::Five => "jkl5",
            Self::Six => "mno6",
            Self::Seven => "pqrs7",
            Self::Eight => "tuv8",
            Self::Nine => "wxyz9",
            Self::Zero => " 0",
        }
    }

    /// The symbols a long press on the key offers beyond its letters:
    /// on `1`, the printable ASCII its cycle and the digits page leave out,
    /// so a Wi-Fi password of any of it can be typed.
    #[must_use]
    pub const fn symbols(self) -> &'static str {
        match self {
            Self::One => "\"#$%&()+/:;<=>[\\]^_`{|}~",
            Self::Two
            | Self::Three
            | Self::Four
            | Self::Five
            | Self::Six
            | Self::Seven
            | Self::Eight
            | Self::Nine
            | Self::Zero => "",
        }
    }
}

/// Which layer of the keyboard is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerId {
    Letters,
    Symbols,
}

impl Key {
    pub(crate) const fn char(label: &'static str, ch: char) -> Self {
        Self {
            label,
            popup: "",
            width: 1.0,
            code: KeyCode::Char(ch),
        }
    }

    pub(crate) const fn char_popup(label: &'static str, popup: &'static str, ch: char) -> Self {
        Self {
            label,
            popup,
            width: 1.0,
            code: KeyCode::Char(ch),
        }
    }

    pub(crate) const fn char_wide(label: &'static str, ch: char, width: f32) -> Self {
        Self {
            label,
            popup: "",
            width,
            code: KeyCode::Char(ch),
        }
    }

    pub(crate) const fn action(label: &'static str, width: f32, code: KeyCode) -> Self {
        Self {
            label,
            popup: "",
            width,
            code,
        }
    }

    const fn multi_tap(label: &'static str, digit: PhoneDigit) -> Self {
        Self::action(label, 1.0, KeyCode::MultiTap(digit))
    }
}

impl KeyboardLayout {
    /// The rows of `layer`'s first page, or of its second:
    /// the shifted letters, or the symbols behind the page key.
    #[must_use]
    pub fn active_rows(&self, layer: LayerId, second_page: bool) -> &[&[Key]] {
        match (layer, second_page) {
            (LayerId::Letters, false) => self.letters,
            (LayerId::Letters, true) => self.letters_shifted,
            (LayerId::Symbols, false) => self.symbols,
            (LayerId::Symbols, true) => self.symbols_second,
        }
    }
}

// ── Shared bottom row (appended to all letter layouts) ──────────────

static BOTTOM_ROW: &[Key] = &[
    Key::action("?123", 1.5, KeyCode::SwitchLayer(LayerId::Symbols)),
    Key::char_wide(",", ',', 1.0),
    Key::action(" ", 3.0, KeyCode::Space),
    Key::action("", 1.0, KeyCode::CursorLeft),
    Key::action("", 1.0, KeyCode::CursorRight),
    Key::char_wide(".", '.', 1.0),
    Key::action("", 1.5, KeyCode::Enter),
];

static BOTTOM_ROW_SYMBOLS: &[Key] = &[
    Key::action("ABC", 1.5, KeyCode::SwitchLayer(LayerId::Letters)),
    Key::char_wide(",", ',', 1.0),
    Key::action(" ", 3.0, KeyCode::Space),
    Key::action("", 1.0, KeyCode::CursorLeft),
    Key::action("", 1.0, KeyCode::CursorRight),
    Key::char_wide(".", '.', 1.0),
    Key::action("", 1.5, KeyCode::Enter),
];

// ── Shared symbols layers ───────────────────────────────────────────

static SYMBOLS_ROW1: &[Key] = &[
    Key::char("1", '1'),
    Key::char("2", '2'),
    Key::char("3", '3'),
    Key::char("4", '4'),
    Key::char("5", '5'),
    Key::char("6", '6'),
    Key::char("7", '7'),
    Key::char("8", '8'),
    Key::char("9", '9'),
    Key::char("0", '0'),
];

static SYMBOLS_ROW2: &[Key] = &[
    Key::char("@", '@'),
    Key::char("#", '#'),
    Key::char("$", '$'),
    Key::char("%", '%'),
    Key::char("&", '&'),
    Key::char("-", '-'),
    Key::char("+", '+'),
    Key::char("(", '('),
    Key::char(")", ')'),
];

static SYMBOLS_ROW3: &[Key] = &[
    Key::action("=\\<", 1.5, KeyCode::TurnSymbolsPage),
    Key::char("*", '*'),
    Key::char("\"", '"'),
    Key::char("'", '\''),
    Key::char(":", ':'),
    Key::char(";", ';'),
    Key::char("!", '!'),
    Key::char("?", '?'),
    Key::action("", 1.5, KeyCode::Backspace),
];

static SYMBOLS: &[&[Key]] = &[SYMBOLS_ROW1, SYMBOLS_ROW2, SYMBOLS_ROW3, BOTTOM_ROW_SYMBOLS];

static SYMBOLS_SECOND_ROW1: &[Key] = &[
    Key::char("~", '~'),
    Key::char("`", '`'),
    Key::char("|", '|'),
    Key::char("\u{2022}", '\u{2022}'), // •
    Key::char("\u{221A}", '\u{221A}'), // √
    Key::char("\u{03C0}", '\u{03C0}'), // π
    Key::char("\u{00F7}", '\u{00F7}'), // ÷
    Key::char("\u{00D7}", '\u{00D7}'), // ×
    Key::char("{", '{'),
    Key::char("}", '}'),
];

static SYMBOLS_SECOND_ROW2: &[Key] = &[
    Key::char("\u{00A3}", '\u{00A3}'), // £
    Key::char("\u{00A2}", '\u{00A2}'), // ¢
    Key::char("\u{20AC}", '\u{20AC}'), // €
    Key::char("\u{00A5}", '\u{00A5}'), // ¥
    Key::char("^", '^'),
    Key::char("\u{00B0}", '\u{00B0}'), // °
    Key::char("=", '='),
    Key::char("[", '['),
    Key::char("]", ']'),
];

static SYMBOLS_SECOND_ROW3: &[Key] = &[
    Key::action("123", 1.5, KeyCode::TurnSymbolsPage),
    Key::char("\\", '\\'),
    Key::char("/", '/'),
    Key::char("_", '_'),
    Key::char("<", '<'),
    Key::char(">", '>'),
    Key::char("\u{00AB}", '\u{00AB}'), // «
    Key::char("\u{00BB}", '\u{00BB}'), // »
    Key::action("", 1.5, KeyCode::Backspace),
];

static SYMBOLS_SECOND: &[&[Key]] = &[
    SYMBOLS_SECOND_ROW1,
    SYMBOLS_SECOND_ROW2,
    SYMBOLS_SECOND_ROW3,
    BOTTOM_ROW_SYMBOLS,
];

// ── Number pad ──────────────────────────────────────────────────────

/// Digits laid out as on a phone, with Backspace and Enter beside the 0.
pub static NUMBER_PAD: &[&[Key]] = &[
    &[
        Key::char("1", '1'),
        Key::char("2", '2'),
        Key::char("3", '3'),
    ],
    &[
        Key::char("4", '4'),
        Key::char("5", '5'),
        Key::char("6", '6'),
    ],
    &[
        Key::char("7", '7'),
        Key::char("8", '8'),
        Key::char("9", '9'),
    ],
    &[
        Key::action("", 1.0, KeyCode::Backspace),
        Key::char("0", '0'),
        Key::action("", 1.0, KeyCode::Enter),
    ],
];

// ── Multi-tap phone pad ─────────────────────────────────────────────

/// A phone pad for text on a narrow screen,
/// its function keys in a fourth column.
///
/// Shift sits where a phone has `*`, and the switch
/// to [`MULTI_TAP_DIGITS`] where it has `#`.
pub(crate) static MULTI_TAP: &[&[Key]] = &[
    &[
        Key::multi_tap("1", PhoneDigit::One),
        Key::multi_tap("2", PhoneDigit::Two),
        Key::multi_tap("3", PhoneDigit::Three),
        Key::action("", 1.0, KeyCode::Backspace),
    ],
    &[
        Key::multi_tap("4", PhoneDigit::Four),
        Key::multi_tap("5", PhoneDigit::Five),
        Key::multi_tap("6", PhoneDigit::Six),
        Key::action("", 1.0, KeyCode::CursorLeft),
    ],
    &[
        Key::multi_tap("7", PhoneDigit::Seven),
        Key::multi_tap("8", PhoneDigit::Eight),
        Key::multi_tap("9", PhoneDigit::Nine),
        Key::action("", 1.0, KeyCode::CursorRight),
    ],
    &[
        Key::action("", 1.0, KeyCode::Shift),
        Key::multi_tap("0", PhoneDigit::Zero),
        Key::action("123", 1.0, KeyCode::SwitchLayer(LayerId::Symbols)),
        Key::action("", 1.0, KeyCode::Enter),
    ],
];

/// The phone pad's digits, one press each,
/// and `#` back to [`MULTI_TAP`].
pub(crate) static MULTI_TAP_DIGITS: &[&[Key]] = &[
    &[
        Key::char("1", '1'),
        Key::char("2", '2'),
        Key::char("3", '3'),
        Key::action("", 1.0, KeyCode::Backspace),
    ],
    &[
        Key::char("4", '4'),
        Key::char("5", '5'),
        Key::char("6", '6'),
        Key::action("", 1.0, KeyCode::CursorLeft),
    ],
    &[
        Key::char("7", '7'),
        Key::char("8", '8'),
        Key::char("9", '9'),
        Key::action("", 1.0, KeyCode::CursorRight),
    ],
    &[
        Key::char("*", '*'),
        Key::char("0", '0'),
        Key::action("abc", 1.0, KeyCode::SwitchLayer(LayerId::Letters)),
        Key::action("", 1.0, KeyCode::Enter),
    ],
];

// ── Generated layouts from AnySoftKeyboard XML ──────────────────────

include!(concat!(env!("OUT_DIR"), "/layouts_generated.rs"));
