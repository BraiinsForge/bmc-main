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

use super::{InteractionState, MAX_PENDING_TOUCH_EVENTS, RegionHit, Stroke, StrokeEnd};
use crate::interaction::{Rect, TouchEvent};

fn assert_valid_touch_sequence(events: &std::collections::VecDeque<TouchEvent>) {
    let mut touch_active = false;

    for event in events {
        match event {
            TouchEvent::Down { .. } => {
                assert!(!touch_active, "unexpected nested touch down in queue");
                touch_active = true;
            }
            TouchEvent::Up | TouchEvent::Cancel => {
                assert!(touch_active, "unexpected terminal touch event in queue");
                touch_active = false;
            }
            TouchEvent::Move { .. } | TouchEvent::Scroll { .. } => {}
        }
    }
}

#[test]
fn coordinate_less_up_uses_last_touch_position_for_click() {
    let bounds = Rect::new(50.0, 20.0, 100.0, 40.0);
    let mut state = InteractionState::new();

    assert!(!state.button("btn", bounds));

    state.push_event(TouchEvent::Down { x: 80.0, y: 35.0 });
    state.push_event(TouchEvent::Move { x: 90.0, y: 40.0 });
    state.push_event(TouchEvent::Up);
    state.begin_frame();

    let (clicked, pos) = state.button_with_pos("btn", bounds);
    assert!(clicked);
    assert_eq!(pos, Some((40.0, 20.0)));
}

#[test]
fn a_click_resolved_before_the_walk_reports_the_region_the_last_frame_drew() {
    let bounds = Rect::new(50.0, 20.0, 100.0, 40.0);
    let mut state = InteractionState::new();
    assert!(!state.button("btn", bounds));

    state.push_event(TouchEvent::Down { x: 80.0, y: 35.0 });
    state.push_event(TouchEvent::Up);
    state.resolve_events();

    assert_eq!(
        state.take_click(),
        Some(RegionHit {
            key: "btn".to_owned(),
            bounds,
            local: (30.0, 15.0),
        })
    );
}

#[test]
fn a_taken_click_is_not_reported_again_by_the_walk() {
    let bounds = Rect::new(50.0, 20.0, 100.0, 40.0);
    let mut state = InteractionState::new();
    assert!(!state.button("btn", bounds));

    state.push_event(TouchEvent::Down { x: 80.0, y: 35.0 });
    state.push_event(TouchEvent::Up);
    state.resolve_events();
    let _ = state.take_click();
    state.begin_walk();

    assert!(
        !state.button("btn", bounds),
        "the caller already acted on this click"
    );
}

#[test]
fn held_follows_the_finger_until_it_lifts() {
    let bounds = Rect::new(50.0, 20.0, 100.0, 40.0);
    let mut state = InteractionState::new();
    assert!(!state.button("slider", bounds));

    state.push_event(TouchEvent::Down { x: 80.0, y: 35.0 });
    state.push_event(TouchEvent::Move { x: 120.0, y: 30.0 });
    state.resolve_events();
    assert_eq!(
        state.held().map(|hit| (hit.key, hit.local)),
        Some(("slider".to_owned(), (70.0, 10.0)))
    );

    state.push_event(TouchEvent::Up);
    state.resolve_events();
    assert_eq!(state.held(), None);
}

const SLIDER: Rect = Rect {
    x: 50.0,
    y: 20.0,
    w: 100.0,
    h: 40.0,
};

fn on_slider() -> InteractionState {
    let mut state = InteractionState::new();
    assert!(!state.button("slider", SLIDER));
    state
}

fn stroke(began: bool, path: &[(f32, f32)], end: StrokeEnd) -> Stroke {
    Stroke {
        key: "slider".to_owned(),
        bounds: SLIDER,
        began,
        path: path.to_vec(),
        end,
    }
}

