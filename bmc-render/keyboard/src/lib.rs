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
//! See `README.md` next to this crate for its use, theming and the layout pipeline.

mod icons;
pub mod layout;
pub mod theme;
mod tree;

pub mod sound;

pub use layout::{Key, KeyCode, KeyboardLayout, LayerId};
pub use sound::{AudioSink, KeySound, SoundTag};
pub use theme::{InputStyle, KeyDefaults, KeyOverride, KeyStyle, KeyboardTheme, PopupStyle};
pub use tree::{
    Applied, KeySet, KeyboardIcons, KeyboardInput, KeyboardTree, letters_touch_key,
    multi_tap_touch_key, number_pad_touch_key,
};

use std::time::Instant;

use unicode_segmentation::UnicodeSegmentation;

use crate::tree::{FieldDrag, FieldView, KeyRepeat, LongPressState, ReleaseFade, Thumb};

/// How long the blinking cursor stays shown, and then hidden.
const CURSOR_BLINK_MS: u32 = 600;

/// How long a masked field shows the character just typed,
/// as Android's password fields do.
pub(crate) const REVEAL_MS: u32 = 1_500;

/// What a masked field shows for each character.
pub const MASK: &str = bmc_render::ui::typography::BLACK_STAR;

/// What the in-grid Enter slot is, and so where the keyboard confirms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EnterBehavior {
    /// The slot is the confirm key, in the confirm style and labelled
    /// [`KeyboardState::confirm_label`], and the bar has no OK beside the field.
    Confirm,
    /// The slot is Return, inserting a newline at the cursor,
    /// and OK in the bar confirms.
    InsertNewline,
}

/// What a keyboard types, fixed by the constructor that made it,
/// so no host can ask for a combination that makes no sense.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Text,
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "held back until the field draws its lines")
    )]
    MultilineText,
    Password,
    Number,
    Pin,
}

impl Kind {
    pub(crate) const fn enter(self) -> EnterBehavior {
        match self {
            Self::Text | Self::Password | Self::Number | Self::Pin => EnterBehavior::Confirm,
            Self::MultilineText => EnterBehavior::InsertNewline,
        }
    }

    pub(crate) const fn masked(self) -> bool {
        match self {
            Self::Password | Self::Pin => true,
            Self::Text | Self::MultilineText | Self::Number => false,
        }
    }

    pub(crate) const fn on_number_pad(self) -> bool {
        match self {
            Self::Number | Self::Pin => true,
            Self::Text | Self::MultilineText | Self::Password => false,
        }
    }
}

/// Persistent state for an active keyboard session.
pub struct KeyboardState {
    /// Title shown above the text bar — always visible so the user knows
    /// what they're typing for (e.g. "Wi-Fi Password", "Device Name").
    pub title: String,
    /// Placeholder shown in the text field when empty.
    pub placeholder: String,
    /// Current text buffer.
    pub(crate) text: String,
    /// Cursor position (byte offset into `text`).
    pub(crate) cursor: usize,
    /// Currently active layout layer.
    pub(crate) active_layer: LayerId,
    /// Shift on the letters layer.
    /// Caps lock survives a trip to the symbols
    /// layer, and a one-letter shift does not.
    pub(crate) shift: Shift,
    /// The symbols layer's page, back
    /// to the first whenever the layer changes.
    pub(crate) symbols_page: SymbolsPage,
    /// Monotonic clock that never resets (ms), timing the double tap,
    /// the release fade, the long press and the cursor's blink.
    monotonic_ms: u32,
    /// When [`KeyboardTree::apply_at`] last ran, which advances `monotonic_ms` from here.
    pub(crate) last_frame: Option<Instant>,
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
    pub(crate) kind: Kind,
    /// What the confirm key says, such as "Connect".
    pub confirm_label: String,
    pub confirm_rule: ConfirmRule,
    /// What the cancel key says, translated by the host.
    pub cancel_label: String,
    /// The character a masked field shows
    /// for a moment after it is typed.
    pub(crate) reveal: Option<Reveal>,
    pub(crate) show_button: ShowButton,
    /// The phone pad letter still waiting for its key's next press.
    pub(crate) multi_tap: Option<MultiTap>,
}

