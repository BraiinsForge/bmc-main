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

//! The multi-tap phone pad a small screen gets, and the bars it raises.

use super::*;

/// The phone pad on the BMM101's panel.
fn phone() -> KeyboardTree<'static> {
    KeyboardTree {
        key_set: KeySet::MultiTap,
        width: 480.0,
        height: 320.0,
        ..keyboard()
    }
}

fn phone_key(code: KeyCode) -> String {
    multi_tap_touch_key(|on_key| on_key == code).expect("BUG: the phone pad has the key")
}

fn phone_digit(digit: char) -> KeyCode {
    KeyCode::MultiTap(PhoneDigit::from_char(digit).expect("BUG: the tests name digit keys"))
}

/// Press the phone pad key of `digit` `times` times in quick succession.
fn press_phone(state: &mut KeyboardState, digit: char, times: usize) {
    for _ in 0..times {
        apply_on(&phone(), state, tapped(&phone_key(phone_digit(digit))));
    }
}

/// Let `ms` pass with no touch.
fn wait(state: &mut KeyboardState, ms: u32) -> Applied {
    RENDERER.with_borrow_mut(|renderer| {
        phone().apply(
            state,
            KeyboardInput::default(),
            ms,
            &mut SilentSink,
            renderer,
        )
    })
}

#[test]
fn repeated_presses_of_a_phone_key_turn_its_letter() {
    let mut state = state();
    press_phone(&mut state, '6', 2);
    assert_eq!(state.text, "n");
}

#[test]
fn past_its_digit_a_phone_key_starts_its_letters_over() {
    let mut state = state();
    press_phone(&mut state, '2', 5);
    assert_eq!(state.text, "a", "a, b, c, 2, then a again");
}

#[test]
fn a_pause_types_the_letter_and_the_next_press_starts_another() {
    let mut state = state();
    press_phone(&mut state, '6', 2);
    let committed = wait(&mut state, MULTI_TAP_MS).redraw;
    press_phone(&mut state, '6', 3);
    assert_eq!(
        (committed, state.text.as_str()),
        (true, "no"),
        "the letter's box goes when it is typed for good"
    );
}

#[test]
fn another_phone_key_types_the_shown_letter_for_good() {
    let mut state = state();
    press_phone(&mut state, '6', 1);
    press_phone(&mut state, '3', 1);
    assert_eq!(state.text, "md");
}

#[test]
fn shift_capitalises_every_turn_of_a_phone_letter_and_only_that_letter() {
    let mut state = state();
    apply_on(&phone(), &mut state, tapped(&phone_key(KeyCode::Shift)));
    press_phone(&mut state, '2', 2);
    press_phone(&mut state, '3', 1);
    assert_eq!(state.text, "Bd");
}

#[test]
fn a_long_press_on_1_offers_the_punctuation_the_phone_pad_has_no_other_way_to_type() {
    let mut state = state();
    let one = phone_key(phone_digit('1'));
    hold_until_bar(&phone(), &mut state, &one);
    let super::LongPressState::Active { popup, .. } = &state.long_press else {
        panic!(
            "a hold past the threshold raises the bar: {:?}",
            state.long_press
        );
    };
    let in_cycle_or_on_digits = |ch: char| PhoneDigit::One.cycle().contains(ch) || ch == '*';
    let missing: String = ('!'..='~')
        .filter(char::is_ascii_punctuation)
        .filter(|&ch| !in_cycle_or_on_digits(ch) && !popup.contains(ch))
        .collect();
    assert!(missing.is_empty(), "no other key types {missing}");
}

