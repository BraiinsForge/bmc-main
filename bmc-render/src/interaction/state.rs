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

//! Interaction state for immediate-mode UI.

use std::collections::{HashMap, VecDeque};

use super::types::{ActionEvent, Rect, TouchEvent};

/// Upper bound for queued hosted touch events while a widget is not rendering.
///
/// The queue lives inside the WASM runtime, downstream of the compositor. When
/// widgets stall, we preserve control edges (`Down`/`Up`/`Cancel`) and coalesce
/// or evict older motion events before dropping edges as a last resort.
const MAX_PENDING_TOUCH_EVENTS: usize = 64;

/// A touch on a registered region.
#[derive(Debug, Clone, PartialEq)]
pub struct RegionHit {
    pub key: String,
    pub bounds: Rect,
    /// Where the finger is, relative to the region's top-left corner.
    pub local: (f32, f32),
}

impl RegionHit {
    fn new(key: String, bounds: Rect, pos: (f32, f32)) -> Self {
        Self {
            key,
            bounds,
            local: local_to(bounds, pos),
        }
    }
}

fn local_to(bounds: Rect, (x, y): (f32, f32)) -> (f32, f32) {
    (x - bounds.x, y - bounds.y)
}

/// How a [`Stroke`] stands at the end of the events it covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrokeEnd {
    /// The finger is still down.
    Held,
    /// It lifted on the region it went down on,
    /// which clicks that region.
    LiftedOn,
    /// It lifted anywhere else.
    LiftedOff,
    /// The touch was cancelled, or a new one
    /// went down without it lifting.
    Cancelled,
}

/// One finger's contact through the events [`InteractionState::resolve_events`]
/// last took, on the region it went down on.
#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    pub key: String,
    pub bounds: Rect,
    /// Whether it went down in these events,
    /// rather than in an earlier frame's.
    pub began: bool,
    /// Where the finger was, in order and relative to the region's top-left
    /// corner, from where it went down, or where the last frame left it.
    /// Moves in a row are queued as their last, so only those positions remain.
    pub path: Vec<(f32, f32)>,
    pub end: StrokeEnd,
}

/// Manages interaction state for immediate-mode UI pattern.
#[derive(Debug)]
pub struct InteractionState {
    /// Hit regions registered this frame (cleared each frame).
    hit_regions: HashMap<String, Rect>,

    /// Pending touch events.
    event_queue: VecDeque<TouchEvent>,

    /// The events `begin_frame` last processed.
    frame_events: Vec<TouchEvent>,

    /// Those events, one entry per finger contact on a region.
    strokes: Vec<Stroke>,

    /// Element where touch started (for click detection).
    touch_down_key: Option<String>,

    /// Pending click to be consumed by matching button().
    pending_click: Option<String>,

    /// Click position (absolute) for the pending click.
    pending_click_pos: Option<(f32, f32)>,

    /// Last touch position for drag tracking.
    last_touch_pos: Option<(f32, f32)>,

    /// Accumulated drag delta for the current frame (y-axis for scrolling).
    drag_delta_y: f32,

    /// Position of the last scroll event (for hit-testing which container to scroll).
    scroll_pos: Option<(f32, f32)>,

    /// Scroll containers that have already taken this frame's drag. Cleared
    /// each frame; see [`InteractionState::take_scroll_delta`].
    scrolled_this_frame: Vec<String>,

    /// High-level interaction events consumed this frame (clicks, scrolls).
    /// Populated during render when widgets consume input. Cleared each frame.
    pub action_log: Vec<ActionEvent>,
}

impl InteractionState {
    #[must_use]
    pub fn new() -> Self {
        Self {
            hit_regions: HashMap::new(),
            event_queue: VecDeque::new(),
            frame_events: Vec::new(),
            strokes: Vec::new(),
            touch_down_key: None,
            pending_click: None,
            pending_click_pos: None,
            last_touch_pos: None,
            drag_delta_y: 0.0,
            scroll_pos: None,
            scrolled_this_frame: Vec::new(),
            action_log: Vec::new(),
        }
    }

    /// How many hit regions the current frame has registered so far.
    #[must_use]
    pub fn hit_region_count(&self) -> usize {
        self.hit_regions.len()
    }

    /// Start a frame: resolve the queued events, then clear the hit regions for the walk.
    pub fn begin_frame(&mut self) {
        self.resolve_events();
        self.begin_walk();
    }