/// What a masked field's show button has the field do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShowButton {
    Masking,
    /// The owner asked to see the text in full.
    Showing,
}

impl ShowButton {
    pub(crate) fn toggled(self) -> Self {
        match self {
            Self::Masking => Self::Showing,
            Self::Showing => Self::Masking,
        }
    }
}

/// When the confirm key confirms.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ConfirmRule {
    #[default]
    Any,
    /// Only once something is typed, as a secured network's password needs.
    /// Until then the key does nothing and wears the plain keys' colours.
    NeedsText,
}

/// Prints the text only for a kind that does not mask it, and never the
/// character a masked field shows a moment or the phone pad letter pending.
impl std::fmt::Debug for KeyboardState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut out = f.debug_struct("KeyboardState");
        out.field("kind", &self.kind).field("title", &self.title);
        if !self.kind.masked() {
            out.field("text", &self.text);
        }
        out.field("cursor", &self.cursor)
            .field("active_layer", &self.active_layer)
            .field("shift", &self.shift)
            .finish_non_exhaustive()
    }
}

/// A masked field's character just typed, at byte `at` of the text.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Reveal {
    at: usize,
    ch: char,
    typed_ms: u32,
}

impl Reveal {
    pub(crate) fn hides_in_ms(self, now_ms: u32) -> u32 {
        remaining_ms(REVEAL_MS, self.typed_ms, now_ms)
    }
}

/// Without the character, a password's.
impl std::fmt::Debug for Reveal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reveal")
            .field("at", &self.at)
            .field("typed_ms", &self.typed_ms)
            .finish_non_exhaustive()
    }
}

/// What is left at `now_ms` of `total_ms` counted from `since_ms`, on the wrapping clock.
pub(crate) fn remaining_ms(total_ms: u32, since_ms: u32, now_ms: u32) -> u32 {
    total_ms.saturating_sub(now_ms.wrapping_sub(since_ms))
}

/// How long a phone pad key waits for its next press
/// before the letter it shows is typed for good.
///
/// Nokia's phones commit after 1.5 s, and an arrow press
/// at once, as the arrows do here:
/// <https://www.yorku.ca/mack/uist01.html>, <https://www.yorku.ca/mack/chapter5.html>.
/// A multi-tap patent names about 1.5 s as the usual setting:
/// <https://patents.google.com/patent/US6744422>.
pub(crate) const MULTI_TAP_MS: u32 = 1_500;

/// A phone pad letter shown at byte `at` of the text,
/// which a quick press of the same key turns to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MultiTap {
    digit: layout::PhoneDigit,
    step: usize,
    pub(crate) at: usize,
    // Shift as the first press found it,
    // which casts every letter of the cycle.
    case: Case,
    pressed_ms: u32,
}

impl MultiTap {
    pub(crate) fn commits_in_ms(self, now_ms: u32) -> u32 {
        remaining_ms(MULTI_TAP_MS, self.pressed_ms, now_ms)
    }

    pub(crate) fn digit(self) -> layout::PhoneDigit {
        self.digit
    }

    /// The case the key's cycle types in, as Shift was at its first press.
    pub(crate) fn case(self) -> Case {
        self.case
    }

    /// The key's whole cycle as it types, and which of it is shown.
    pub(crate) fn cycle(self) -> (String, usize) {
        let cycle = self
            .digit
            .cycle()
            .chars()
            .map(|ch| cased(ch, self.case))
            .collect();
        (cycle, self.step)
    }
}

/// The case a phone pad key's letters are typed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Case {
    Lower,
    Upper,
}

impl Case {
    /// Capitals while `shift` is on.
    pub(crate) fn of(shift: Shift) -> Self {
        if shift.is_on() {
            Self::Upper
        } else {
            Self::Lower
        }
    }
}