#[test]
fn a_slide_onto_a_symbol_of_1s_bar_types_it() {
    let mut state = state();
    let one = phone_key(phone_digit('1'));
    hold_until_bar(&phone(), &mut state, &one);
    let (at, layout) = {
        let super::LongPressState::Active { popup, layout, .. } = &state.long_press else {
            panic!(
                "a hold past the threshold raises the bar: {:?}",
                state.long_press
            );
        };
        let at = popup
            .chars()
            .position(|ch| ch == '#')
            .expect("BUG: 1 offers #");
        (at, *layout)
    };
    assert!(at < layout.cols, "# sits on the bar's first row");
    let pad = layout.cell_w * super::POPUP_PAD_RATIO;
    #[expect(clippy::cast_precision_loss, reason = "a handful of cells")]
    let x = layout.bar.x + pad + (at as f32 + 0.5) * layout.cell_w;
    let first_row_y = match layout.fills {
        super::BarFill::Upward => layout.bar.y + layout.bar.h - pad - layout.cell_w / 2.0,
        super::BarFill::Downward => layout.bar.y + pad + layout.cell_w / 2.0,
    };
    let key = placed_rect(&phone(), &state, &one);
    let on_hash = TouchHit {
        x: x - key.x,
        y: first_row_y - key.y,
        ..hit_at(0.0)
    };

    apply_on(
        &phone(),
        &mut state,
        KeyboardInput {
            held: Some((&one, on_hash)),
            ..KeyboardInput::default()
        },
    );
    apply_on(&phone(), &mut state, KeyboardInput::default());

    assert_eq!(state.text, "#");
}

#[test]
fn a_long_press_on_a_phone_key_offers_its_letters_and_the_layouts_accents() {
    let mut state = state();
    let two = phone_key(phone_digit('2'));
    hold_until_bar(&phone(), &mut state, &two);
    let super::LongPressState::Active { popup, .. } = &state.long_press else {
        panic!(
            "a hold past the threshold raises the bar: {:?}",
            state.long_press
        );
    };
    assert!(
        popup.starts_with("abc") && popup.contains('á'),
        "the US layout offers á on its a: {popup}"
    );
}

#[test]
fn a_long_press_on_the_pending_key_offers_its_cycles_capitals() {
    let mut state = state();
    apply_on(&phone(), &mut state, tapped(&phone_key(KeyCode::Shift)));
    press_phone(&mut state, '2', 1);
    let two = phone_key(phone_digit('2'));
    hold_until_bar(&phone(), &mut state, &two);
    let super::LongPressState::Active { popup, .. } = &state.long_press else {
        panic!(
            "a hold past the threshold raises the bar: {:?}",
            state.long_press
        );
    };
    assert!(popup.starts_with("ABC"), "as the key's face reads: {popup}");
}

#[test]
fn a_long_press_pick_types_the_pending_phone_letter_for_good_first() {
    let mut state = state();
    press_phone(&mut state, '2', 1);
    let two = phone_key(phone_digit('2'));
    hold_until_bar(&phone(), &mut state, &two);
    let super::LongPressState::Active { popup, layout, .. } = &state.long_press else {
        panic!(
            "a hold past the threshold raises the bar: {:?}",
            state.long_press
        );
    };
    let at = popup
        .chars()
        .position(|ch| ch == 'á')
        .expect("BUG: the US a offers á");
    assert!(at < layout.cols, "á sits on the bar's first row: {popup}");
    let key_x = placed_rect(&phone(), &state, &two).x;
    let pad = layout.cell_w * super::POPUP_PAD_RATIO;
    #[expect(clippy::cast_precision_loss, reason = "a handful of cells")]
    let cell_x = layout.bar.x + pad + (at as f32 + 0.5) * layout.cell_w;
    apply_on(&phone(), &mut state, held_on(&two, cell_x - key_x));
    apply_on(&phone(), &mut state, KeyboardInput::default());
    assert_eq!(state.text, "aá");
}

#[test]
fn caps_lock_carries_across_phone_letters() {
    let mut state = state();
    let shift = phone_key(KeyCode::Shift);
    apply_on(&phone(), &mut state, tapped(&shift));
    apply_on(&phone(), &mut state, tapped(&shift));
    press_phone(&mut state, '2', 1);
    press_phone(&mut state, '3', 1);
    assert_eq!(state.text, "AD");
}

