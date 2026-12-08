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

//! The text field: its cursor and scroll, taps and pans on it, and the thumb.

use super::*;

#[test]
fn a_frame_a_blink_after_the_last_one_hides_the_cursor() {
    let mut state = state();
    let start = Instant::now();
    let at = |state: &mut KeyboardState, now| {
        RENDERER.with_borrow_mut(|renderer| {
            keyboard().apply_at(
                state,
                KeyboardInput::default(),
                now,
                &mut SilentSink,
                renderer,
            )
        })
    };
    at(&mut state, start);
    let blink = Duration::from_millis(u64::from(crate::CURSOR_BLINK_MS));

    let blinked = at(&mut state, start + blink);
    let next = at(&mut state, start + blink + Duration::from_millis(16));

    assert_eq!(
        (blinked.redraw, next.redraw, state.cursor_shown()),
        (true, false, false),
        "each frame advances the clock by the time since the one before it"
    );
}

#[test]
fn the_cursor_blinks_and_typing_shows_it_again() {
    let mut state = state();
    let mut flipped = false;
    for _ in 0..frames(crate::CURSOR_BLINK_MS) {
        flipped |= apply(&mut state, KeyboardInput::default()).redraw;
    }
    let hidden = !state.cursor_shown();
    apply(
        &mut state,
        tapped(&id_of(|code| code == KeyCode::Char('q'))),
    );

    assert_eq!(
        (hidden, flipped, state.cursor_shown()),
        (true, true, true),
        "it hides after a blink, rebuilds the frame that hides it, and shows on a keystroke"
    );
}

/// Where the cursor shows in the field,
/// from the start of the text it can show.
fn cursor_in_view(state: &KeyboardState) -> f32 {
    state.field.cursor_x - state.field.scroll
}

/// A text several times wider than the field.
fn long_text() -> KeyboardState {
    let mut state = state();
    type_text(&mut state, &"correct horse battery staple ".repeat(4));
    state
}

#[test]
fn typing_past_the_field_keeps_the_cursor_in_view() {
    let state = long_text();
    let view_w = keyboard().geometry(&state).field_view_w();

    assert!(
        state.field.scroll > 0.0 && (0.0..=view_w).contains(&cursor_in_view(&state)),
        "the text scrolls so the cursor stays in the field: {:?}, view {view_w}",
        state.field
    );
}

#[test]
fn erasing_scrolls_the_text_back_without_a_gap_after_it() {
    let mut state = long_text();
    while state.text != "correct horse" {
        state.backspace();
        apply(&mut state, KeyboardInput::default());
    }

    assert_eq!(
        state.field.scroll, 0.0,
        "a text that fits the field again is not scrolled"
    );
}

#[test]
fn moving_the_cursor_back_scrolls_the_text_to_keep_it_in_view() {
    let mut state = long_text();
    let view_w = keyboard().geometry(&state).field_view_w();
    let mut out_of_view = Vec::new();
    while state.cursor_left() {
        apply(&mut state, KeyboardInput::default());
        if !(0.0..=view_w).contains(&cursor_in_view(&state)) {
            out_of_view.push(state.cursor);
        }
    }

    assert_eq!(
        (out_of_view, state.field.scroll),
        (Vec::new(), 0.0),
        "every step back keeps the cursor in the field, and the start shows the text's start"
    );
}

/// Where along the field `prefix` ends,
/// at the keyboard's reference size.
fn field_x_after(prefix: &str) -> f32 {
    let size = keyboard().geometry(&state()).font_size;
    FIELD_PAD + RENDERER.with_borrow_mut(|renderer| text_width(renderer, prefix, size))
}

#[test]
fn a_tap_on_the_field_puts_the_cursor_at_the_nearest_boundary() {
    let mut state = state();
    type_text(&mut state, "correct horse");
    let mut placed = Vec::new();
    for x in [
        0.0,
        field_x_after("correct") + 1.0,
        field_x_after("correct h") - 1.0,
        field_x_after("correct horse") + 100.0,
    ] {
        tap_field(&mut state, x);
        placed.push(state.cursor);
    }

    assert_eq!(
        placed,
        [0, "correct".len(), "correct h".len(), "correct horse".len()],
        "the start, either side of a boundary, and past the text's end"
    );
}