pub(crate) fn cased(ch: char, case: Case) -> char {
    match case {
        Case::Lower => ch,
        Case::Upper => ch.to_uppercase().next().unwrap_or(ch),
    }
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
pub(crate) enum Shift {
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
    pub(crate) fn is_on(self) -> bool {
        !matches!(self, Self::Off { .. })
    }

    /// A tap on the key at `now_ms`.
    ///
    /// Two quick taps lock it, whatever lay between them.
    /// A tap on a locked shift releases it, and any other toggles it.
    #[must_use]
    pub(crate) fn tapped(self, now_ms: u32) -> Self {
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
    pub(crate) fn spend_once(self) -> Self {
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
pub(crate) enum SymbolsPage {
    /// The page the symbols layer opens on.
    #[default]
    First,
    /// The other one, behind the page key.
    Second,
}

impl SymbolsPage {
    /// The other page, as a tap on the page key turns to.
    #[must_use]
    pub(crate) fn turned(self) -> Self {
        match self {
            Self::First => Self::Second,
            Self::Second => Self::First,
        }
    }
}

impl KeyboardState {
    /// A keyboard for one line of text, confirmed from the Enter slot.
    #[must_use]
    pub fn for_text(initial_text: &str, title: &str, placeholder: &str) -> Self {
        Self::new(Kind::Text, initial_text, title, placeholder)
    }

    /// A keyboard for text over several lines:
    /// the Enter slot types a newline, and OK in the bar confirms.
    ///
    /// Only the crate's tests can make one: the field draws its text as one line
    /// scrolled sideways, so a newline never starts a new line. Offering the kind
    /// takes a field that wraps, scrolls down and moves the cursor between lines.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn for_multiline_text(initial_text: &str, title: &str, placeholder: &str) -> Self {
        Self::new(Kind::MultilineText, initial_text, title, placeholder)
    }

    /// A keyboard for a password, confirmed from the Enter slot.
    /// The field shows a [`MASK`] for each character
    /// but the one just typed, for a moment.
    #[must_use]
    pub fn for_password(initial_text: &str, title: &str, placeholder: &str) -> Self {
        Self::new(Kind::Password, initial_text, title, placeholder)
    }

    /// A keyboard for a number, typed on the [`layout::NUMBER_PAD`]
    /// and confirmed from its Enter key.
    #[must_use]
    pub fn for_number(initial_text: &str, title: &str, placeholder: &str) -> Self {
        Self::new(Kind::Number, initial_text, title, placeholder)
    }

    /// A keyboard for a PIN: a number, masked as a password is.
    #[must_use]
    pub fn for_pin(initial_text: &str, title: &str, placeholder: &str) -> Self {
        Self::new(Kind::Pin, initial_text, title, placeholder)
    }

    fn new(kind: Kind, initial_text: &str, title: &str, placeholder: &str) -> Self {
        Self {
            title: title.to_owned(),
            placeholder: placeholder.to_owned(),
            cursor: initial_text.len(),
            text: initial_text.to_owned(),
            active_layer: LayerId::Letters,
            shift: Shift::default(),
            symbols_page: SymbolsPage::default(),
            monotonic_ms: 0,
            last_frame: None,
            cursor_since_ms: 0,
            release_fade: None,
            long_press: LongPressState::default(),
            field: FieldView::default(),
            field_drag: None,
            thumb: None,
            key_repeat: None,
            kind,
            confirm_label: "OK".to_owned(),
            confirm_rule: ConfirmRule::Any,
            cancel_label: "Cancel".to_owned(),
            reveal: None,
            show_button: ShowButton::Masking,
            multi_tap: None,
        }
    }

    pub(crate) fn can_confirm(&self) -> bool {
        match self.confirm_rule {
            ConfirmRule::Any => true,
            ConfirmRule::NeedsText => !self.text.is_empty(),
        }
    }

    /// Whether the field shows masks now: masked by
    /// its kind, and not shown in full by the show button.
    pub(crate) fn masking(&self) -> bool {
        self.kind.masked() && self.show_button == ShowButton::Masking
    }

    /// Whether a phone pad letter still waits for
    /// its key's next press, not yet typed for good.
    #[must_use]
    pub fn letter_pending(&self) -> bool {
        self.multi_tap.is_some()
    }

    /// The text as the field shows it: itself, or masked, a [`MASK`]
    /// per character but the one just typed while it still shows
    /// and a phone pad letter still waiting for its key's next press.
    #[must_use]
    pub fn shown_text(&self) -> std::borrow::Cow<'_, str> {
        if !self.masking() {
            return std::borrow::Cow::Borrowed(&self.text);
        }
        let revealed = self
            .reveal
            .filter(|reveal| reveal.hides_in_ms(self.monotonic_ms) > 0)
            .map(|reveal| reveal.at);
        let pending = self.multi_tap.map(|tap| tap.at);
        std::borrow::Cow::Owned(
            self.text
                .grapheme_indices(true)
                .map(|(at, character)| {
                    if Some(at) == revealed || Some(at) == pending {
                        character
                    } else {
                        MASK
                    }
                })
                .collect(),
        )
    }

    /// The byte in [`Self::shown_text`]
    /// that byte `at` of the text shows as.
    ///
    /// Both hold the same characters in the same order,
    /// so it is the same character count in.
    #[must_use]
    pub(crate) fn shown_index(&self, at: usize) -> usize {
        #[expect(clippy::string_slice, reason = "`at` is on a char boundary")]
        let count = self.text[..at].graphemes(true).count();
        byte_of_character(&self.shown_text(), count)
    }

    /// The byte of the text that byte `shown_at`
    /// of [`Self::shown_text`] shows.
    #[must_use]
    pub(crate) fn text_index(&self, shown_at: usize) -> usize {
        let shown = self.shown_text();
        #[expect(clippy::string_slice, reason = "`shown_at` is on a char boundary")]
        let count = shown[..shown_at].graphemes(true).count();
        byte_of_character(&self.text, count)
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

    /// The text typed so far.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Replace the text, with the cursor after it, as though it had been typed.
    pub fn set_text(&mut self, text: &str) {
        text.clone_into(&mut self.text);
        self.place_cursor(self.text.len());
    }

    /// Advance the clock by frame delta.
    pub(crate) fn tick(&mut self, delta_ms: u32) {
        self.monotonic_ms = self.monotonic_ms.wrapping_add(delta_ms);
    }

    /// Insert a character at the cursor position and advance cursor.
    /// It spends a one-letter shift and hides the thumb, as typing does.
    pub(crate) fn insert_char(&mut self, ch: char) {
        self.multi_tap = None;
        self.reveal = self.masking().then_some(Reveal {
            at: self.cursor,
            ch,
            typed_ms: self.monotonic_ms,
        });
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
    pub(crate) fn backspace(&mut self) {
        self.thumb = None;
        self.reveal = None;
        self.multi_tap = None;
        if self.cursor > 0 {
            #[expect(clippy::string_slice, reason = "cursor tracks char boundaries")]
            let prev = self.text[..self.cursor]
                .grapheme_indices(true)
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
        self.reveal = None;
        self.multi_tap = None;
    }

    /// Type the next letter of the phone pad key `digit`: on a quick press
    /// of the key that showed the last one, in its place, else after it.
    fn tap_multi(&mut self, digit: layout::PhoneDigit) {
        let cycle: Vec<char> = digit.cycle().chars().collect();
        let now = self.monotonic_ms;
        match self.multi_tap {
            Some(tap) if tap.digit == digit && tap.commits_in_ms(now) > 0 => {
                let step = (tap.step + 1) % cycle.len();
                let ch = cased(cycle[step], tap.case);
                let shown = cased(cycle[tap.step], tap.case);
                let mut utf8 = [0; 4];
                self.text
                    .replace_range(tap.at..tap.at + shown.len_utf8(), ch.encode_utf8(&mut utf8));
                self.cursor = tap.at + ch.len_utf8();
                self.cursor_since_ms = now;
                self.reveal = self.masking().then_some(Reveal {
                    at: tap.at,
                    ch,
                    typed_ms: now,
                });
                self.multi_tap = Some(MultiTap {
                    step,
                    pressed_ms: now,
                    ..tap
                });
            }
            Some(_) | None => {
                let case = Case::of(self.shift);
                let at = self.cursor;
                self.insert_char(cased(cycle[0], case));
                self.multi_tap = Some(MultiTap {
                    digit,
                    step: 0,
                    at,
                    case,
                    pressed_ms: now,
                });
            }
        }
    }

    /// Type the shown phone pad letter for good once its key has waited out
    /// [`MULTI_TAP_MS`], revealed for a moment as a typed letter is.
    ///
    /// Whether it did.
    pub(crate) fn commit_due_multi_tap(&mut self) -> bool {
        let Some(tap) = self
            .multi_tap
            .filter(|tap| tap.commits_in_ms(self.monotonic_ms) == 0)
        else {
            return false;
        };
        self.multi_tap = None;
        let typed = self.text.get(tap.at..).and_then(|rest| rest.chars().next());
        self.reveal = typed.filter(|_| self.masking()).map(|ch| Reveal {
            at: tap.at,
            ch,
            typed_ms: self.monotonic_ms,
        });
        true
    }

    /// Move the cursor one character back;
    /// `false` at the start of the text.
    pub(crate) fn cursor_left(&mut self) -> bool {
        #[expect(clippy::string_slice, reason = "cursor tracks char boundaries")]
        let Some((before, _)) = self.text[..self.cursor].grapheme_indices(true).next_back() else {
            return false;
        };
        self.cursor = before;
        self.cursor_since_ms = self.monotonic_ms;
        self.reveal = None;
        self.multi_tap = None;
        true
    }

    /// Move the cursor one character on;
    /// `false` at the end of the text.
    pub(crate) fn cursor_right(&mut self) -> bool {
        #[expect(clippy::string_slice, reason = "cursor tracks char boundaries")]
        let Some(next) = self.text[self.cursor..].graphemes(true).next() else {
            return false;
        };
        self.cursor += next.len();
        self.cursor_since_ms = self.monotonic_ms;
        self.reveal = None;
        self.multi_tap = None;
        true
    }

    /// Act on a tap of the key `code` and play its sound.
    pub(crate) fn press(&mut self, code: KeyCode, audio: &mut dyn AudioSink) -> Press {
        // Any other key types the shown phone pad letter
        // for good, an arrow at its end of the text included.
        if !matches!(code, KeyCode::MultiTap(_)) {
            self.multi_tap = None;
        }
        let sound = match code {
            KeyCode::MultiTap(digit) => {
                self.tap_multi(digit);
                KeySound::Standard
            }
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
            KeyCode::Enter => match self.kind.enter() {
                EnterBehavior::InsertNewline => {
                    self.insert_char('\n');
                    KeySound::Return
                }
                EnterBehavior::Confirm if self.can_confirm() => {
                    sound::play(audio, KeySound::Return);
                    return Press::Confirm;
                }
                EnterBehavior::Confirm => return Press::Inert,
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
    /// leaves them, symbols on their page, or the number pad.
    #[must_use]
    pub(crate) fn active_rows<'l>(&self, layout: &'l KeyboardLayout) -> &'l [&'l [Key]] {
        if self.kind.on_number_pad() {
            return layout::NUMBER_PAD;
        }
        let second = match self.active_layer {
            LayerId::Letters => self.shift.is_on(),
            LayerId::Symbols => self.symbols_page == SymbolsPage::Second,
        };
        layout.active_rows(self.active_layer, second)
    }
}

/// The byte the character `count` characters
/// into `text` starts at, or its end.
fn byte_of_character(text: &str, count: usize) -> usize {
    text.grapheme_indices(true)
        .nth(count)
        .map_or(text.len(), |(at, _)| at)
}

/// Result of a keyboard render frame.
pub enum KeyboardResult {
    /// Still editing — no action taken.
    Editing,
    /// User confirmed input with the current text.
    Confirmed(String),
    /// User cancelled input.
    Cancelled,
}

/// Without the confirmed text, which may be a password.
impl std::fmt::Debug for KeyboardResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Editing => f.write_str("Editing"),
            Self::Confirmed(_) => f.write_str("Confirmed(..)"),
            Self::Cancelled => f.write_str("Cancelled"),
        }
    }
}

#[cfg(test)]
mod tests;