#[test]
fn backspace_deletes_a_pending_phone_letter_and_leaves_none_pending() {
    let mut state = state();
    press_phone(&mut state, '2', 2);
    apply_on(&phone(), &mut state, tapped(&phone_key(KeyCode::Backspace)));
    assert_eq!((state.text.as_str(), state.letter_pending()), ("", false));
}

#[test]
fn an_arrow_types_a_pending_phone_letter_for_good() {
    let mut state = state();
    press_phone(&mut state, '2', 1);
    apply_on(
        &phone(),
        &mut state,
        tapped(&phone_key(KeyCode::CursorLeft)),
    );
    press_phone(&mut state, '2', 1);
    assert_eq!(state.text, "aa", "not the a turned to b");
}

#[test]
fn a_tap_on_the_field_types_a_pending_phone_letter_for_good() {
    let mut state = state();
    press_phone(&mut state, '2', 1);
    tap_field(&mut state, 0.0);
    press_phone(&mut state, '2', 1);
    assert_eq!(state.text, "aa", "not the a turned to b");
}

#[test]
fn the_digits_key_turns_the_phone_pad_to_one_digit_a_press() {
    let mut state = state();
    apply_on(
        &phone(),
        &mut state,
        tapped(&phone_key(KeyCode::SwitchLayer(LayerId::Symbols))),
    );
    press_phone(&mut state, '2', 2);
    assert_eq!(state.text, "22");
}

#[test]
fn a_masked_phone_letter_shows_while_it_turns_and_a_moment_after() {
    let mut state = password();
    press_phone(&mut state, '2', 2);
    let turning = state.shown_text().into_owned();
    wait(&mut state, MULTI_TAP_MS);
    let typed = state.shown_text().into_owned();
    wait(&mut state, REVEAL_MS);
    assert_eq!(
        (
            turning.as_str(),
            typed.as_str(),
            state.shown_text().as_ref()
        ),
        ("b", "b", MASK)
    );
}

/// The texts of the bar without a touch of its own that shows
/// a cycle, and the one lit, which follows the circle behind it.
fn cycle_bar(state: &KeyboardState) -> Option<(Vec<String>, Option<String>)> {
    let tree = phone().build(state, None);
    let mut found = Vec::new();
    canvases(&tree, &mut found);
    found
        .into_iter()
        .filter(|(touch_key, _)| touch_key.is_none())
        .find_map(|(_, draws)| {
            let mut texts = Vec::new();
            let mut lit = None;
            let mut after_circle = false;
            for draw in draws {
                if matches!(draw, Draw::Circle { .. }) {
                    after_circle = true;
                } else if let Draw::Text { text, .. } = draw {
                    if after_circle {
                        lit = Some(text.clone());
                        after_circle = false;
                    }
                    texts.push(text.clone());
                }
            }
            (texts.len() > 1).then_some((texts, lit))
        })
}

#[test]
fn a_bar_over_a_phone_key_lights_the_letter_each_press_turns_to() {
    let mut state = state();
    press_phone(&mut state, '2', 2);
    let cycle: Vec<String> = ["a", "b", "c", "2"].map(str::to_owned).into();
    assert_eq!(cycle_bar(&state), Some((cycle, Some("b".to_owned()))));
}

#[test]
fn the_cycle_bar_goes_once_the_letter_is_typed_for_good() {
    let mut state = state();
    press_phone(&mut state, '2', 1);
    wait(&mut state, MULTI_TAP_MS);
    assert_eq!(cycle_bar(&state), None);
}