#[test]
fn a_tap_on_a_masked_field_places_the_cursor_by_its_masks() {
    let mut state = password();
    type_text(&mut state, "WWWiii");
    tap_field(&mut state, field_x_after(&MASK.repeat(3)) + 1.0);
    assert_eq!(
        state.cursor,
        "WWW".len(),
        "the field draws masks, which are all as wide, not the letters behind them"
    );
}

#[test]
fn the_show_button_shows_a_masked_field_and_a_second_tap_masks_it_again() {
    let mut state = password();
    type_text(&mut state, "secret");
    apply(&mut state, tapped(SHOW_KEY));
    let shown = state.shown_text().into_owned();
    apply(&mut state, tapped(SHOW_KEY));
    assert_eq!(
        (shown.as_str(), state.shown_text().as_ref()),
        ("secret", MASK.repeat(6).as_str())
    );
}

#[test]
fn a_tap_on_a_shown_password_places_the_cursor_by_its_letters() {
    let mut state = password();
    type_text(&mut state, "WWWiii");
    apply(&mut state, tapped(SHOW_KEY));
    tap_field(&mut state, field_x_after("WWW") + 1.0);
    assert_eq!(
        state.cursor,
        "WWW".len(),
        "shown, the field draws the letters, which are not as wide as masks"
    );
}

#[test]
fn only_the_masked_kinds_offer_the_show_button() {
    let offers = |state: KeyboardState| {
        let mut found = Vec::new();
        touch_keys(&keyboard().build(&state, None), &mut found);
        found.iter().any(|key| key == SHOW_KEY)
    };
    let pin = KeyboardState::for_pin("", "Alarm code", "Digits only");
    let number = KeyboardState::for_number("", "Port", "Digits only");
    assert_eq!(
        [
            offers(password()),
            offers(pin),
            offers(state()),
            offers(multiline()),
            offers(number)
        ],
        [true, true, false, false, false]
    );
}

#[test]
fn a_masked_field_confirms_the_text_behind_its_masks() {
    let mut state = password();
    type_text(&mut state, "secret");
    let result = apply(&mut state, tapped(&id_of(|code| code == KeyCode::Enter))).result;
    assert!(
        matches!(&result, KeyboardResult::Confirmed(text) if text == "secret"),
        "{result:?}"
    );
}

#[test]
fn a_tap_on_the_field_redraws_with_the_cursor_where_it_landed() {
    let mut state = long_text();
    let redraw = tap_field(&mut state, 600.0).redraw;
    let before = state
        .text
        .get(..state.cursor)
        .expect("BUG: the cursor sits on a char boundary");

    assert!(
        redraw && (state.field.cursor_x - (field_x_after(before) - FIELD_PAD)).abs() < 0.01,
        "the tap's own frame draws the cursor where it put it: \
         redraw {redraw}, cursor_x {} for {before:?}",
        state.field.cursor_x
    );
}

#[test]
fn a_tap_on_the_field_shows_the_cursor_again() {
    let mut state = long_text();
    for _ in 0..frames(crate::CURSOR_BLINK_MS) {
        apply(&mut state, KeyboardInput::default());
    }
    let hidden = !state.cursor_shown();
    tap_field(&mut state, 600.0);

    assert_eq!(
        (hidden, state.cursor_shown()),
        (true, true),
        "a tap shows the cursor where it put it, whatever the blink was doing"
    );
}

#[test]
fn a_tap_lands_on_a_char_boundary_in_multi_byte_text() {
    let mut state = state();
    type_text(&mut state, "café crème");
    tap_field(&mut state, field_x_after("café") - 1.0);

    assert_eq!(
        state.cursor,
        "café".len(),
        "a tap on the é's right half lands after it, not inside it"
    );
}

