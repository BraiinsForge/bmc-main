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

/// A region as the walk registered it.
#[derive(Debug, Clone, Copy)]
struct HitRegion {
    bounds: Rect,
    // The part of `bounds` inside every viewport
    // around it, none when they hide it whole.
    reach: Option<Rect>,
    // Its place in the walk, which paints
    // later regions over earlier ones.
    depth: usize,
}

/// Manages interaction state for immediate-mode UI pattern.
#[derive(Debug)]
pub struct InteractionState {
    /// Hit regions registered this frame (cleared each frame).
    hit_regions: HashMap<String, HitRegion>,

    /// The depth the last newly registered region took.
    last_depth: usize,

    /// What the viewports the walk is inside leave in view,
    /// innermost last: none where they do not overlap.
    clips: Vec<Option<Rect>>,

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
            last_depth: 0,
            clips: Vec::new(),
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
        self.last_depth = 0;
    }

    /// Clip the regions `walk` registers to `viewport`, within any viewport
    /// already around it, so what scrolled out of view takes no touch.
    pub fn with_clip<R>(&mut self, viewport: Rect, walk: impl FnOnce(&mut Self) -> R) -> R {
        let clip = match self.clips.last() {
            Some(outer) => outer.and_then(|outer| outer.intersection(viewport)),
            None => Some(viewport),
        };
        self.clips.push(clip);
        let walked = walk(self);
        self.clips.pop();
        walked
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
            .region_bounds(&key)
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
        let bounds = self.region_bounds(key)?;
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
        let reach = match self.clips.last() {
            Some(clip) => clip.and_then(|clip| clip.intersection(bounds)),
            None => Some(bounds),
        };
        // A frame can walk the tree more than once,
        // and a region keeps the place its first walk gave it.
        let depth = if let Some(region) = self.hit_regions.get(key) {
            region.depth
        } else {
            self.last_depth += 1;
            self.last_depth
        };
        self.hit_regions.insert(
            key.to_owned(),
            HitRegion {
                bounds,
                reach,
                depth,
            },
        );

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
        self.region_bounds(id)
    }

    fn region_bounds(&self, key: &str) -> Option<Rect> {
        self.hit_regions.get(key).map(|region| region.bounds)
    }

    /// Return all registered hit region element IDs (sorted).
    #[must_use]
    pub fn element_ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = self.hit_regions.keys().map(String::as_str).collect();
        ids.sort_unstable();
        ids
    }

    /// Every region a touch can reach, by element ID, in no particular order:
    /// as much of it as its viewports show, and none they hide whole.
    pub fn hit_regions(&self) -> impl Iterator<Item = (&str, Rect)> {
        self.hit_regions
            .iter()
            .filter_map(|(key, region)| Some((key.as_str(), region.reach?)))
    }

    /// The region painted on top at the point, the one the walk registered last,
    /// as a later sibling paints over an earlier one and a child over its parent.
    #[must_use]
    pub fn hit_test(&self, x: f32, y: f32) -> Option<String> {
        self.hit_regions
            .iter()
            .filter(|(_, region)| region.reach.is_some_and(|reach| reach.contains(x, y)))
            .max_by_key(|(_, region)| region.depth)
            .map(|(key, _)| key.clone())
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
        let Some(bounds) = self.region_bounds(&key) else {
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
mod tests;
