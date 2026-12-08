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

//! A held key's long press and the bar of alternates it raises.

use super::*;

/// The keys on the letters layer
/// with alternates, and those alternates.
fn keys_with_alternates() -> Vec<(String, &'static str)> {
    let rows = ALL_LAYOUTS[0].active_rows(LayerId::Letters, false);
    (0_u8..)
        .zip(rows.iter())
        .flat_map(|(row, keys)| {
            (0_u8..)
                .zip(keys.iter())
                .filter(|(_, key)| !key.popup.is_empty())
                .map(move |(col, key)| (key_id(row, col), key.popup))
        })
        .collect()
}

/// The first key on the letters layer
/// with alternates, and those alternates.
fn key_with_alternates() -> (String, &'static str) {
    keys_with_alternates()
        .into_iter()
        .next()
        .expect("BUG: some key on the letters layer has alternates")
}

/// Where over the held key `id` a finger sits on the open bar's cell for `ch`,
/// as [`held_on`] places it: relative to the key's left edge.
fn cell_x(state: &KeyboardState, id: &str, ch: char) -> f32 {
    let super::LongPressState::Active { popup, layout, .. } = &state.long_press else {
        panic!("BUG: the bar is up");
    };
    let at = popup
        .chars()
        .position(|offered| offered == ch)
        .expect("BUG: the bar offers the character");
    assert!(at < layout.cols, "BUG: {ch} sits on the bar's first row");
    #[expect(clippy::cast_precision_loss, reason = "a handful of cells")]
    let centre = (at as f32 + 0.5) * layout.cell_w;
    layout.bar.x + layout.cell_w * super::POPUP_PAD_RATIO + centre
        - placed_rect(&keyboard(), state, id).x
}

/// The US `w`, whose bar offers `2ŵω`.
fn w_key() -> String {
    id_of(|code| code == KeyCode::Char('w'))
}

#[test]
fn holding_a_key_offers_its_alternates_and_a_slide_picks_one() {
    let mut state = state();
    let w = w_key();

    hold_until_bar(&keyboard(), &mut state, &w);
    assert!(
        matches!(state.long_press, super::LongPressState::Active { .. }),
        "a hold past the threshold raises the bar"
    );

    let omega = cell_x(&state, &w, 'ω');
    apply(&mut state, held_on(&w, omega));

    // The release types the alternate under the finger, not the key itself.
    let released = apply(&mut state, KeyboardInput::default());
    assert_eq!(state.text, "ω");
    assert!(
        released.redraw,
        "the frame on screen still shows the bar, so a replay would leave it up"
    );
}

#[test]
fn a_wobble_within_the_slop_keeps_the_hinted_character() {
    let mut state = state();
    let w = w_key();
    let middle = placed_rect(&keyboard(), &state, &w).w / 2.0;
    for _ in 0..=frames(LONG_PRESS_MS) {
        apply(&mut state, held_on(&w, middle));
    }

    apply(&mut state, held_on(&w, middle + 3.0));
    apply(&mut state, KeyboardInput::default());

    assert_eq!(state.text, "2", "the finger opened the bar over ŵ");
}

#[test]
fn a_finger_slid_straight_up_onto_the_bar_picks_the_cell_under_it() {
    let mut state = state();
    let w = w_key();
    let key = placed_rect(&keyboard(), &state, &w);
    let middle = key.w / 2.0;
    for _ in 0..=frames(LONG_PRESS_MS) {
        apply(&mut state, held_on(&w, middle));
    }
    let super::LongPressState::Active { layout, .. } = &state.long_press else {
        panic!("a hold past the threshold raises the bar");
    };
    let bar_middle_y = layout.bar.y + layout.bar.h / 2.0 - key.y;

    apply(
        &mut state,
        KeyboardInput {
            held: Some((
                &w,
                TouchHit {
                    y: bar_middle_y,
                    ..hit_at(middle)
                },
            )),
            ..KeyboardInput::default()
        },
    );
    apply(&mut state, KeyboardInput::default());

    assert_eq!(state.text, "ŵ", "the finger rose past the slop over ŵ");
}

