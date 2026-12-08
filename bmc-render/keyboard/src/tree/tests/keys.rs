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

//! Taps on the keys, the bar's buttons and what confirming hands back.

use super::*;

#[test]
fn every_key_and_the_bar_are_touchable_with_ok_only_beside_a_return_key() {
    let keys: usize = ALL_LAYOUTS[0]
        .active_rows(LayerId::Letters, false)
        .iter()
        .map(|row| row.len())
        .sum();
    let bar_of = |state: KeyboardState| {
        let mut found = Vec::new();
        touch_keys(&keyboard().build(&state, None), &mut found);
        let bar: Vec<&str> = [CANCEL_KEY, FIELD_KEY, CONFIRM_KEY]
            .into_iter()
            .filter(|bar| found.iter().any(|key| key == bar))
            .collect();
        (found.len() - keys, bar)
    };

    assert_eq!(
        (bar_of(state()), bar_of(multiline())),
        (
            (2, vec![CANCEL_KEY, FIELD_KEY]),
            (3, vec![CANCEL_KEY, FIELD_KEY, CONFIRM_KEY]),
        ),
        "the Enter slot confirms, or it is Return and OK sits in the bar"
    );
}

#[test]
fn a_tap_on_a_letter_types_it() {
    let mut state = state();

    let applied = apply(
        &mut state,
        tapped(&id_of(|code| code == KeyCode::Char('q'))),
    );

    assert!(matches!(applied.result, KeyboardResult::Editing));
    assert_eq!(state.text, "q");
}

#[test]
fn a_number_pad_key_types_its_digit_whatever_the_layout() {
    let seven = number_pad_touch_key(|code| code == KeyCode::Char('7'))
        .expect("BUG: the number pad has a 7");
    for layout in ALL_LAYOUTS {
        let mut state = KeyboardState::for_number("", "Port", "Digits only");
        let tree = KeyboardTree {
            layout,
            ..keyboard()
        };
        let _ = apply_on(&tree, &mut state, tapped(&seven));
        assert_eq!(state.text, "7", "{}", layout.name);
    }
}

#[test]
fn the_number_pad_offers_exactly_its_own_keys() {
    let mut found = Vec::new();
    touch_keys(
        &keyboard().build(
            &KeyboardState::for_pin("", "Alarm code", "Digits only"),
            None,
        ),
        &mut found,
    );
    found.retain(|key| ![CANCEL_KEY, FIELD_KEY, SHOW_KEY].contains(&key.as_str()));
    found.sort();
    let mut pad: Vec<String> = (0_u8..)
        .zip(NUMBER_PAD)
        .flat_map(|(row, keys)| {
            (0_u8..)
                .zip(keys.iter())
                .map(move |(col, _)| key_id(row, col))
        })
        .collect();
    pad.sort();
    assert_eq!(found, pad);
}

#[test]
fn cancel_after_typing_hands_no_text_back() {
    let mut state = KeyboardState::for_password("secret", "Wi-Fi password", "Password");
    type_text(&mut state, "typo");

    let applied = apply(&mut state, tapped(CANCEL_KEY));

    assert!(
        matches!(applied.result, KeyboardResult::Cancelled),
        "the host keeps its own text: {:?}",
        applied.result
    );
}

#[test]
fn ok_hands_back_exactly_the_typed_text() {
    let mut state = KeyboardState::for_multiline_text("secret", "Note", "Text");

    let result = apply(&mut state, tapped(CONFIRM_KEY)).result;

    assert!(
        matches!(&result, KeyboardResult::Confirmed(text) if text == "secret"),
        "{result:?}"
    );
}

/// The face colour and the texts of the key whose canvas takes `id`'s touches.
fn key_face(node: &Node, id: &str) -> Option<(Color, Vec<String>)> {
    let (Node::Column(props, children)
    | Node::Row(props, children)
    | Node::Center(props, children)) = node
    else {
        return None;
    };
    let texts = children.iter().find_map(|child| {
        let Node::Canvas {
            touch_key: Some(key),
            draws,
            ..
        } = child
        else {
            return None;
        };
        (key == id).then(|| {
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
        })
    });
    texts
        .map(|texts| (props.background, texts))
        .or_else(|| children.iter().find_map(|child| key_face(child, id)))
}

