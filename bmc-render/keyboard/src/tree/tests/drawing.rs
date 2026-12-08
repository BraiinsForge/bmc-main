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

//! A key's press and fade, and what each frame repaints.

use super::*;

#[test]
fn a_held_key_draws_its_press_kept_still() {
    let id = id_of(|code| code == KeyCode::Char('q'));
    let alphas = key_alphas(&keyboard().build(&state(), Some(&id)), &id);

    assert!(
        !alphas.is_empty() && alphas.iter().all(|&alpha| alpha == KEPT),
        "the pressed face and label, held at full alpha: {alphas:?}"
    );
}

#[test]
fn a_released_key_fades_as_a_tree_animation_the_frames_replay() {
    let mut state = state();
    let id = id_of(|code| code == KeyCode::Char('q'));
    apply(&mut state, tapped(&id));
    let alphas = key_alphas(&keyboard().build(&state, None), &id);

    assert!(
        !alphas.is_empty()
            && alphas
                .iter()
                .all(|&alpha| alpha == (1.0, 0.0, RELEASE_FADE_MS)),
        "the pressed face and label fade out: {alphas:?}"
    );
    let mid_fade = apply(&mut state, KeyboardInput::default());
    assert!(
        !mid_fade.redraw,
        "the animation, not a rebuild, carries the fade"
    );
}

#[test]
fn a_rebuild_after_the_fade_draws_the_key_at_rest() {
    let mut state = state();
    let id = id_of(|code| code == KeyCode::Char('q'));
    apply(&mut state, tapped(&id));
    for _ in 0..frames(RELEASE_FADE_MS) {
        apply(&mut state, KeyboardInput::default());
    }

    assert_eq!(key_alphas(&keyboard().build(&state, None), &id), []);
}

#[test]
fn a_frame_repaints_only_the_text_field_and_the_lit_key() {
    let mut state = state();
    apply(&mut state, KeyboardInput::default());
    let id = id_of(|code| code == KeyCode::Char('q'));
    let key = placed_rect(&keyboard(), &state, &id);
    let geometry = keyboard().geometry(&state);
    let at_rest = damage(&keyboard().build(&state, None));
    let held = damage(&keyboard().build(&state, Some(&id)));

    assert!(
        at_rest.iter().all(|rect| within(rect, geometry.field)),
        "at rest only the cursor repaints: {at_rest:?}"
    );
    assert!(
        held.iter().any(|rect| within(rect, key))
            && held
                .iter()
                .all(|rect| within(rect, key) || within(rect, geometry.field)),
        "a press repaints its key and nothing else: {held:?}"
    );
}

#[test]
fn a_press_and_its_fade_leave_the_static_layer_as_it_was() {
    let mut state = state();
    let id = id_of(|code| code == KeyCode::Char('q'));
    let at_rest = static_key(&keyboard().build(&state, None));
    let held = static_key(&keyboard().build(&state, Some(&id)));

    apply(&mut state, tapped(&id));
    let fading = static_key(&keyboard().build(&state, None));
    for _ in 0..frames(RELEASE_FADE_MS) {
        apply(&mut state, KeyboardInput::default());
    }
    let settled = static_key(&keyboard().build(&state, None));

    assert_eq!(
        (held == at_rest, fading == settled),
        (true, true),
        "only dynamic draws follow the finger, so no press patches the layer"
    );
}

#[test]
fn a_blink_leaves_the_static_layer_as_it_was() {
    let mut state = state();
    apply(&mut state, KeyboardInput::default());
    let shown = keyboard().build(&state, None);
    for _ in 0..frames(crate::CURSOR_BLINK_MS) {
        apply(&mut state, KeyboardInput::default());
    }
    assert!(
        !state.cursor_shown(),
        "BUG: a blink's time hides the cursor"
    );
    let hidden = keyboard().build(&state, None);

    assert_eq!(
        static_key(&hidden),
        static_key(&shown),
        "a blink must not capture the static layer anew"
    );
}
