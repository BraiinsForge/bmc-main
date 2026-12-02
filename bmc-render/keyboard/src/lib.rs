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

//! Modal on-screen keyboard, built as a node tree the host renders — see [`KeyboardTree`].
//!
//! See `README.md` next to this crate for theming, the layout pipeline,
//! and the device-integration roadmap.

mod icons;
pub mod layout;
pub mod theme;
mod tree;

pub mod sound;

pub use layout::{Key, KeyCode, KeyboardLayout, LayerId};
pub use sound::{AudioSink, KeySound, SoundTag};
pub use theme::{InputStyle, KeyDefaults, KeyOverride, KeyStyle, KeyboardTheme, PopupStyle};
pub use tree::{Applied, KeyboardIcons, KeyboardInput, KeyboardTree, letters_touch_key};

use crate::tree::{FieldDrag, FieldView, KeyRepeat, LongPressState, ReleaseFade, Thumb};

/// How long the blinking cursor stays shown, and then hidden.
const CURSOR_BLINK_MS: u32 = 600;

/// What the in-grid Enter slot is, and so where the keyboard confirms.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EnterBehavior {
    /// The slot is the confirm key, in the confirm style and labelled
    /// [`KeyboardState::confirm_label`], and the bar has no OK beside the field.
    #[default]
    Confirm,
    /// The slot is Return, inserting a newline at the cursor,
    /// and OK in the bar confirms. Suits multi-line text input.
    InsertNewline,
}

/// Persistent state for an active keyboard session.
#[derive(Debug)]
pub struct KeyboardState {
    /// Title shown above the text bar — always visible so the user knows
    /// what they're typing for (e.g. "Wi-Fi Password", "Device Name").
    pub title: String,
    /// Placeholder shown in the text field when empty.
    pub placeholder: String,
    /// Current text buffer.
    pub text: String,
    /// Cursor position (byte offset into `text`).
    pub cursor: usize,
    /// Currently active layout layer.
    pub active_layer: LayerId,
    /// Shift on the letters layer.
    /// Caps lock survives a trip to the symbols
    /// layer, and a one-letter shift does not.
    pub shift: Shift,
    /// The symbols layer's page, back
    /// to the first whenever the layer changes.
    pub symbols_page: SymbolsPage,
    /// Monotonic clock that never resets (ms), timing the double tap,
    /// the release fade, the long press and the cursor's blink.
    monotonic_ms: u32,
    /// When the text last changed, which starts the cursor's blink over, shown.
    cursor_since_ms: u32,
    /// The highlight of the last key tapped, fading out.
    pub(crate) release_fade: Option<ReleaseFade>,
    /// Long-press popup state.
    pub(crate) long_press: LongPressState,
    /// The text field's measured widths and scroll.
    pub(crate) field: FieldView,
    /// A finger on the field, apart from `field`,
    /// so its moves within the tap slop redraw nothing.
    pub(crate) field_drag: Option<FieldDrag>,
    pub(crate) thumb: Option<Thumb>,
    pub(crate) key_repeat: Option<KeyRepeat>,
    /// What the in-grid Enter key does on tap.
    pub enter_behavior: EnterBehavior,
    /// What the confirm key says, such as "Connect".
    pub confirm_label: String,
    /// What the cancel key says, translated by the host.
    pub cancel_label: String,
}

/// What a tap on a key did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Press {
    /// It typed, deleted, or switched shift or the layer.
    Acted,
    /// The confirm key.
    Confirm,
    /// An arrow at its end of the text, which does nothing and stays unlit.
    Inert,
}

/// The letters layer's shift: off, for the next letter, or locked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shift {
    /// Off. `last_tap_ms` is the tap a quick second one would lock with.
    /// Releasing caps lock leaves none, so the next tap starts afresh.
    Off { last_tap_ms: Option<u32> },
    /// On for the next character only, tapped at `tapped_ms`.
    Once { tapped_ms: u32 },
    /// Caps lock: on until the key is tapped again.
    Locked,
}

impl Default for Shift {
    fn default() -> Self {
        Self::Off { last_tap_ms: None }
    }
}

impl Shift {
    /// Two taps closer than this lock the shift.
    const DOUBLE_TAP_MS: u32 = 400;

    /// Whether the letters show shifted, for one letter or locked.
    #[must_use]
    pub fn is_on(self) -> bool {
        !matches!(self, Self::Off { .. })
    }