#[test]
fn a_long_bar_stays_within_the_keyboard_and_wraps_rather_than_shrinking() {
    let size = (480.0, 320.0);
    let scale = Scale::new(size.1);
    let right_key = FRect {
        x: 360.0,
        y: 200.0,
        w: 115.0,
        h: 60.0,
    };
    let layout = bar_over(20, right_key, scale, size);
    let bar = layout.bar;
    assert!(
        bar.x >= 0.0
            && bar.x + bar.w <= size.0 + 0.01
            && bar.y >= 0.0
            && bar.y + bar.h <= size.1 + 0.01,
        "inside the keyboard: {bar:?}"
    );
    assert!(
        (layout.cell_w - right_key.h).abs() < 0.01 && layout.cols < 20,
        "cells as tall as the key, wrapped onto rows: {layout:?}"
    );
}

#[test]
fn a_slide_onto_a_wrapped_bars_second_row_picks_its_letter() {
    let size = (480.0, 320.0);
    let key = FRect {
        x: 120.0,
        y: 200.0,
        w: 115.0,
        h: 60.0,
    };
    let layout = bar_over(20, key, Scale::new(size.1), size);
    let pad = layout.cell_w * super::POPUP_PAD_RATIO;
    let second_row = layout.index_at(pad + layout.cell_w / 2.0, pad + layout.cell_w * 1.5, 20);
    assert_eq!(second_row, Some(layout.cols));
}

#[test]
fn a_bar_above_its_key_puts_its_full_row_nearest_the_finger() {
    let size = (480.0, 320.0);
    // The 9 key's place on the BMM101 phone pad,
    // whose ten characters wrap 7 + 3.
    let key = FRect {
        x: 241.0,
        y: 182.0,
        w: 117.0,
        h: 60.0,
    };
    let layout = bar_over(10, key, Scale::new(size.1), size);
    let on_key = layout.index_at(
        key.x + key.w / 2.0 - layout.bar.x,
        key.y + 10.0 - layout.bar.y,
        10,
    );
    assert!(
        layout.fills == super::BarFill::Upward && on_key.is_some_and(|index| index < layout.cols),
        "a finger still on the key picks from the full first row: {layout:?} {on_key:?}"
    );
}

#[test]
fn a_bar_too_tall_for_either_side_still_fills_from_the_keys_side() {
    let size = (480.0, 320.0);
    // A key low on the keyboard, under a bar
    // of forty characters, six rows tall.
    let key = FRect {
        x: 241.0,
        y: 245.0,
        w: 117.0,
        h: 60.0,
    };
    let layout = bar_over(40, key, Scale::new(size.1), size);
    assert!(
        layout.bar.y < key.y
            && layout.bar.y + layout.bar.h > key.y
            && layout.fills == super::BarFill::Upward,
        "slid over its key, its centre above the key's, it fills upward: {layout:?}"
    );
}

#[test]
fn a_bar_above_its_key_draws_its_first_row_at_the_bottom() {
    let size = (480.0, 320.0);
    let key = FRect {
        x: 241.0,
        y: 182.0,
        w: 117.0,
        h: 60.0,
    };
    let layout = bar_over(10, key, Scale::new(size.1), size);
    let bar = phone().character_bar("abcdefghij", None, layout);
    let mut found = Vec::new();
    canvases(&bar, &mut found);
    let text_y = |wanted: &str| {
        found
            .iter()
            .flat_map(|(_, draws)| draws.iter())
            .find_map(|draw| {
                if let Draw::Text { y, text, .. } = draw
                    && text == wanted
                {
                    Some(*y)
                } else {
                    None
                }
            })
            .expect("BUG: the bar draws every character")
    };
    assert!(
        layout.fills == super::BarFill::Upward && text_y("a") > text_y("j"),
        "the first row, a included, is drawn nearest the key below: {layout:?}"
    );
}

#[test]
fn a_phone_keys_long_press_offers_only_latin_letters() {
    let mut state = state();
    let two = phone_key(phone_digit('2'));
    hold_until_bar(&phone(), &mut state, &two);
    let super::LongPressState::Active { popup, .. } = &state.long_press else {
        panic!(
            "a hold past the threshold raises the bar: {:?}",
            state.long_press
        );
    };
    assert!(
        !popup.contains('α') && !popup.contains('ª') && popup.contains('ç'),
        "the US a's α and ª are not Latin letters with case, its c's ç is: {popup}"
    );
}