    /// Hit-test the queued events against the regions the last frame drew.
    ///
    /// Those regions are the frame the finger touched, so this may run before the next tree is built,
    /// and the caller can act on a click in the frame that shows its result.
    pub fn resolve_events(&mut self) {
        self.drag_delta_y = 0.0;
        self.scroll_pos = None;

        // A click the previous frame's build did not consume is stale: its
        // button vanished (paged away, view switched) or was disabled. Drop
        // it so it cannot fire on a much later frame that redraws the key.
        self.pending_click = None;
        self.pending_click_pos = None;

        self.frame_events.clear();
        self.strokes.clear();
        if let Some(key) = self.touch_down_key.clone()
            && let Some(pos) = self.last_touch_pos
        {
            self.open_stroke(key, pos, false);
        }
        while let Some(event) = self.event_queue.pop_front() {
            self.frame_events.push(event);
            match event {
                TouchEvent::Down { x, y } => {
                    self.end_stroke(StrokeEnd::Cancelled);
                    self.touch_down_key = self.hit_test(x, y);
                    self.last_touch_pos = Some((x, y));
                    if let Some(key) = self.touch_down_key.clone() {
                        self.open_stroke(key, (x, y), true);
                    }
                }
                TouchEvent::Up => {
                    // Use last known position for hit-testing the release.
                    // wl_touch::up does not carry coordinates.
                    if let Some(down_key) = &self.touch_down_key
                        && let Some((ux, uy)) = self.last_touch_pos
                        && self.hit_test(ux, uy).as_ref() == Some(down_key)
                    {
                        self.pending_click = Some(down_key.clone());
                        self.pending_click_pos = Some((ux, uy));
                        self.end_stroke(StrokeEnd::LiftedOn);
                    } else {
                        self.end_stroke(StrokeEnd::LiftedOff);
                    }

                    self.touch_down_key = None;
                    self.last_touch_pos = None;
                }
                TouchEvent::Cancel => {
                    self.end_stroke(StrokeEnd::Cancelled);
                    self.touch_down_key = None;
                    self.last_touch_pos = None;
                }
                TouchEvent::Move { x, y } => {
                    // Track drag delta for scrolling
                    if let Some((_last_x, last_y)) = self.last_touch_pos {
                        let dy = y - last_y;
                        self.drag_delta_y += dy;
                    }
                    self.last_touch_pos = Some((x, y));
                    if let Some(stroke) = self.open_stroke_mut() {
                        stroke.path.push(local_to(stroke.bounds, (x, y)));
                    }
                }
                TouchEvent::Scroll { x, y, delta_y } => {
                    // Mouse wheel scroll — store position for hit-testing.
                    self.drag_delta_y += delta_y;
                    self.scroll_pos = Some((x, y));
                }
            }
        }
    }

    /// Clear the hit regions, so the walk registers this frame's.
    pub fn begin_walk(&mut self) {
        self.scrolled_this_frame.clear();
        self.action_log.clear();
        self.hit_regions.clear();
    }

    /// Take the click [`Self::resolve_events`] found, so no button in the walk reports it again.
    /// Call it before [`Self::begin_walk`], which clears the regions the click hit.
    pub fn take_click(&mut self) -> Option<RegionHit> {
        let key = self.pending_click.take()?;
        let pos = self
            .pending_click_pos
            .take()
            .expect("BUG: a pending click always carries its position");
        let bounds = self
            .hit_regions
            .get(&key)
            .copied()
            .expect("BUG: a click is taken before the walk clears the region it hit");
        Some(RegionHit::new(key, bounds, pos))
    }

    /// Each finger's contact through the events [`Self::resolve_events`]
    /// last took, in order, on the regions the last frame drew.
    #[must_use]
    pub fn strokes(&self) -> &[Stroke] {
        &self.strokes
    }

    /// The region a finger is held on and where the finger is, as the last frame drew it.
    /// `None` after [`Self::begin_walk`] until the walk registers the region again.
    #[must_use]
    pub fn held(&self) -> Option<RegionHit> {
        let key = self.touch_down_key.as_ref()?;
        let pos = self.last_touch_pos?;
        let bounds = self.hit_regions.get(key).copied()?;
        Some(RegionHit::new(key.clone(), bounds, pos))
    }

    /// Push a touch event to be processed.
    pub fn push_event(&mut self, event: TouchEvent) {
        if self.try_coalesce_tail(event) {
            return;
        }

        if self.event_queue.len() >= MAX_PENDING_TOUCH_EVENTS {
            self.make_room_for(event);
        }

        self.event_queue.push_back(event);
    }