    /// A tap on the key at `now_ms`.
    ///
    /// Two quick taps lock it, whatever lay between them.
    /// A tap on a locked shift releases it, and any other toggles it.
    #[must_use]
    pub fn tapped(self, now_ms: u32) -> Self {
        match self {
            Self::Locked => Self::default(),
            Self::Once { tapped_ms: last }
            | Self::Off {
                last_tap_ms: Some(last),
            } if now_ms.wrapping_sub(last) < Self::DOUBLE_TAP_MS => Self::Locked,
            Self::Once { .. } => Self::Off {
                last_tap_ms: Some(now_ms),
            },
            Self::Off { .. } => Self::Once { tapped_ms: now_ms },
        }
    }

    /// A one-letter shift is spent, by any character typed or a change of layer.
    /// Its tap still counts towards a double tap.
    #[must_use]
    pub fn spend_once(self) -> Self {
        match self {
            Self::Once { tapped_ms } => Self::Off {
                last_tap_ms: Some(tapped_ms),
            },
            Self::Off { .. } | Self::Locked => self,
        }
    }
}

/// Which of the symbols layer's two pages is up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SymbolsPage {
    /// The page the symbols layer opens on.
    #[default]
    First,
    /// The other one, behind the page key.
    Second,
}

impl SymbolsPage {
    /// The other page, as a tap on the page key turns to.
    #[must_use]
    pub fn turned(self) -> Self {
        match self {
            Self::First => Self::Second,
            Self::Second => Self::First,
        }
    }
}

impl KeyboardState {
    #[must_use]
    pub fn new(initial_text: &str, title: &str, placeholder: &str) -> Self {
        Self {
            title: title.to_owned(),
            placeholder: placeholder.to_owned(),
            cursor: initial_text.len(),
            text: initial_text.to_owned(),
            active_layer: LayerId::Letters,
            shift: Shift::default(),
            symbols_page: SymbolsPage::default(),
            monotonic_ms: 0,
            cursor_since_ms: 0,
            release_fade: None,
            long_press: LongPressState::default(),
            field: FieldView::default(),
            field_drag: None,
            thumb: None,
            key_repeat: None,
            enter_behavior: EnterBehavior::default(),
            confirm_label: "OK".to_owned(),
            cancel_label: "Cancel".to_owned(),
        }
    }

    /// Builder: set the Enter-key behavior on this state.
    #[must_use]
    pub fn with_enter(mut self, behavior: EnterBehavior) -> Self {
        self.enter_behavior = behavior;
        self
    }

    /// Builder: word the confirm key,
    /// "OK" unless a screen names its own action.
    #[must_use]
    pub fn with_confirm_label(mut self, label: &str) -> Self {
        label.clone_into(&mut self.confirm_label);
        self
    }

    /// Builder: word the cancel key,
    /// "Cancel" unless the host translates it.
    #[must_use]
    pub fn with_cancel_label(mut self, label: &str) -> Self {
        label.clone_into(&mut self.cancel_label);
        self
    }

    /// Advance the clock by frame delta. Called once per frame before processing input.
    pub fn tick(&mut self, delta_ms: u32) {
        self.monotonic_ms = self.monotonic_ms.wrapping_add(delta_ms);
    }

    /// Insert a character at the cursor position and advance cursor.
    /// It spends a one-letter shift and hides the thumb, as typing does.
    pub fn insert_char(&mut self, ch: char) {
        self.text.insert(self.cursor, ch);
        self.cursor += ch.len_utf8();
        self.shift = self.shift.spend_once();
        self.cursor_since_ms = self.monotonic_ms;
        self.thumb = None;
    }

    /// Whether the blinking cursor is shown now.
    #[must_use]
    pub(crate) fn cursor_shown(&self) -> bool {
        self.monotonic_ms.wrapping_sub(self.cursor_since_ms) % (2 * CURSOR_BLINK_MS)
            < CURSOR_BLINK_MS
    }

    /// How long until the cursor next shows or hides.
    #[must_use]
    pub(crate) fn cursor_blink_due_in_ms(&self) -> u32 {
        CURSOR_BLINK_MS - self.monotonic_ms.wrapping_sub(self.cursor_since_ms) % CURSOR_BLINK_MS
    }

    /// Delete the character before the cursor (backspace), which hides the thumb.
    pub fn backspace(&mut self) {
        self.thumb = None;
        if self.cursor > 0 {
            // Find the previous char boundary
            // cursor is always on a char boundary (maintained by insert_char)
            #[expect(clippy::string_slice, reason = "cursor tracks char boundaries")]
            let prev = self.text[..self.cursor]
                .char_indices()
                .next_back()
                .map_or(0, |(i, _)| i);
            self.text.drain(prev..self.cursor);
            self.cursor = prev;
            self.cursor_since_ms = self.monotonic_ms;
        }
    }