#[test]
fn a_stroke_runs_from_where_it_went_down_to_where_it_lifted() {
    let mut state = on_slider();
    state.push_event(TouchEvent::Down { x: 80.0, y: 35.0 });
    state.push_event(TouchEvent::Move { x: 90.0, y: 35.0 });
    state.push_event(TouchEvent::Move { x: 120.0, y: 30.0 });
    state.push_event(TouchEvent::Up);
    state.resolve_events();

    assert_eq!(
        state.strokes(),
        [stroke(
            true,
            &[(30.0, 15.0), (70.0, 10.0)],
            StrokeEnd::LiftedOn
        )],
        "the queue keeps only the last of moves in a row"
    );
}

#[test]
fn a_stroke_held_into_the_next_frame_goes_on_from_where_it_was_left() {
    let mut state = on_slider();
    state.push_event(TouchEvent::Down { x: 80.0, y: 35.0 });
    state.push_event(TouchEvent::Move { x: 100.0, y: 35.0 });
    state.resolve_events();
    state.push_event(TouchEvent::Move { x: 130.0, y: 35.0 });
    state.push_event(TouchEvent::Up);
    state.resolve_events();

    assert_eq!(
        state.strokes(),
        [stroke(
            false,
            &[(50.0, 15.0), (80.0, 15.0)],
            StrokeEnd::LiftedOn
        )]
    );
}

#[test]
fn a_lift_and_a_new_press_in_one_frame_are_two_strokes() {
    let mut state = on_slider();
    state.push_event(TouchEvent::Down { x: 80.0, y: 35.0 });
    state.push_event(TouchEvent::Up);
    state.push_event(TouchEvent::Down { x: 60.0, y: 25.0 });
    state.resolve_events();

    assert_eq!(
        state.strokes(),
        [
            stroke(true, &[(30.0, 15.0)], StrokeEnd::LiftedOn),
            stroke(true, &[(10.0, 5.0)], StrokeEnd::Held),
        ]
    );
}

#[test]
fn a_stroke_lifted_off_its_region_ends_off_it() {
    let mut state = on_slider();
    state.push_event(TouchEvent::Down { x: 80.0, y: 35.0 });
    state.push_event(TouchEvent::Move { x: 300.0, y: 35.0 });
    state.push_event(TouchEvent::Up);
    state.resolve_events();

    assert_eq!(
        state.strokes(),
        [stroke(
            true,
            &[(30.0, 15.0), (250.0, 15.0)],
            StrokeEnd::LiftedOff
        )],
        "it keeps following the finger past the region's edge"
    );
}

#[test]
fn a_press_on_no_region_makes_no_stroke() {
    let mut state = on_slider();
    state.push_event(TouchEvent::Down { x: 300.0, y: 35.0 });
    state.push_event(TouchEvent::Move { x: 80.0, y: 35.0 });
    state.resolve_events();

    assert_eq!(state.strokes(), []);
}

/// The region a finger going down at `(x, y)` presses.
fn pressed_at(state: &mut InteractionState, x: f32, y: f32) -> Option<String> {
    state.push_event(TouchEvent::Down { x, y });
    state.resolve_events();
    let pressed = state.pressed_key().map(str::to_owned);
    state.cancel_touch();
    pressed
}

#[test]
fn a_region_registered_later_takes_the_touch_however_large() {
    let mut state = InteractionState::new();
    state.button("key", Rect::new(0.0, 40.0, 120.0, 70.0));
    state.button("thumb", Rect::new(20.0, 20.0, 200.0, 200.0));

    assert_eq!(
        pressed_at(&mut state, 50.0, 60.0).as_deref(),
        Some("thumb"),
        "the thumb is painted over the key"
    );
}

#[test]
fn a_region_scrolled_out_of_its_viewport_takes_no_touch() {
    let mut state = InteractionState::new();
    state.button("header", Rect::new(0.0, 0.0, 100.0, 20.0));
    state.with_clip(Rect::new(0.0, 20.0, 100.0, 80.0), |state| {
        state.button("row", Rect::new(0.0, 0.0, 100.0, 50.0));
    });

    assert_eq!(
        (
            pressed_at(&mut state, 50.0, 10.0),
            pressed_at(&mut state, 50.0, 30.0)
        ),
        (Some("header".to_owned()), Some("row".to_owned())),
        "the row's part above the viewport is hidden under the header"
    );
}