#[test]
fn a_pan_moves_the_text_and_its_lift_leaves_the_cursor() {
    let mut state = long_text();
    let scrolled = state.field.scroll;
    let mut finger = Finger::new();
    for x in [600.0, 650.0, 700.0] {
        finger.moves(&mut state, &[x]);
    }
    finger.lifts(&mut state, &[]);

    let (scroll, cursor) = (state.field.scroll, state.cursor);
    assert!(
        (scroll - (scrolled - 100.0)).abs() < 0.01 && cursor == state.text.len(),
        "the text follows the finger 100 px from {scrolled}, at {scroll}, \
         and the cursor stays at the end, at {cursor} of {}",
        state.text.len()
    );
}

#[test]
fn a_flick_within_one_frame_pans_the_whole_way_and_places_no_cursor() {
    let mut state = long_text();
    // Long enough to pan twice and still not reach the text's start.
    type_text(&mut state, &"correct horse battery staple ".repeat(2));
    let mut panning = Finger::new();
    panning.moves(&mut state, &[600.0, 700.0]);
    panning.lifts(&mut state, &[]);
    let scrolled = state.field.scroll;
    Finger::new().lifts(&mut state, &[600.0, 700.0]);

    let (scroll, cursor) = (state.field.scroll, state.cursor);
    assert!(
        (scroll - (scrolled - 100.0)).abs() < 0.01 && cursor == state.text.len(),
        "the text follows the finger from where it went down to where it lifted, \
         {scrolled} to {scroll}, and the cursor stays at the end, at {cursor} of {}",
        state.text.len()
    );
}

#[test]
fn a_lift_and_a_new_press_in_one_frame_stay_apart() {
    let mut state = long_text();
    Finger::new().moves(&mut state, &[600.0, 700.0]);
    let panned = state.field.scroll;
    apply(
        &mut state,
        stroked(&[
            field_stroke(false, &[700.0], StrokeEnd::LiftedOn),
            field_stroke(true, &[400.0], StrokeEnd::Held),
        ]),
    );
    apply(
        &mut state,
        stroked(&[field_stroke(false, &[400.0], StrokeEnd::LiftedOn)]),
    );

    assert!(
        (state.field.scroll - panned).abs() < 0.01 && state.cursor < state.text.len(),
        "the new press neither carries the pan on nor loses its tap: \
         scroll {} from {panned}, cursor {} of {}",
        state.field.scroll,
        state.cursor,
        state.text.len()
    );
}

#[test]
fn a_press_whose_pan_ended_unseen_starts_afresh() {
    let mut state = long_text();
    Finger::new().moves(&mut state, &[600.0, 700.0]);
    apply(
        &mut state,
        stroked(&[field_stroke(true, &[400.0], StrokeEnd::Held)]),
    );
    apply(
        &mut state,
        stroked(&[field_stroke(false, &[400.0], StrokeEnd::LiftedOn)]),
    );

    assert!(
        state.cursor < state.text.len(),
        "a cancelled touch's lift never arrives, and the next press is a tap of its own: \
         cursor {} of {}",
        state.cursor,
        state.text.len()
    );
}

#[test]
fn a_pan_back_to_where_it_began_still_places_no_cursor() {
    let mut state = long_text();
    let mut finger = Finger::new();
    for x in [600.0, 500.0, 598.0] {
        finger.moves(&mut state, &[x]);
    }
    finger.lifts(&mut state, &[]);

    assert_eq!(
        state.cursor,
        state.text.len(),
        "once past the slop it stays a pan, however close to its start it lifts"
    );
}

#[test]
fn a_pan_lifted_off_the_field_leaves_the_next_tap_free() {
    let mut state = long_text();
    let mut finger = Finger::new();
    for x in [600.0, 700.0] {
        finger.moves(&mut state, &[x]);
    }
    finger.lifts_off(&mut state);
    tap_field(&mut state, 600.0);

    assert!(
        state.cursor < state.text.len(),
        "a pan that lifted off the field must not swallow the next tap, cursor {} of {}",
        state.cursor,
        state.text.len()
    );
}