    /// Put the cursor at the char boundary `at`, shown.
    pub(crate) fn place_cursor(&mut self, at: usize) {
        debug_assert!(
            self.text.is_char_boundary(at),
            "BUG: the cursor goes on a char boundary"
        );
        self.cursor = at;
        self.cursor_since_ms = self.monotonic_ms;
    }

    /// Move the cursor one character back;
    /// `false` at the start of the text.
    pub fn cursor_left(&mut self) -> bool {
        #[expect(clippy::string_slice, reason = "cursor tracks char boundaries")]
        let Some((before, _)) = self.text[..self.cursor].char_indices().next_back() else {
            return false;
        };
        self.cursor = before;
        self.cursor_since_ms = self.monotonic_ms;
        true
    }

    /// Move the cursor one character on;
    /// `false` at the end of the text.
    pub fn cursor_right(&mut self) -> bool {
        #[expect(clippy::string_slice, reason = "cursor tracks char boundaries")]
        let Some(next) = self.text[self.cursor..].chars().next() else {
            return false;
        };
        self.cursor += next.len_utf8();
        self.cursor_since_ms = self.monotonic_ms;
        true
    }

    /// Act on a tap of the key `code` and play its sound.
    pub(crate) fn press(&mut self, code: KeyCode, audio: &mut dyn AudioSink) -> Press {
        let sound = match code {
            KeyCode::Char(ch) => {
                self.insert_char(ch);
                KeySound::Standard
            }
            KeyCode::Backspace => {
                self.backspace();
                KeySound::Delete
            }
            KeyCode::Space => {
                self.insert_char(' ');
                KeySound::Spacebar
            }
            KeyCode::CursorLeft if self.cursor_left() => KeySound::Standard,
            KeyCode::CursorRight if self.cursor_right() => KeySound::Standard,
            KeyCode::CursorLeft | KeyCode::CursorRight => return Press::Inert,
            KeyCode::Enter => match self.enter_behavior {
                EnterBehavior::InsertNewline => {
                    self.insert_char('\n');
                    KeySound::Return
                }
                EnterBehavior::Confirm => {
                    sound::play(audio, KeySound::Return);
                    return Press::Confirm;
                }
            },
            KeyCode::Shift => {
                self.shift = self.shift.tapped(self.monotonic_ms);
                KeySound::Standard
            }
            KeyCode::TurnSymbolsPage => {
                self.symbols_page = self.symbols_page.turned();
                KeySound::Standard
            }
            KeyCode::SwitchLayer(layer) => {
                self.active_layer = layer;
                self.symbols_page = SymbolsPage::First;
                self.shift = self.shift.spend_once();
                KeySound::Standard
            }
        };
        sound::play(audio, sound);
        Press::Acted
    }

    /// The rows `layout` shows: letters as shift
    /// leaves them, symbols on their page.
    #[must_use]
    pub fn active_rows<'l>(&self, layout: &'l KeyboardLayout) -> &'l [&'l [Key]] {
        let second = match self.active_layer {
            LayerId::Letters => self.shift.is_on(),
            LayerId::Symbols => self.symbols_page == SymbolsPage::Second,
        };
        layout.active_rows(self.active_layer, second)
    }
}

/// Result of a keyboard render frame.
#[derive(Debug)]
pub enum KeyboardResult {
    /// Still editing — no action taken.
    Editing,
    /// User confirmed input with the current text.
    Confirmed(String),
    /// User cancelled input.
    Cancelled,
}

#[cfg(test)]
mod tests {
    //! Pure-state unit tests for `KeyboardState`.
    //! Taps and the long press are tested through the tree, in `tree::tests`.

    use super::*;

    fn fresh() -> KeyboardState {
        KeyboardState::new("", "Title", "Placeholder")
    }

    // ── insert_char ────────────────────────────────────────────────────

    #[test]
    fn insert_char_appends_ascii_and_advances_cursor() {
        let mut s = fresh();
        s.insert_char('a');
        s.insert_char('b');
        s.insert_char('c');
        assert_eq!(s.text, "abc");
        assert_eq!(s.cursor, 3);
    }

    #[test]
    fn insert_char_multi_byte_utf8_advances_by_byte_len() {
        let mut s = fresh();
        s.insert_char('é'); // 2 bytes in UTF-8
        assert_eq!(s.text, "é");
        assert_eq!(s.cursor, 2);
    }

    #[test]
    fn insert_char_emoji_advances_by_full_byte_len() {
        let mut s = fresh();
        s.insert_char('🎹'); // 4 bytes in UTF-8
        assert_eq!(s.text, "🎹");
        assert_eq!(s.cursor, 4);
    }