    /// Cancel the active gesture and drop its input:
    /// what is still pending, and what the last frame processed.
    pub fn cancel_touch(&mut self) {
        self.event_queue.clear();
        self.frame_events.clear();
        self.strokes.clear();
        self.touch_down_key = None;
        self.pending_click = None;
        self.pending_click_pos = None;
        self.last_touch_pos = None;
        self.drag_delta_y = 0.0;
        self.scroll_pos = None;
        self.action_log.clear();
    }

    /// Check if there are pending touch events to process.
    #[must_use]
    pub fn has_pending_events(&self) -> bool {
        !self.event_queue.is_empty()
    }

    /// The touch events the last `begin_frame` processed, in order.
    #[must_use]
    pub fn frame_events(&self) -> &[TouchEvent] {
        &self.frame_events
    }

    /// Register a hit region and check if it was clicked.
    /// Returns true if this element was clicked (consumes the click).
    pub fn button(&mut self, key: &str, bounds: Rect) -> bool {
        self.button_with_pos(key, bounds).0
    }

    /// Register a hit region and check if it was clicked, returning the
    /// click position relative to `bounds` as `(local_x, local_y)`.
    pub fn button_with_pos(&mut self, key: &str, bounds: Rect) -> (bool, Option<(f32, f32)>) {
        // Register hit region for future hit testing
        self.hit_regions.insert(key.to_owned(), bounds);

        // Check and consume pending click
        if self.pending_click.as_deref() == Some(key) {
            self.pending_click = None;
            let pos = self
                .pending_click_pos
                .take()
                .map(|(cx, cy)| (cx - bounds.x, cy - bounds.y));
            self.action_log.push(ActionEvent::Click {
                key: key.to_owned(),
                pos,
            });
            return (true, pos);
        }

        (false, None)
    }

    /// Check if a button is currently pressed (touch down on it).
    #[must_use]
    pub fn is_pressed(&self, key: &str) -> bool {
        self.touch_down_key.as_deref() == Some(key)
    }

    /// The element currently held down, if any.
    ///
    /// A pressed element paints differently while it is held, so this is part of
    /// the cached layer's key — see `partition::HostPaintState`.
    #[must_use]
    pub fn pressed_key(&self) -> Option<&str> {
        self.touch_down_key.as_deref()
    }

    /// Check if any touch is currently down (processed state).
    #[must_use]
    pub fn any_touch_down(&self) -> bool {
        self.touch_down_key.is_some()
    }

    /// Get the last known touch position in absolute coordinates.
    #[must_use]
    pub fn last_touch_pos(&self) -> Option<(f32, f32)> {
        self.last_touch_pos
    }

    /// Get the current drag position for an element (local to `bounds`).
    ///
    /// Returns `Some((local_x, local_y))` if the user is actively touching
    /// (finger down + moved) on the element identified by `key`.
    #[must_use]
    pub fn get_drag_pos(&self, key: &str, bounds: Rect) -> Option<(f32, f32)> {
        if self.touch_down_key.as_deref() == Some(key) {
            self.last_touch_pos
                .map(|(x, y)| (x - bounds.x, y - bounds.y))
        } else {
            None
        }
    }

    /// Get the accumulated scroll delta (y-axis) for this frame.
    /// Returns the delta if the touch/scroll started on the specified element.
    /// Positive = scroll down (content moves up), negative = scroll up.
    #[must_use]
    pub fn get_scroll_delta(&self, key: &str) -> f32 {
        // Return scroll delta if drag is happening on this element
        if self.touch_down_key.as_deref() == Some(key) || self.drag_delta_y != 0.0 {
            // For mouse wheel, we don't check the key since wheel events
            // should work when mouse is over any scroll region
            self.drag_delta_y
        } else {
            0.0
        }
    }

    /// `delta` the first time `key`'s container asks for it this frame,
    /// zero after that.
    ///
    /// The offset advances inside the walk, and a frame can walk a container
    /// more than once: a capture frame runs the tree twice, and the modal
    /// overlays are walked again after both passes. Applying the drag on every
    /// visit moves content at a multiple of the finger, and leaves the captured
    /// layer a delta behind the dynamic half.
    ///
    /// Per container rather than per frame, because one drag legitimately feeds
    /// every container under it — nested scroll regions share a wheel event —
    /// and a frame-wide latch would starve all but the first.
    pub fn take_scroll_delta(&mut self, key: &str, delta: f32) -> f32 {
        if delta == 0.0 || self.scrolled_this_frame.iter().any(|seen| seen == key) {
            return 0.0;
        }
        self.scrolled_this_frame.push(key.to_owned());
        delta
    }

    /// Get the scroll delta if the wheel event landed inside `bounds`.
    #[must_use]
    pub fn get_global_scroll_delta(&self) -> f32 {
        self.drag_delta_y
    }