#[test]
fn a_press_right_after_a_pan_lifted_on_the_field_starts_afresh() {
    let mut state = long_text();
    let mut finger = Finger::new();
    for x in [600.0, 700.0] {
        finger.moves(&mut state, &[x]);
    }
    finger.lifts(&mut state, &[]);
    finger.moves(&mut state, &[400.0]);
    finger.lifts(&mut state, &[]);

    assert!(
        state.cursor < state.text.len(),
        "the pan's lift ends it, so the next press is a tap, cursor {} of {}",
        state.cursor,
        state.text.len()
    );
}

#[test]
fn the_slop_shrinks_with_a_smaller_keyboard() {
    let mut finger = Finger::on(small_keyboard());
    let mut state = long_text();
    let mut scrolls = Vec::new();
    for x in [300.0, 306.0] {
        finger.moves(&mut state, &[x]);
        scrolls.push(state.field.scroll);
    }

    assert!(
        scrolls[1] < scrolls[0],
        "6 px is past the slop at the 0.6 scale floor, so the text pans: {scrolls:?}"
    );
}

#[test]
fn a_tap_on_a_smaller_keyboard_lands_where_it_is_drawn() {
    let small = small_keyboard();
    let mut state = state();
    type_text(&mut state, "correct horse");
    let geometry = small.geometry(&state);
    let x_after = |prefix: &str| {
        geometry.scale.px(FIELD_PAD)
            + RENDERER.with_borrow_mut(|renderer| text_width(renderer, prefix, geometry.font_size))
    };
    let h_middle = f32::midpoint(x_after("correct "), x_after("correct h"));
    Finger::on(small).lifts(&mut state, &[h_middle + 2.0]);

    assert_eq!(
        state.cursor,
        "correct h".len(),
        "a tap just right of the h's middle lands after it"
    );
}

#[test]
fn a_wobble_within_the_slop_still_places_the_cursor() {
    let mut state = long_text();
    let scrolled = state.field.scroll;
    assert!(
        scrolled > 0.0,
        "the text overflows the field, so it shows its end"
    );
    let before_last_word = state
        .text
        .strip_suffix("staple ")
        .expect("BUG: the long text ends in its phrase's last word")
        .to_owned();
    let x = field_x_after(&before_last_word) - scrolled + 1.0;
    let mut finger = Finger::new();
    finger.moves(&mut state, &[x - 4.0]);
    finger.moves(&mut state, &[x]);
    finger.lifts(&mut state, &[]);

    assert_eq!(
        (state.field.scroll, state.cursor),
        (scrolled, before_last_word.len()),
        "no pan, and the cursor goes where the finger lifted on the scrolled text"
    );
}

#[test]
fn a_finger_redraws_only_once_it_pans() {
    let mut state = long_text();
    let mut finger = Finger::new();
    let redraws = [
        finger.moves(&mut state, &[600.0]).redraw,
        finger.moves(&mut state, &[604.0]).redraw,
        finger.moves(&mut state, &[620.0]).redraw,
    ];

    assert_eq!(
        redraws,
        [false, false, true],
        "neither the landing nor the wobble changes what the field shows, the pan does"
    );
}

#[test]
fn a_pan_stops_at_either_end_of_the_text() {
    let mut state = long_text();
    // How far the test renderer's long text runs past the field.
    let text_past_the_field = 161.0;
    let mut finger = Finger::new();
    finger.moves(&mut state, &[600.0, 5_000.0]);
    let at_start = state.field.scroll;
    finger.moves(&mut state, &[-5_000.0]);

    assert_eq!(
        (at_start, state.field.scroll),
        (0.0, text_past_the_field),
        "dragged right it shows the text's start, dragged left its end"
    );
}

#[test]
fn a_pan_on_text_shorter_than_the_field_stays_put() {
    let mut state = state();
    type_text(&mut state, "ab");
    Finger::new().moves(&mut state, &[600.0, 700.0]);

    assert_eq!(
        state.field.scroll, 0.0,
        "a text the field holds whole has nowhere to pan"
    );
}

