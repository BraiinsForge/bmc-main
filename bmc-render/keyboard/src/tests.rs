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

//! Pure-state unit tests for `KeyboardState`.
//! Taps and the long press are tested through the tree, in `tree::tests`.

use super::*;

fn fresh() -> KeyboardState {
    KeyboardState::for_text("", "Title", "Placeholder")
}

// ── insert_char ────────────────────────────────────────────────────

fn masked_with(text: &str) -> KeyboardState {
    let mut state = KeyboardState::for_password("", "Title", "Placeholder");
    for ch in text.chars() {
        state.insert_char(ch);
    }
    state
}

fn masks(count: usize) -> String {
    MASK.repeat(count)
}

#[test]
fn a_masked_keyboard_prints_no_text_reveal_or_pending_letter() {
    let mut state = masked_with("zq7");
    state.tap_multi(layout::PhoneDigit::Two);
    let printed = format!("{state:?}");
    assert!(
        !printed.contains("zq7") && !printed.contains("'7'") && !printed.contains("MultiTap"),
        "{printed}"
    );
}

#[test]
fn an_unmasked_keyboard_prints_its_text() {
    let mut state = fresh();
    state.insert_char('z');
    assert!(format!("{state:?}").contains("\"z\""));
}

#[test]
fn a_confirmed_result_prints_no_text() {
    let printed = format!("{:?}", KeyboardResult::Confirmed("zq7".to_owned()));
    assert_eq!(printed, "Confirmed(..)");
}

#[test]
fn a_masked_field_masks_each_character_but_the_newest() {
    assert_eq!(masked_with("abc").shown_text(), format!("{}c", masks(2)));
}

#[test]
fn the_newest_character_is_masked_after_its_delay() {
    let mut state = masked_with("abc");
    state.tick(REVEAL_MS - 1);
    let still = state.shown_text().into_owned();
    state.tick(1);
    assert_eq!(
        (still, state.shown_text().into_owned()),
        (format!("{}c", masks(2)), masks(3))
    );
}

#[test]
fn a_caret_move_masks_the_newest_character_at_once() {
    let mut state = masked_with("abc");
    state.cursor_left();
    assert_eq!(state.shown_text(), masks(3));
}

#[test]
fn backspace_leaves_no_character_showing() {
    let mut state = masked_with("abc");
    state.backspace();
    assert_eq!(state.shown_text(), masks(2));
}

#[test]
fn an_unmasked_field_shows_its_text() {
    let mut state = fresh();
    state.insert_char('a');
    assert_eq!(state.shown_text(), "a");
}

#[test]
fn every_caret_place_maps_to_its_mask_and_back() {
    let state = masked_with("ža😀");
    let boundaries: Vec<usize> = state
        .text
        .char_indices()
        .map(|(at, _)| at)
        .chain([state.text.len()])
        .collect();
    let round_trips: Vec<usize> = boundaries
        .iter()
        .map(|&at| state.text_index(state.shown_index(at)))
        .collect();
    assert_eq!(round_trips, boundaries);
}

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
fn backspace_erases_a_character_of_several_code_points_whole() {
    let mut s = KeyboardState::for_text("a👍🏽", "Title", "Placeholder");
    s.backspace();
    assert_eq!(s.text, "a", "not the thumb left without its skin tone");
}

#[test]
fn the_arrows_step_over_a_character_of_several_code_points_whole() {
    let mut s = KeyboardState::for_text("a👍🏽b", "Title", "Placeholder");
    let mut stops = vec![s.cursor];
    while s.cursor_left() {
        stops.push(s.cursor);
    }
    assert_eq!(
        stops,
        [10, 9, 1, 0],
        "no stop between the thumb and its skin tone"
    );
}

#[test]
fn a_masked_field_shows_one_mask_for_a_character_of_several_code_points() {
    let s = KeyboardState::for_password("a👍🏽", "Title", "Placeholder");
    assert_eq!(s.shown_text(), masks(2));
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
    let mut s = KeyboardState::for_text("aé🎹", "Title", "Placeholder");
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
    let mut s = KeyboardState::for_text("ab", "Title", "Placeholder");
    let at_end = s.press(KeyCode::CursorRight, &mut sound::SilentSink);
    s.cursor = 0;
    let at_start = s.press(KeyCode::CursorLeft, &mut sound::SilentSink);
    assert_eq!((at_end, at_start), (Press::Inert, Press::Inert));
}

#[test]
fn typing_mid_text_goes_in_at_the_cursor() {
    let mut s = KeyboardState::for_text("aé🎹", "Title", "Placeholder");
    s.press(KeyCode::CursorLeft, &mut sound::SilentSink);
    s.press(KeyCode::Char('x'), &mut sound::SilentSink);
    assert_eq!((s.text.as_str(), s.cursor), ("aéx🎹", 4));
}

#[test]
fn backspace_mid_text_erases_the_char_before_the_cursor() {
    let mut s = KeyboardState::for_text("aé🎹", "Title", "Placeholder");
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