#[test]
fn the_regions_offered_are_what_their_viewports_show() {
    let mut state = InteractionState::new();
    state.with_clip(Rect::new(0.0, 20.0, 100.0, 80.0), |state| {
        state.button("half", Rect::new(0.0, 0.0, 100.0, 50.0));
        state.button("hidden", Rect::new(0.0, 120.0, 100.0, 50.0));
    });

    let regions: Vec<_> = state.hit_regions().collect();
    assert_eq!(
        regions,
        [("half", Rect::new(0.0, 20.0, 100.0, 30.0))],
        "a play aiming at a region must land where a finger could"
    );
}

#[test]
fn a_region_left_out_of_a_second_walk_keeps_its_place_over_the_first() {
    let mut state = InteractionState::new();
    state.button("under", Rect::new(0.0, 0.0, 100.0, 100.0));
    state.button("over", Rect::new(0.0, 0.0, 40.0, 40.0));
    state.button("under", Rect::new(0.0, 0.0, 100.0, 100.0));

    assert_eq!(
        pressed_at(&mut state, 10.0, 10.0).as_deref(),
        Some("over"),
        "walking `under` again does not raise it over what the first walk painted above it"
    );
}

#[test]
fn unconsumed_click_expires_at_the_next_frame() {
    let bounds = Rect::new(50.0, 20.0, 100.0, 40.0);
    let mut state = InteractionState::new();

    assert!(!state.button("btn", bounds));

    state.push_event(TouchEvent::Down { x: 80.0, y: 35.0 });
    state.push_event(TouchEvent::Up);
    state.begin_frame();

    // The frame right after the tap does not draw the button (it paged
    // away or its view switched); the click must not survive into later
    // frames and fire as spontaneous navigation.
    state.begin_frame();

    let (clicked, pos) = state.button_with_pos("btn", bounds);
    assert!(!clicked);
    assert_eq!(pos, None);
}

#[test]
fn a_frame_keeps_the_events_it_processed_and_the_next_one_forgets_them() {
    let mut state = InteractionState::new();

    state.push_event(TouchEvent::Down { x: 80.0, y: 35.0 });
    state.push_event(TouchEvent::Up);
    state.begin_frame();
    assert!(matches!(
        state.frame_events(),
        [TouchEvent::Down { .. }, TouchEvent::Up]
    ));

    state.begin_frame();
    assert!(state.frame_events().is_empty());
}

#[test]
fn an_event_pushed_after_a_frame_waits_for_the_next_one() {
    let mut state = InteractionState::new();

    state.push_event(TouchEvent::Down { x: 80.0, y: 35.0 });
    state.begin_frame();
    state.push_event(TouchEvent::Up);
    assert!(matches!(state.frame_events(), [TouchEvent::Down { .. }]));

    state.begin_frame();
    assert!(matches!(state.frame_events(), [TouchEvent::Up]));
}

#[test]
fn a_cancel_drops_the_events_the_last_frame_processed() {
    let mut state = InteractionState::new();

    state.push_event(TouchEvent::Down { x: 80.0, y: 35.0 });
    state.begin_frame();
    state.cancel_touch();

    assert!(state.frame_events().is_empty());
}

#[test]
fn cancel_clears_pressed_state_without_emitting_click() {
    let bounds = Rect::new(50.0, 20.0, 100.0, 40.0);
    let mut state = InteractionState::new();

    assert!(!state.button("btn", bounds));

    state.push_event(TouchEvent::Down { x: 80.0, y: 35.0 });
    state.push_event(TouchEvent::Move { x: 90.0, y: 40.0 });
    state.push_event(TouchEvent::Cancel);
    state.begin_frame();

    assert!(!state.is_pressed("btn"));
    assert_eq!(state.get_drag_pos("btn", bounds), None);

    let (clicked, pos) = state.button_with_pos("btn", bounds);
    assert!(!clicked);
    assert_eq!(pos, None);
}