#[test]
fn a_lift_that_first_crosses_the_slop_places_no_cursor() {
    let mut state = long_text();
    let mut finger = Finger::new();
    for x in [600.0, 606.0] {
        finger.moves(&mut state, &[x]);
    }
    finger.lifts(&mut state, &[612.0]);

    assert_eq!(
        state.cursor,
        state.text.len(),
        "a lift past the slop from where the drag began is a pan, \
         even when no held frame saw it get there"
    );
}

#[test]
fn a_slow_pan_in_steps_under_the_slop_still_pans() {
    let mut state = long_text();
    let scrolled = state.field.scroll;
    let mut finger = Finger::new();
    for x in [600.0, 605.0, 610.0, 615.0] {
        finger.moves(&mut state, &[x]);
    }
    finger.lifts(&mut state, &[]);

    assert!(
        state.field.scroll < scrolled && state.cursor == state.text.len(),
        "the slop counts from where the drag began, not the last frame: \
         scroll {} from {scrolled}, cursor {} of {}",
        state.field.scroll,
        state.cursor,
        state.text.len()
    );
}

#[test]
fn a_pan_reaches_the_text_end_with_the_cursor_at_its_start() {
    let mut state = long_text();
    state.place_cursor(0);
    apply(&mut state, KeyboardInput::default());
    let max_scroll =
        field_x_after(&state.text) - FIELD_PAD - keyboard().geometry(&state).field_view_w();
    Finger::new().moves(&mut state, &[600.0, -5_000.0]);

    assert!(
        (state.field.scroll - max_scroll).abs() < 0.01,
        "the pan goes as far as the text, not the cursor: scroll {} of {max_scroll}",
        state.field.scroll
    );
}

fn thumb_drawn(state: &KeyboardState) -> bool {
    let mut found = Vec::new();
    touch_keys(&keyboard().build(state, None), &mut found);
    found.iter().any(|key| key == THUMB_KEY)
}

#[test]
fn a_tap_on_the_field_shows_the_thumb_and_a_pan_does_not() {
    let mut tapped = long_text();
    tap_field(&mut tapped, 600.0);
    let mut panned = long_text();
    let mut finger = Finger::new();
    finger.moves(&mut panned, &[600.0, 700.0]);
    finger.lifts(&mut panned, &[]);

    assert_eq!(
        (thumb_drawn(&tapped), thumb_drawn(&panned)),
        (true, false),
        "only a tap that places the cursor puts the thumb under it"
    );
}

#[test]
fn the_thumb_hides_once_left_alone_for_the_delay() {
    let mut state = long_text();
    tap_field(&mut state, 600.0);
    for _ in 1..frames(THUMB_HIDE_MS) {
        apply(&mut state, KeyboardInput::default());
    }
    let shown_just_before = state.thumb.is_some();
    let hiding = apply(&mut state, KeyboardInput::default());

    assert_eq!(
        (shown_just_before, state.thumb.is_some(), hiding.redraw),
        (true, false, true),
        "it stays until the delay is up, and the frame it hides in is drawn again"
    );
}

#[test]
fn typing_hides_the_thumb() {
    let mut state = long_text();
    tap_field(&mut state, 600.0);
    apply(
        &mut state,
        tapped(&id_of(|code| code == KeyCode::Char('q'))),
    );

    assert!(
        state.thumb.is_none(),
        "the thumb goes once something is typed"
    );
}

#[test]
fn a_thumb_held_still_does_not_hide() {
    let mut state = long_text();
    tap_field(&mut state, 600.0);
    let mut finger = Finger::on_thumb();
    finger.moves(&mut state, &[500.0]);
    for _ in 0..frames(THUMB_HIDE_MS) + 10 {
        finger.moves(&mut state, &[]);
    }

    assert!(
        state.thumb.is_some(),
        "the delay counts only once the finger lets go"
    );
}