    #[test]
    fn a_letter_spends_a_one_letter_shift_but_keeps_its_tap() {
        let mut s = fresh();
        s.shift = Shift::Once { tapped_ms: 0 };
        s.insert_char('A');
        assert_eq!(
            s.shift,
            Shift::Off {
                last_tap_ms: Some(0)
            },
            "the shift ends, and its tap still counts towards a double tap"
        );
    }

    #[test]
    fn a_letter_leaves_caps_lock_on() {
        let mut s = fresh();
        s.shift = Shift::Locked;
        s.insert_char('A');
        assert_eq!(s.shift, Shift::Locked);
    }

    #[test]
    fn the_symbols_open_on_their_first_page_whichever_was_left_up() {
        let mut s = fresh();
        s.active_layer = LayerId::Symbols;
        s.symbols_page = SymbolsPage::Second;

        s.press(
            KeyCode::SwitchLayer(LayerId::Letters),
            &mut sound::SilentSink,
        );
        s.press(
            KeyCode::SwitchLayer(LayerId::Symbols),
            &mut sound::SilentSink,
        );
        assert_eq!(s.symbols_page, SymbolsPage::First);
    }

    #[test]
    fn the_page_key_turns_the_symbols_to_their_second_page_and_back() {
        let layout = layout::ALL_LAYOUTS[0];
        let mut s = fresh();
        s.press(
            KeyCode::SwitchLayer(LayerId::Symbols),
            &mut sound::SilentSink,
        );

        s.press(KeyCode::TurnSymbolsPage, &mut sound::SilentSink);
        assert!(
            std::ptr::eq(s.active_rows(layout), layout.symbols_second),
            "the page key shows the second page"
        );

        s.press(KeyCode::TurnSymbolsPage, &mut sound::SilentSink);
        assert!(
            std::ptr::eq(s.active_rows(layout), layout.symbols),
            "and again the first"
        );
    }

    #[test]
    fn a_one_letter_shift_shows_the_shifted_letters() {
        let layout = layout::ALL_LAYOUTS[0];
        let mut s = fresh();

        s.press(KeyCode::Shift, &mut sound::SilentSink);
        assert!(std::ptr::eq(s.active_rows(layout), layout.letters_shifted));
    }

    #[test]
    fn a_trip_to_the_symbols_spends_a_one_letter_shift() {
        let layout = layout::ALL_LAYOUTS[0];
        let mut s = fresh();
        s.shift = Shift::Once { tapped_ms: 0 };

        s.press(
            KeyCode::SwitchLayer(LayerId::Symbols),
            &mut sound::SilentSink,
        );
        s.press(
            KeyCode::SwitchLayer(LayerId::Letters),
            &mut sound::SilentSink,
        );
        assert!(
            std::ptr::eq(s.active_rows(layout), layout.letters),
            "the letters come back unshifted"
        );
        assert_eq!(
            s.shift,
            Shift::Off {
                last_tap_ms: Some(0)
            },
            "the spent shift's tap still counts towards a double tap"
        );
    }

    #[test]
    fn caps_lock_waits_on_the_letters_while_the_symbols_open_on_their_first_page() {
        let layout = layout::ALL_LAYOUTS[0];
        let mut s = fresh();
        s.shift = Shift::Locked;

        s.press(
            KeyCode::SwitchLayer(LayerId::Symbols),
            &mut sound::SilentSink,
        );
        assert!(
            std::ptr::eq(s.active_rows(layout), layout.symbols),
            "caps lock must not turn the symbols page"
        );

        s.press(KeyCode::TurnSymbolsPage, &mut sound::SilentSink);
        assert!(
            std::ptr::eq(s.active_rows(layout), layout.symbols_second),
            "the page key works under caps lock"
        );
        assert_eq!(
            s.shift,
            Shift::Locked,
            "turning the page leaves caps lock on"
        );

        s.press(
            KeyCode::SwitchLayer(LayerId::Letters),
            &mut sound::SilentSink,
        );
        assert!(
            std::ptr::eq(s.active_rows(layout), layout.letters_shifted),
            "back on the letters, caps lock is still on"
        );
    }

    // ── backspace ──────────────────────────────────────────────────────

    #[test]
    fn backspace_removes_last_ascii_char() {
        let mut s = fresh();
        s.insert_char('a');
        s.insert_char('b');
        s.backspace();
        assert_eq!(s.text, "a");
        assert_eq!(s.cursor, 1);
    }