#[test]
fn a_held_phone_key_keeps_its_letters_readable_on_its_pressed_face() {
    let six = phone_key(phone_digit('6'));
    let tree = phone().build(&state(), Some(&six));
    let mut found = Vec::new();
    canvases(&tree, &mut found);
    let (_, draws) = found
        .into_iter()
        .find(|(touch_key, _)| *touch_key == Some(six.as_str()))
        .expect("BUG: the phone pad draws its 6");
    // The pressed face and its texts come last,
    // each kept on screen while held.
    let pressed: Vec<&Draw> = draws
        .iter()
        .filter_map(|draw| {
            if let Draw::Modified { inner, .. } = draw {
                Some(inner.as_ref())
            } else {
                None
            }
        })
        .collect();
    let caption = pressed.iter().find_map(|draw| {
        if let Draw::Text { text, style, .. } = draw
            && text == "mno"
        {
            Some(style.color)
        } else {
            None
        }
    });
    let KeyStyle::Flat { bg_pressed, .. } = KeyboardTheme::CARBON_DARK.keys.alpha else {
        panic!("BUG: the dark theme's letter keys are flat");
    };
    assert!(
        caption.is_some_and(|color| color != bg_pressed),
        "held, the 6 still shows mno against its pressed fill: {caption:?}"
    );
}

#[test]
fn a_pending_phone_letter_stays_readable_when_the_eye_masks_the_field_again() {
    let mut state = password();
    press_phone(&mut state, '2', 2);
    apply_on(&phone(), &mut state, tapped(SHOW_KEY));
    apply_on(&phone(), &mut state, tapped(SHOW_KEY));
    assert_eq!(state.shown_text(), "b");
}

/// The texts the phone pad key of `digit` draws at rest.
fn phone_key_texts(state: &KeyboardState, digit: char) -> Vec<String> {
    let id = phone_key(phone_digit(digit));
    let tree = phone().build(state, None);
    let mut found = Vec::new();
    canvases(&tree, &mut found);
    let (_, draws) = found
        .into_iter()
        .find(|(touch_key, _)| *touch_key == Some(id.as_str()))
        .expect("BUG: the phone pad draws every digit");
    draws
        .iter()
        .filter_map(|draw| {
            if let Draw::Text { text, .. } = draw {
                Some(text.clone())
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn the_pending_key_keeps_its_capitals_while_the_others_follow_the_spent_shift() {
    let mut state = state();
    apply_on(&phone(), &mut state, tapped(&phone_key(KeyCode::Shift)));
    press_phone(&mut state, '2', 1);
    let (two, three) = (phone_key_texts(&state, '2'), phone_key_texts(&state, '3'));
    assert!(
        two.iter().any(|text| text == "ABC") && three.iter().any(|text| text == "def"),
        "the 2 goes on typing capitals, the 3's next letter is small: {two:?} {three:?}"
    );
}

#[test]
fn a_press_after_the_host_set_the_text_starts_a_letter_of_its_own() {
    let mut state = state();
    press_phone(&mut state, '2', 1);
    state.set_text("é");
    press_phone(&mut state, '2', 1);
    assert_eq!(state.text(), "éa");
}

#[test]
fn text_the_host_set_on_a_password_is_never_revealed() {
    let mut state = password();
    type_text(&mut state, "abc");
    state.set_text("xyz");
    apply(&mut state, KeyboardInput::default());
    assert_eq!(
        state.shown_text(),
        MASK.to_string().repeat(3),
        "the z the host wrote was never typed, so it never shows"
    );
}

#[test]
fn a_number_keeps_its_number_pad_on_the_phone_pad_set() {
    let mut state = KeyboardState::for_number("", "Port", "Digits only");
    apply_on(&phone(), &mut state, tapped(&key_id(0, 0)));
    assert_eq!(state.text, "1", "the phone pad's 1 would type punctuation");
}