#[test]
fn a_long_press_lifted_without_moving_types_the_character_hinted_on_the_key() {
    for (id, popup) in keys_with_alternates() {
        let mut state = state();
        let middle = placed_rect(&keyboard(), &state, &id).w / 2.0;
        for _ in 0..=frames(LONG_PRESS_MS) {
            apply(&mut state, held_on(&id, middle));
        }
        apply(&mut state, KeyboardInput::default());

        let hint = popup.chars().next().expect("BUG: a non-empty popup");
        assert_eq!(state.text, hint.to_string(), "{id} offers {popup}");
    }
}

#[test]
fn a_cancelled_touch_closes_the_bar_without_typing() {
    let mut state = state();
    let (id, _) = key_with_alternates();
    hold_until_bar(&keyboard(), &mut state, &id);
    let cancel = [Stroke {
        key: id.clone(),
        bounds: Rect::default(),
        began: false,
        path: vec![(0.0, 10.0)],
        end: StrokeEnd::Cancelled,
    }];

    apply(&mut state, stroked(&cancel));

    assert_eq!(state.text, "");
    assert_eq!(state.long_press, super::LongPressState::Idle);
}

#[test]
fn a_lift_types_the_pick_though_a_later_touch_in_the_frame_is_cancelled() {
    let mut state = state();
    let w = w_key();
    hold_until_bar(&keyboard(), &mut state, &w);
    let strokes = [
        Stroke {
            key: w.clone(),
            bounds: Rect::default(),
            began: false,
            path: vec![(0.0, 10.0)],
            end: StrokeEnd::LiftedOn,
        },
        Stroke {
            key: w.clone(),
            bounds: Rect::default(),
            began: true,
            path: vec![(0.0, 10.0)],
            end: StrokeEnd::Cancelled,
        },
    ];

    apply(&mut state, stroked(&strokes));

    assert_eq!(state.text, "2");
}

#[test]
fn a_lift_types_the_pick_though_another_key_is_touched_in_the_same_frame() {
    let mut state = state();
    let w = w_key();
    let r = id_of(|code| code == KeyCode::Char('r'));
    hold_until_bar(&keyboard(), &mut state, &w);
    let strokes = [
        Stroke {
            key: w.clone(),
            bounds: Rect::default(),
            began: false,
            path: vec![(0.0, 10.0)],
            end: StrokeEnd::LiftedOn,
        },
        Stroke {
            key: r.clone(),
            bounds: Rect::default(),
            began: true,
            path: vec![(0.0, 10.0)],
            end: StrokeEnd::Held,
        },
    ];

    apply(
        &mut state,
        KeyboardInput {
            held: Some((&r, hit_at(0.0))),
            strokes: &strokes,
            ..KeyboardInput::default()
        },
    );

    assert_eq!(state.text, "2");
    assert!(
        matches!(state.long_press, super::LongPressState::Waiting { .. }),
        "{:?}",
        state.long_press
    );
}

#[test]
fn a_touch_down_without_the_last_lifting_closes_the_bar_and_waits_on_its_own_key() {
    let mut state = state();
    let w = w_key();
    let r = id_of(|code| code == KeyCode::Char('r'));
    hold_until_bar(&keyboard(), &mut state, &w);
    let strokes = [
        Stroke {
            key: w.clone(),
            bounds: Rect::default(),
            began: false,
            path: vec![(0.0, 10.0)],
            end: StrokeEnd::Cancelled,
        },
        Stroke {
            key: r.clone(),
            bounds: Rect::default(),
            began: true,
            path: vec![(0.0, 10.0)],
            end: StrokeEnd::Held,
        },
    ];

    apply(
        &mut state,
        KeyboardInput {
            held: Some((&r, hit_at(0.0))),
            strokes: &strokes,
            ..KeyboardInput::default()
        },
    );

    assert_eq!(state.text, "");
    assert!(
        matches!(state.long_press, super::LongPressState::Waiting { .. }),
        "{:?}",
        state.long_press
    );
}