/// A frame of a finger on the thumb, its region at `left`
/// on screen and the finger through `xs`, also on screen.
fn thumb_frame(
    state: &mut KeyboardState,
    left: f32,
    began: bool,
    xs: &[f32],
    end: StrokeEnd,
) -> Applied {
    let stroke = Stroke {
        key: THUMB_KEY.to_owned(),
        bounds: Rect {
            x: left,
            ..Rect::default()
        },
        path: xs.iter().map(|&x| (x - left, 10.0)).collect(),
        ..field_stroke(began, &[], end)
    };
    apply(state, stroked(&[stroke]))
}

#[test]
fn a_stroke_with_no_path_moves_nothing() {
    let mut state = state();
    type_text(&mut state, "correct horse");
    tap_field(&mut state, field_x_after("correct") + 1.0);
    let placed = state.cursor;
    apply(
        &mut state,
        stroked(&[field_stroke(true, &[], StrokeEnd::LiftedOn)]),
    );
    thumb_frame(&mut state, 480.0, true, &[], StrokeEnd::LiftedOn);

    assert_eq!(
        state.cursor, placed,
        "a host's empty stroke is skipped, not a crash"
    );
}

#[test]
fn dragging_the_thumb_moves_the_cursor_as_far_as_the_finger() {
    let mut state = state();
    type_text(&mut state, "correct horse");
    tap_field(&mut state, field_x_after("correct") + 1.0);
    let placed = state.cursor;
    let travel = field_x_after("correct h") - field_x_after("correct");
    thumb_frame(&mut state, 480.0, true, &[500.0], StrokeEnd::Held);
    // The thumb has moved on with the cursor, under the finger.
    thumb_frame(
        &mut state,
        480.0 + travel,
        false,
        &[500.0, 500.0 + travel],
        StrokeEnd::LiftedOn,
    );

    assert_eq!(
        (placed, state.cursor),
        ("correct".len(), "correct h".len()),
        "the cursor goes as far through the text as the finger went on screen"
    );
}

#[test]
fn a_slow_thumb_drag_adds_up_from_where_it_began() {
    let mut state = state();
    type_text(&mut state, "correct horse");
    tap_field(&mut state, field_x_after("correct ") + 1.0);
    let step = 0.4 * (field_x_after("correct h") - field_x_after("correct "));
    let mut finger = Finger::on_thumb();
    for i in 0..4_u8 {
        finger.moves(&mut state, &[500.0 + f32::from(i) * step]);
    }
    finger.lifts(&mut state, &[]);

    assert_eq!(
        state.cursor,
        "correct h".len(),
        "steps under half a letter each still carry the cursor over the h together"
    );
}

#[test]
fn dragging_the_thumb_past_the_field_edge_scrolls_the_cursor_into_view() {
    let mut state = long_text();
    tap_field(&mut state, 600.0);
    let placed = state.cursor;
    Finger::on_thumb().moves(&mut state, &[500.0, -5_000.0]);

    assert!(
        placed > 0 && state.cursor == 0 && state.field.scroll.abs() < 0.01,
        "past the left edge the cursor reaches the text's start and the field shows it: \
         cursor {placed} to {}, scroll {}",
        state.cursor,
        state.field.scroll
    );
}

#[test]
fn a_host_waiting_for_the_next_change_wakes_for_the_thumb_to_hide() {
    let mut state = long_text();
    tap_field(&mut state, 600.0);
    let applied = RENDERER.with_borrow_mut(|renderer| {
        keyboard().apply(
            &mut state,
            KeyboardInput::default(),
            THUMB_HIDE_MS - 10,
            &mut SilentSink,
            renderer,
        )
    });

    assert_eq!(
        applied.next_change_in_ms, 10,
        "the thumb hides sooner than the cursor next blinks"
    );
}

#[test]
fn a_trailing_space_moves_the_cursor_on() {
    let mut state = state();
    type_text(&mut state, "abc");
    let after_letters = state.field.cursor_x;
    type_text(&mut state, " ");

    assert!(
        state.field.cursor_x > after_letters,
        "the field measures the space at the text's end too: {after_letters} then {}",
        state.field.cursor_x
    );
}