#[test]
fn cancel_touch_immediately_drops_active_and_queued_input() {
    let bounds = Rect::new(50.0, 20.0, 100.0, 40.0);
    let mut state = InteractionState::new();

    assert!(!state.button("btn", bounds));
    state.push_event(TouchEvent::Down { x: 80.0, y: 35.0 });
    state.begin_frame();
    assert!(state.is_pressed("btn"));

    state.push_event(TouchEvent::Up);
    state.cancel_touch();

    assert!(!state.is_pressed("btn"));
    assert!(!state.has_pending_events());
    state.begin_frame();
    assert!(
        !state.button("btn", bounds),
        "cancelled input must not click"
    );
}

#[test]
fn move_flood_stays_bounded_and_keeps_latest_position() {
    let bounds = Rect::new(0.0, 0.0, 500.0, 500.0);
    let mut state = InteractionState::new();

    assert!(!state.button("btn", bounds));

    state.push_event(TouchEvent::Down { x: 40.0, y: 50.0 });

    let mut expected_pos = (40.0, 50.0);
    for idx in 0..(MAX_PENDING_TOUCH_EVENTS * 4) {
        #[expect(
            clippy::cast_precision_loss,
            reason = "test range is <256 iterations; idx fits in f32 mantissa exactly"
        )]
        let step = idx as f32;
        let x = 60.0 + step;
        let y = 90.0 + step;
        state.push_event(TouchEvent::Move { x, y });
        expected_pos = (x, y);
        assert!(state.event_queue.len() <= MAX_PENDING_TOUCH_EVENTS);
    }

    state.push_event(TouchEvent::Up);
    assert!(state.event_queue.len() <= MAX_PENDING_TOUCH_EVENTS);

    state.begin_frame();

    let (clicked, pos) = state.button_with_pos("btn", bounds);
    assert!(clicked);
    assert_eq!(pos, Some(expected_pos));
}

#[test]
fn saturated_queue_evicts_motion_before_control_edge() {
    let mut state = InteractionState::new();
    state
        .event_queue
        .push_back(TouchEvent::Down { x: 10.0, y: 20.0 });
    state
        .event_queue
        .push_back(TouchEvent::Move { x: 15.0, y: 25.0 });

    while state.event_queue.len() < MAX_PENDING_TOUCH_EVENTS {
        state.event_queue.push_back(TouchEvent::Up);
    }

    state.push_event(TouchEvent::Down { x: 30.0, y: 40.0 });

    assert_eq!(state.event_queue.len(), MAX_PENDING_TOUCH_EVENTS);
    assert!(
        !state
            .event_queue
            .iter()
            .any(|event| matches!(event, TouchEvent::Move { .. }))
    );
    assert!(matches!(
        state.event_queue.front(),
        Some(TouchEvent::Down { x: 10.0, y: 20.0 })
    ));
    assert!(matches!(
        state.event_queue.back(),
        Some(TouchEvent::Down { x: 30.0, y: 40.0 })
    ));
}

#[test]
fn queue_overflow_preserves_complete_down_up_sequences() {
    let mut state = InteractionState::new();

    for idx in 0..(MAX_PENDING_TOUCH_EVENTS * 4) {
        #[expect(
            clippy::cast_precision_loss,
            reason = "test loop indices are tiny and exactly representable"
        )]
        let x = idx as f32;
        state.push_event(TouchEvent::Down { x, y: 0.0 });
        state.push_event(TouchEvent::Up);
    }

    assert!(state.event_queue.len() <= MAX_PENDING_TOUCH_EVENTS);
    assert_valid_touch_sequence(&state.event_queue);
}

#[test]
fn queue_overflow_preserves_complete_down_cancel_sequences() {
    let mut state = InteractionState::new();

    for idx in 0..(MAX_PENDING_TOUCH_EVENTS * 4) {
        #[expect(
            clippy::cast_precision_loss,
            reason = "test loop indices are tiny and exactly representable"
        )]
        let x = idx as f32;
        state.push_event(TouchEvent::Down { x, y: 0.0 });
        state.push_event(TouchEvent::Cancel);
    }

    assert!(state.event_queue.len() <= MAX_PENDING_TOUCH_EVENTS);
    assert_valid_touch_sequence(&state.event_queue);
}