#[test]
fn the_enter_slot_is_the_confirm_key_worded_by_the_screen() {
    let enter = id_of(|code| code == KeyCode::Enter);
    let face_of = |state: KeyboardState| {
        let state = state.with_confirm_label("Connect");
        key_face(&keyboard().build(&state, None), &enter).expect("BUG: the layout has Enter")
    };
    let KeyStyle::Flat { bg: confirm_bg, .. } = KeyboardTheme::CARBON_DARK.confirm else {
        panic!("BUG: the dark theme's confirm style is flat");
    };

    let as_return = face_of(multiline()).1;
    assert_eq!(
        (
            face_of(state()),
            as_return.iter().any(|text| text == "Connect")
        ),
        ((confirm_bg, vec!["Connect".to_owned()]), false),
        "confirming, the slot wears OK's colour and the screen's word, as Return neither: \
         {as_return:?}"
    );
}

#[test]
fn the_field_runs_to_the_bar_end_unless_ok_sits_there() {
    let gap_after_field = |mut state: KeyboardState| {
        // The first frame measures the bar's labels, which size OK.
        apply(&mut state, KeyboardInput::default());
        let geometry = keyboard().geometry(&state);
        (geometry.bar.x + geometry.bar.w) - (geometry.field.x + geometry.field.w)
    };
    let (confirming, returning) = (gap_after_field(state()), gap_after_field(multiline()));

    assert!(
        confirming.abs() < 0.01 && returning > 0.0,
        "the field takes OK's place when the Enter slot confirms: \
         {confirming} px left over, {returning} px with OK"
    );
}

#[test]
fn rewording_ok_resizes_it() {
    let mut state = multiline();
    apply(&mut state, KeyboardInput::default());
    let measured = |state: &KeyboardState| {
        keyboard()
            .geometry(state)
            .confirm_w
            .expect("BUG: a frame measures OK")
    };
    let short = measured(&state);
    state.confirm_label = "Connect to Wi-Fi".to_owned();
    apply(&mut state, KeyboardInput::default());
    let long = measured(&state);

    assert!(
        long > short,
        "OK is as wide as its label, however often it is reworded: {short} then {long}"
    );
}

#[test]
fn a_long_cancel_label_widens_its_button() {
    let mut state = state();
    apply(&mut state, KeyboardInput::default());
    let measured = |state: &KeyboardState| {
        keyboard()
            .geometry(state)
            .cancel_w
            .expect("BUG: a frame measures Cancel")
    };
    let short = measured(&state);
    state.cancel_label = "Zrušit zadávání".to_owned();
    apply(&mut state, KeyboardInput::default());
    let long = measured(&state);

    assert!(
        long > short,
        "Cancel is as wide as the label the host gave it: {short} then {long}"
    );
}

#[test]
fn enter_confirms_a_line_of_text() {
    let mut state = state();
    apply(
        &mut state,
        tapped(&id_of(|code| code == KeyCode::Char('a'))),
    );

    let result = apply(&mut state, tapped(&id_of(|code| code == KeyCode::Enter))).result;

    assert!(
        matches!(&result, KeyboardResult::Confirmed(text) if text == "a"),
        "{result:?}"
    );
}

#[test]
fn a_confirm_that_needs_text_does_nothing_on_an_empty_field() {
    let mut state = KeyboardState {
        confirm_rule: crate::ConfirmRule::NeedsText,
        ..password()
    };
    let enter = id_of(|code| code == KeyCode::Enter);

    let empty = apply(&mut state, tapped(&enter)).result;
    type_text(&mut state, "pass");
    let typed = apply(&mut state, tapped(&enter)).result;

    assert!(matches!(empty, KeyboardResult::Editing), "{empty:?}");
    assert!(
        matches!(&typed, KeyboardResult::Confirmed(text) if text == "pass"),
        "{typed:?}"
    );
}

#[test]
fn a_confirm_that_needs_text_wears_the_plain_keys_colours_until_there_is_some() {
    let enter = id_of(|code| code == KeyCode::Enter);
    let enter_fill = |state: &KeyboardState| {
        key_fill(&keyboard().build(state, None), &enter).expect("BUG: the Enter key is drawn")
    };
    let mut state = KeyboardState {
        confirm_rule: crate::ConfirmRule::NeedsText,
        ..password()
    };
    let blocked = enter_fill(&state);
    type_text(&mut state, "p");

    assert_ne!(blocked, enter_fill(&state));
}

#[test]
fn enter_types_a_newline_in_multiline_text() {
    let mut state = multiline();

    let result = apply(&mut state, tapped(&id_of(|code| code == KeyCode::Enter))).result;

    assert!(matches!(result, KeyboardResult::Editing), "{result:?}");
    assert_eq!(state.text, "\n");
}