    /// Get the scroll delta if the wheel event landed inside `bounds`.
    #[must_use]
    pub fn get_scroll_delta_in(&self, bounds: &super::Rect) -> f32 {
        if let Some((x, y)) = self.scroll_pos
            && bounds.contains(x, y)
        {
            self.drag_delta_y
        } else {
            0.0
        }
    }

    /// Look up the bounds of a registered element by its string ID.
    ///
    /// Returns `None` if no element with that ID was registered this frame.
    /// Note: hit regions are cleared at the start of each frame, so this must
    /// be called after a render pass.
    #[must_use]
    pub fn element_bounds(&self, id: &str) -> Option<Rect> {
        self.hit_regions.get(id).copied()
    }

    /// Return all registered hit region element IDs (sorted).
    #[must_use]
    pub fn element_ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = self.hit_regions.keys().map(String::as_str).collect();
        ids.sort_unstable();
        ids
    }

    /// Every registered hit region, by element ID, in no particular order.
    pub fn hit_regions(&self) -> impl Iterator<Item = (&str, Rect)> {
        self.hit_regions
            .iter()
            .map(|(key, rect)| (key.as_str(), *rect))
    }

    /// Hit test against registered regions.
    ///
    /// Returns the smallest (most specific) region containing the point.
    /// This ensures buttons inside scroll containers win over the scroll
    /// container's own hit region.
    #[must_use]
    pub fn hit_test(&self, x: f32, y: f32) -> Option<String> {
        let mut best: Option<(&str, f32)> = None;
        for (key, rect) in &self.hit_regions {
            if rect.contains(x, y) {
                let area = rect.area();
                if best.as_ref().is_none_or(|(_, best_area)| area < *best_area) {
                    best = Some((key, area));
                }
            }
        }
        best.map(|(key, _)| key.to_owned())
    }
}

impl Default for InteractionState {
    fn default() -> Self {
        Self::new()
    }
}

impl InteractionState {
    /// Start a stroke on `key` at `pos`, unless the last frame drew no such region.
    fn open_stroke(&mut self, key: String, pos: (f32, f32), began: bool) {
        let Some(bounds) = self.hit_regions.get(&key).copied() else {
            return;
        };
        self.strokes.push(Stroke {
            key,
            bounds,
            began,
            path: vec![local_to(bounds, pos)],
            end: StrokeEnd::Held,
        });
    }

    fn open_stroke_mut(&mut self) -> Option<&mut Stroke> {
        self.strokes
            .last_mut()
            .filter(|stroke| stroke.end == StrokeEnd::Held)
    }

    fn end_stroke(&mut self, end: StrokeEnd) {
        if let Some(stroke) = self.open_stroke_mut() {
            stroke.end = end;
        }
    }

    fn try_coalesce_tail(&mut self, event: TouchEvent) -> bool {
        match event {
            TouchEvent::Move { x, y } => {
                if let Some(TouchEvent::Move {
                    x: queued_x,
                    y: queued_y,
                }) = self.event_queue.back_mut()
                {
                    *queued_x = x;
                    *queued_y = y;
                    return true;
                }
            }
            TouchEvent::Scroll { x, y, delta_y } => {
                if let Some(TouchEvent::Scroll {
                    x: queued_x,
                    y: queued_y,
                    delta_y: queued_delta_y,
                }) = self.event_queue.back_mut()
                {
                    *queued_x = x;
                    *queued_y = y;
                    *queued_delta_y += delta_y;
                    return true;
                }
            }
            TouchEvent::Down { .. } | TouchEvent::Up | TouchEvent::Cancel => {}
        }

        false
    }

    fn make_room_for(&mut self, incoming: TouchEvent) {
        if self.evict_oldest_motion_event() {
            return;
        }

        if self.drop_oldest_completed_gesture() {
            return;
        }

        if matches!(incoming, TouchEvent::Cancel) {
            self.event_queue.clear();
            return;
        }

        let _ = self.event_queue.pop_front();
    }

    fn evict_oldest_motion_event(&mut self) -> bool {
        if let Some(index) = self.event_queue.iter().position(TouchEvent::is_motion_like) {
            let _ = self.event_queue.remove(index);
            return true;
        }

        false
    }

    fn drop_oldest_completed_gesture(&mut self) -> bool {
        let Some(end_index) = self
            .event_queue
            .iter()
            .position(|event| matches!(event, TouchEvent::Up | TouchEvent::Cancel))
        else {
            return false;
        };

        self.event_queue.drain(..=end_index);
        true
    }
}

#[cfg(test)]
mod tests {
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
}
