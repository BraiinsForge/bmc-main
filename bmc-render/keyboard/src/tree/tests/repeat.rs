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

//! A held Backspace or arrow repeating.

use super::*;

/// A frame `delta_ms` long with a finger held on `id`.
fn held_for(state: &mut KeyboardState, id: &str, delta_ms: u32) -> Applied {
    RENDERER.with_borrow_mut(|renderer| {
        keyboard().apply(
            state,
            held_on(id, 10.0),
            delta_ms,
            &mut SilentSink,
            renderer,
        )
    })
}

/// Hold `id` for `ms` more, 16 ms
/// at a time, as a host frames a held key.
fn held_through(state: &mut KeyboardState, id: &str, ms: u32) {
    let mut left = ms;
    while left > 0 {
        let step = left.min(16);
        held_for(state, id, step);
        left -= step;
    }
}

fn backspace_key() -> String {
    id_of(|code| code == KeyCode::Backspace)
}

#[test]
fn a_finger_slid_off_a_repeating_backspace_stops_it() {
    let mut state = sixty_letters();
    let key = backspace_key();
    held_for(&mut state, &key, 16);
    held_for(&mut state, &key, KEY_REPEAT_START_MS);
    let after_one = state.text.len();

    RENDERER.with_borrow_mut(|renderer| {
        keyboard().apply(
            &mut state,
            held_on(&key, -50.0),
            10 * KEY_REPEAT_INTERVAL_MS,
            &mut SilentSink,
            renderer,
        )
    });

    assert_eq!(
        state.text.len(),
        after_one,
        "held off the key, it deletes nothing"
    );
}

/// Text long enough that a held Backspace or arrow never runs out of it.
fn sixty_letters() -> KeyboardState {
    let mut state = state();
    type_text(&mut state, &"abcdefghij".repeat(6));
    state
}

#[test]
fn a_held_backspace_repeats_after_the_start_delay_then_at_the_interval() {
    let mut state = sixty_letters();
    let key = backspace_key();
    held_for(&mut state, &key, 16);
    let mut deleted = Vec::new();
    for delta in [KEY_REPEAT_START_MS - 1, 1, 2 * KEY_REPEAT_INTERVAL_MS] {
        held_for(&mut state, &key, delta);
        deleted.push(60 - state.text.len());
    }

    assert_eq!(
        deleted,
        [0, 1, 3],
        "none before the delay, one at it, and both repeats a long frame spans"
    );
}

#[test]
fn releasing_a_key_that_repeated_types_nothing_more() {
    let mut quick = sixty_letters();
    let mut held = sixty_letters();
    let key = backspace_key();
    held_for(&mut quick, &key, 16);
    held_for(&mut quick, &key, 100);
    apply(&mut quick, tapped(&key));
    held_for(&mut held, &key, 16);
    held_for(&mut held, &key, KEY_REPEAT_START_MS);
    apply(&mut held, tapped(&key));

    assert_eq!(
        (60 - quick.text.len(), 60 - held.text.len()),
        (1, 1),
        "a quick tap deletes on its release, a hold that repeated already has"
    );
}

#[test]
fn a_long_held_backspace_deletes_two_at_a_time() {
    let mut state = sixty_letters();
    let key = backspace_key();
    held_for(&mut state, &key, 16);
    let repeats = DELETE_ACCELERATE_AT + 5;
    held_through(
        &mut state,
        &key,
        KEY_REPEAT_START_MS + (repeats - 1) * KEY_REPEAT_INTERVAL_MS,
    );

    assert_eq!(
        60 - state.text.len(),
        usize::try_from(DELETE_ACCELERATE_AT + 2 * 5).expect("BUG: a few dozen fits"),
        "one each for the first {DELETE_ACCELERATE_AT} repeats, two each after"
    );
}

#[test]
fn a_frame_after_a_stall_catches_up_only_a_few_repeats() {
    let mut state = sixty_letters();
    let key = id_of(|code| code == KeyCode::CursorLeft);
    held_for(&mut state, &key, 16);
    held_for(&mut state, &key, KEY_REPEAT_START_MS);
    let before = state.cursor;

    held_for(&mut state, &key, 5_000);

    assert_eq!(
        before - state.cursor,
        usize::try_from(super::MAX_REPEATS_PER_FRAME).expect("BUG: a handful fits"),
        "the stall's other repeats are dropped, not replayed"
    );
}

#[test]
fn a_held_arrow_repeats_one_step_at_a_time() {
    let mut state = sixty_letters();
    let key = id_of(|code| code == KeyCode::CursorLeft);
    held_for(&mut state, &key, 16);
    let repeats = DELETE_ACCELERATE_AT + 5;
    held_through(
        &mut state,
        &key,
        KEY_REPEAT_START_MS + (repeats - 1) * KEY_REPEAT_INTERVAL_MS,
    );

    assert_eq!(
        60 - state.cursor,
        usize::try_from(repeats).expect("BUG: a few dozen fits"),
        "an arrow steps one character a repeat, however long it is held"
    );
}

#[test]
fn a_held_letter_does_not_repeat() {
    let mut state = sixty_letters();
    let key = id_of(|code| code == KeyCode::Char('q'));
    held_for(&mut state, &key, 16);
    held_for(&mut state, &key, 2_000);

    assert_eq!(
        state.text.len(),
        60,
        "a letter opens its alternates instead"
    );
}

#[test]
fn a_host_waiting_for_the_next_change_wakes_for_the_next_repeat() {
    let mut state = sixty_letters();
    let key = backspace_key();
    held_for(&mut state, &key, 16);
    let applied = held_for(&mut state, &key, KEY_REPEAT_START_MS + 20);

    assert_eq!(
        applied.next_change_in_ms,
        KEY_REPEAT_INTERVAL_MS - 20,
        "the next repeat comes before the cursor next blinks"
    );
}