#[test]
fn a_finger_left_on_a_lower_row_key_picks_from_the_bar_above_it() {
    let mut state = state();
    let c = id_of(|code| code == KeyCode::Char('c'));
    hold_until_bar(&keyboard(), &mut state, &c);
    let super::LongPressState::Active { layout, .. } = &state.long_press else {
        panic!(
            "a hold past the threshold raises the bar: {:?}",
            state.long_press
        );
    };
    let key = placed_rect(&keyboard(), &state, &c);
    assert!(
        layout.bar.y < key.y,
        "the bar opens above its key: {layout:?}"
    );
    let c_caron = cell_x(&state, &c, 'č');
    apply(&mut state, held_on(&c, c_caron));
    apply(&mut state, KeyboardInput::default());
    assert_eq!(state.text, "č", "the finger never left the key's row");
}

#[test]
fn a_finger_lifted_off_its_key_types_the_pick_under_it() {
    let mut state = state();
    let c = id_of(|code| code == KeyCode::Char('c'));
    hold_until_bar(&keyboard(), &mut state, &c);
    let c_caron = cell_x(&state, &c, 'č');
    apply(&mut state, held_on(&c, c_caron));
    let lift = [Stroke {
        key: c.clone(),
        bounds: Rect::default(),
        began: false,
        path: vec![(c_caron, 10.0)],
        end: StrokeEnd::LiftedOff,
    }];

    apply(&mut state, stroked(&lift));

    assert_eq!(state.text, "č");
}

#[test]
fn a_long_press_on_a_keyboard_too_short_for_its_rows_does_not_panic() {
    let tiny = KeyboardTree {
        height: 30.0,
        ..keyboard()
    };
    let mut state = state();
    let (id, _) = key_with_alternates();
    hold_until_bar(&tiny, &mut state, &id);
    apply_on(&tiny, &mut state, held_on(&id, 5.0));
}

#[test]
fn a_bar_shorter_than_a_pixel_picks_without_panicking() {
    let layout = super::BarLayout {
        bar: FRect {
            x: 0.0,
            y: 0.0,
            w: 10.0,
            h: 0.6,
        },
        cell_w: 0.3,
        cols: 2,
        rows: 2,
        fills: super::BarFill::Downward,
    };
    assert_eq!(layout.index_at(0.1, 0.0, 4), Some(0));
}

#[test]
fn a_held_key_waits_for_its_long_press_without_redrawing() {
    let mut state = state();
    let (id, _) = key_with_alternates();
    apply(&mut state, held_on(&id, 0.0));
    let waiting = apply(&mut state, held_on(&id, 0.0));

    assert_eq!(
        (waiting.redraw, KeyboardTree::long_press_due_in_ms(&state)),
        (false, Some(LONG_PRESS_MS - FRAME_MS)),
        "the held key draws nothing new until its bar is due"
    );
}

#[test]
fn a_finger_resting_on_the_bar_redraws_nothing() {
    let mut state = state();
    let (id, _) = key_with_alternates();
    hold_until_bar(&keyboard(), &mut state, &id);

    let resting = apply(&mut state, held_on(&id, 0.0));

    assert!(
        !resting.redraw,
        "nothing on the bar changes until the finger moves"
    );
}

#[test]
fn a_slide_along_the_bar_asks_for_a_fresh_frame() {
    let mut state = state();
    let w = w_key();
    hold_until_bar(&keyboard(), &mut state, &w);
    let (w_hat, omega) = (cell_x(&state, &w, 'ŵ'), cell_x(&state, &w, 'ω'));
    apply(&mut state, held_on(&w, w_hat));

    let slid = apply(&mut state, held_on(&w, omega));

    assert!(slid.redraw, "the bar lights the cell under the finger");
}

#[test]
fn a_finger_slid_onto_another_key_waits_for_that_ones_long_press() {
    let keys = keys_with_alternates();
    let [(first, _), (second, _), ..] = keys.as_slice() else {
        panic!("BUG: the letters layer has two keys with alternates");
    };
    let mut state = state();
    apply(&mut state, held_on(first, 0.0));
    apply(&mut state, held_on(first, 0.0));
    apply(&mut state, held_on(second, 0.0));

    assert_eq!(
        KeyboardTree::long_press_due_in_ms(&state),
        Some(LONG_PRESS_MS),
        "the wait starts over on the key under the finger, with no frame left to start it"
    );
}
