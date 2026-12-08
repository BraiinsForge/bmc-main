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

use super::*;
use crate::interaction::TouchEvent;

/// A 100 px viewport over two 100 px rows,
/// each as wide as the viewport and touchable.
fn touchable_rows() -> Node {
    let row = |key: &str| Node::Canvas {
        props: PropsData {
            width: 100.0,
            height: 100.0,
            ..PropsData::default()
        },
        touch_key: Some(key.to_owned()),
        draws: Vec::new(),
    };
    Node::Scroll {
        scroll_key: "list".to_owned(),
        props: PropsData::default(),
        children: vec![row("first"), row("second")],
    }
}

/// The key a finger going down at `(x, y)` presses on the frame `render_once` drew.
fn pressed_at(state: &mut WalkState, x: f32, y: f32) -> Option<String> {
    state.interaction.push_event(TouchEvent::Down { x, y });
    state.interaction.resolve_events();
    let pressed = state.interaction.pressed_key().map(str::to_owned);
    state.interaction.cancel_touch();
    pressed
}

#[test]
fn the_scrollbar_takes_the_touch_over_the_rows_it_is_drawn_over() {
    let mut renderer = KeyRecordingRenderer::default();
    let mut state = WalkState::default();
    render_once(&mut state, &mut renderer, &touchable_rows());

    assert_eq!(
        pressed_at(&mut state, 95.0, 50.0),
        Some(format!("list{}", super::super::paint::SCROLLBAR_KEY_SUFFIX))
    );
}

#[test]
fn a_row_takes_the_touch_over_its_scroll_container() {
    let mut renderer = KeyRecordingRenderer::default();
    let mut state = WalkState::default();
    render_once(&mut state, &mut renderer, &touchable_rows());

    assert_eq!(pressed_at(&mut state, 50.0, 50.0).as_deref(), Some("first"));
}

#[test]
fn a_row_scrolled_up_past_its_viewport_leaves_the_header_above_it_the_touch() {
    let mut renderer = KeyRecordingRenderer::default();
    let mut state = WalkState::default();
    let canvas = |key: &str, height: f32| Node::Canvas {
        props: PropsData {
            width: 100.0,
            height,
            ..PropsData::default()
        },
        touch_key: Some(key.to_owned()),
        draws: Vec::new(),
    };
    let tree = Node::Column(
        PropsData::default(),
        vec![
            canvas("header", 30.0),
            Node::Scroll {
                scroll_key: "list".to_owned(),
                props: PropsData {
                    height: 70.0,
                    ..PropsData::default()
                },
                children: vec![canvas("first", 50.0), canvas("second", 100.0)],
            },
        ],
    );
    state.scroll_states.insert(
        "list".to_owned(),
        crate::ScrollState {
            scroll_offset: 40.0,
        },
    );
    render_once(&mut state, &mut renderer, &tree);

    assert_eq!(
        pressed_at(&mut state, 50.0, 10.0).as_deref(),
        Some("header"),
        "the first row's top runs on above the viewport, under the header"
    );
}