    #[test]
    fn backspace_round_trips_multi_byte_utf8() {
        let mut s = fresh();
        s.insert_char('é');
        s.backspace();
        assert_eq!(s.text, "");
        assert_eq!(s.cursor, 0);
    }

    #[test]
    fn backspace_at_cursor_zero_is_noop() {
        let mut s = fresh();
        s.backspace();
        assert_eq!(s.text, "");
        assert_eq!(s.cursor, 0);
    }

    // ── cursor movement and editing mid-text ───────────────────────────

    #[test]
    fn the_arrows_step_over_whole_multi_byte_chars() {
        let mut s = KeyboardState::new("aé🎹", "Title", "Placeholder");
        let mut stops = vec![s.cursor];
        while s.cursor_left() {
            stops.push(s.cursor);
        }
        while s.cursor_right() {
            stops.push(s.cursor);
        }
        assert_eq!(stops, [7, 3, 1, 0, 1, 3, 7], "one char boundary per tap");
    }

    #[test]
    fn an_arrow_at_its_end_of_the_text_is_inert() {
        let mut s = KeyboardState::new("ab", "Title", "Placeholder");
        let at_end = s.press(KeyCode::CursorRight, &mut sound::SilentSink);
        s.cursor = 0;
        let at_start = s.press(KeyCode::CursorLeft, &mut sound::SilentSink);
        assert_eq!((at_end, at_start), (Press::Inert, Press::Inert));
    }

    #[test]
    fn typing_mid_text_goes_in_at_the_cursor() {
        let mut s = KeyboardState::new("aé🎹", "Title", "Placeholder");
        s.press(KeyCode::CursorLeft, &mut sound::SilentSink);
        s.press(KeyCode::Char('x'), &mut sound::SilentSink);
        assert_eq!((s.text.as_str(), s.cursor), ("aéx🎹", 4));
    }

    #[test]
    fn backspace_mid_text_erases_the_char_before_the_cursor() {
        let mut s = KeyboardState::new("aé🎹", "Title", "Placeholder");
        s.press(KeyCode::CursorLeft, &mut sound::SilentSink);
        s.press(KeyCode::Backspace, &mut sound::SilentSink);
        assert_eq!((s.text.as_str(), s.cursor), ("a🎹", 1));
    }

    // ── shift state machine ────────────────────────────────────────────

    #[test]
    fn a_first_tap_shifts_the_next_letter() {
        assert_eq!(Shift::default().tapped(0), Shift::Once { tapped_ms: 0 });
    }

    #[test]
    fn a_second_tap_inside_the_window_locks() {
        let once = Shift::default().tapped(0);
        assert_eq!(once.tapped(Shift::DOUBLE_TAP_MS - 1), Shift::Locked);
    }

    #[test]
    fn a_slow_second_tap_turns_shift_off() {
        let once = Shift::default().tapped(0);
        // Exactly at the boundary counts as out of the window.
        assert_eq!(
            once.tapped(Shift::DOUBLE_TAP_MS),
            Shift::Off {
                last_tap_ms: Some(Shift::DOUBLE_TAP_MS)
            }
        );
    }

    #[test]
    fn a_quick_tap_after_turning_shift_off_still_locks() {
        let off = Shift::default().tapped(0).tapped(Shift::DOUBLE_TAP_MS);
        assert_eq!(
            off.tapped(Shift::DOUBLE_TAP_MS + 1),
            Shift::Locked,
            "two quick taps lock whatever lay between them"
        );
    }

    #[test]
    fn a_tap_releases_caps_lock() {
        assert_eq!(Shift::Locked.tapped(0), Shift::default());
    }

    // ── tick + clock wrap ─────────────────────────────────────────────

    #[test]
    fn tick_advances_the_clock() {
        let mut s = fresh();
        s.tick(50);
        assert_eq!(s.monotonic_ms, 50);
    }

    #[test]
    fn a_double_tap_on_the_shift_key_locks_across_the_clock_wrap() {
        // The second tap lands after the keyboard's clock wraps past zero.
        let mut s = fresh();
        s.monotonic_ms = u32::MAX - 100;
        s.press(KeyCode::Shift, &mut sound::SilentSink);
        s.tick(200);
        s.press(KeyCode::Shift, &mut sound::SilentSink);
        assert_eq!(
            s.shift,
            Shift::Locked,
            "elapsed across the wrap must register as a small positive interval"
        );
    }

    // ── builder ───────────────────────────────────────────────────────

    #[test]
    fn with_enter_sets_behavior() {
        let s = KeyboardState::new("", "T", "P").with_enter(EnterBehavior::Confirm);
        assert_eq!(s.enter_behavior, EnterBehavior::Confirm);
    }
}
