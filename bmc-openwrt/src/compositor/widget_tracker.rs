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

//! Widget scene layout tracking with drag-based scene navigation.

use std::collections::HashSet;

use bmc::compositor::{InstanceId, SceneLayout};

use super::scene_cycling::TransitionFrame;

pub use bmc_widget_protocol::server::deck_widget_surface_v2::LifecycleState;

/// Default drag distance (fraction of screen width) required to commit a
/// scene change.
pub const COMMIT_DISTANCE_FRACTION: f32 = 0.30;

/// Default velocity threshold (px/s) to commit even if distance is short.
pub const COMMIT_VELOCITY: f32 = 800.0;

/// Tuning knobs for scene-swipe commit detection.
///
/// [`SceneCommitConfig::default`] reproduces the tuned appliance values
/// used today; tests supply alternative instances via
/// [`WidgetTracker::with_commit_config`].
#[derive(Debug, Clone, Copy)]
pub struct SceneCommitConfig {
    /// Fraction of screen width required to commit by distance alone.
    pub distance_fraction: f32,
    /// Absolute velocity (px/s) that commits by flick even under the
    /// distance threshold, provided the flick direction agrees with the
    /// drag direction.
    pub velocity: f32,
}

impl Default for SceneCommitConfig {
    fn default() -> Self {
        Self {
            distance_fraction: COMMIT_DISTANCE_FRACTION,
            velocity: COMMIT_VELOCITY,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SceneTransitionTarget {
    pub from_index: usize,
    pub to_index: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AutomaticTransition {
    target: SceneTransitionTarget,
}

/// Which neighbour of a scene in the cycling list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// The scene after it, drawn to its right.
    Next,
    /// The scene before it, drawn to its left.
    Previous,
}

impl Direction {
    /// The neighbour a drag offset reveals: moving left (or not yet at all) shows the next scene.
    #[must_use]
    pub fn revealed_at(offset: i32) -> Self {
        if offset <= 0 {
            Self::Next
        } else {
            Self::Previous
        }
    }

    /// The sign of the x axis toward that neighbour.
    fn sign(self) -> i32 {
        match self {
            Self::Next => 1,
            Self::Previous => -1,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RenderedScene<'a> {
    pub scene: &'a SceneLayout,
    pub x_offset: i32,
    /// Scene opacity, `1.0` except while a cross-fade transition runs.
    pub alpha: f32,
}

#[derive(Debug)]
pub struct WidgetTracker {
    /// All scene layouts available for cycling.
    scenes: Vec<SceneLayout>,
    /// Index of the currently displayed scene.
    current_index: usize,
    /// Current drag offset in logical pixels (negative = dragging left).
    drag_offset: Option<i32>,
    /// Automatic scene transition target while timer-driven cycling runs.
    automatic_transition: Option<AutomaticTransition>,
    /// Logical screen width for commit threshold calculation.
    screen_width: u32,
    /// Commit thresholds for `end_drag`.
    commit: SceneCommitConfig,
    /// How far a neighbour is pulled over the scene it borders,
    /// hiding the GC400 edge-sampling seam at the moving boundary.
    seam_overlap_px: i32,
}

impl Default for WidgetTracker {
    fn default() -> Self {
        Self {
            scenes: vec![SceneLayout::default()],
            current_index: 0,
            drag_offset: None,
            automatic_transition: None,
            screen_width: 0,
            commit: SceneCommitConfig::default(),
            seam_overlap_px: 0,
        }
    }
}

impl WidgetTracker {
    #[must_use]
    pub fn screen_width(&self) -> u32 {
        self.screen_width
    }

    #[must_use]
    pub fn with_screen_width(width: u32) -> Self {
        Self {
            screen_width: width,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn with_seam_overlap(self, seam_overlap_px: i32) -> Self {
        Self {
            seam_overlap_px,
            ..self
        }
    }

    /// Build a tracker with an explicit commit configuration. Used by
    /// tests and future per-panel tuning overrides.
    #[cfg(test)]
    #[must_use]
    pub fn with_commit_config(width: u32, commit: SceneCommitConfig) -> Self {
        Self {
            screen_width: width,
            commit,
            ..Self::default()
        }
    }

    /// Replace the cycling list. Tries to keep the same scene active
    /// by remapping `current_index` via `scene_id`; falls back to 0
    /// when the active scene is no longer in the list. Cancels any
    /// in-progress drag. When `scenes` is empty the list is reset
    /// to a single sentinel `SceneLayout::default()` (scene_id=None);
    /// a follow-up `set_active_scene(layout_with_id)` for an id not
    /// in the (still-empty) list will then reset to a single-scene
    /// list with that layout.
    pub fn set_scene_cycling(&mut self, scenes: Vec<SceneLayout>) {
        self.automatic_transition = None;
        let active_id = self.scenes.get(self.current_index).and_then(|s| s.scene_id);

        if scenes.is_empty() {
            self.scenes = vec![SceneLayout::default()];
            self.current_index = 0;
        } else {
            let new_index = active_id
                .and_then(|id| scenes.iter().position(|s| s.scene_id == Some(id)))
                .unwrap_or(0);
            self.scenes = scenes;
            self.current_index = new_index;
        }
        self.drag_offset = None;
    }

    /// Show `layout` as the active scene. If a scene with the same
    /// `scene_id` is already in the cycling list, replace it in place
    /// and move `current_index` to it; otherwise reset to a single-scene
    /// list with this layout.
    pub fn set_active_scene(&mut self, layout: SceneLayout) {
        self.automatic_transition = None;
        let idx = layout
            .scene_id
            .and_then(|id| self.scenes.iter().position(|s| s.scene_id == Some(id)));
        if let Some(idx) = idx {
            self.scenes[idx] = layout;
            self.current_index = idx;
        } else {
            self.scenes = vec![layout];
            self.current_index = 0;
        }
        self.drag_offset = None;
    }

    /// Show scene at `index` if it exists.
    #[cfg(test)]
    pub fn set_active_scene_index(&mut self, index: usize) {
        self.automatic_transition = None;
        if index < self.scenes.len() {
            self.current_index = index;
            self.drag_offset = None;
        }
    }

    pub fn reset_to_first_scene(&mut self) {
        if self.scenes.is_empty() {
            return;
        }
        self.current_index = 0;
        self.drag_offset = None;
        self.automatic_transition = None;
    }

    #[must_use]
    pub fn active_scene(&self) -> &SceneLayout {
        &self.scenes[self.current_index]
    }

    #[must_use]
    pub fn scene_at(&self, index: usize) -> Option<&SceneLayout> {
        self.scenes.get(index)
    }

    #[must_use]
    pub fn active_scene_id(&self) -> Option<bmc::scene::SceneId> {
        self.active_scene().scene_id
    }

    #[must_use]
    pub fn active_visible_widget_ids(&self) -> Vec<InstanceId> {
        self.active_scene()
            .widgets
            .iter()
            .filter(|widget| widget.visible)
            .map(|widget| widget.instance_id.clone())
            .collect()
    }

    #[must_use]
    pub fn neighbor_scene(&self, direction: Direction) -> Option<&SceneLayout> {
        let idx = self.neighbor_index(direction)?;
        self.scenes.get(idx)
    }

    /// Whether a drag gesture can be started — i.e. there is at least one
    /// alternative scene to swipe to.
    #[must_use]
    pub fn can_drag(&self) -> bool {
        self.scenes.len() > 1
    }

    #[must_use]
    pub fn drag_neighbor_scene(&self) -> Option<&SceneLayout> {
        self.neighbor_scene(Direction::revealed_at(self.drag_offset?))
    }

    #[must_use]
    pub fn presented_widget_ids(&self) -> HashSet<InstanceId> {
        let mut ids = HashSet::new();
        if let Some(transition) = self.automatic_transition {
            collect_visible_widget_ids(&self.scenes[transition.target.from_index], &mut ids);
            collect_visible_widget_ids(&self.scenes[transition.target.to_index], &mut ids);
            return ids;
        }

        collect_visible_widget_ids(self.active_scene(), &mut ids);
        if self.drag_offset.is_some()
            && let Some(neighbor) = self.drag_neighbor_scene()
        {
            collect_visible_widget_ids(neighbor, &mut ids);
        }
        ids
    }

    /// Begin a drag gesture. Only activates if there are multiple scenes.
    pub fn start_drag(&mut self) {
        if self.can_drag() {
            self.automatic_transition = None;
            self.drag_offset = Some(0);
        }
    }

    /// Update the drag offset (logical pixels from touch start).
    pub fn update_drag(&mut self, dx: i32) {
        if self.drag_offset.is_some() {
            self.drag_offset = Some(dx);
        }
    }

    /// End the drag gesture. Returns `true` if a scene change was committed.
    ///
    /// A drag the tracker no longer follows commits nothing. Anything that lands
    /// mid-touch — a screen-off reset, night mode, a new cycling list — clears
    /// `drag_offset` while the gesture machine keeps accumulating, so a lift
    /// would otherwise advance off the scene that reset just chose.
    #[expect(clippy::cast_precision_loss)]
    pub fn end_drag(&mut self, dx: i32, velocity_x: f32) -> bool {
        if self.drag_offset.take().is_none() {
            return false;
        }

        if self.scenes.len() <= 1 || self.screen_width == 0 {
            return false;
        }

        let width = self.screen_width as f32;
        let distance = dx.abs() as f32;

        let commit_by_distance = distance > width * self.commit.distance_fraction;
        let commit_by_velocity = dx != 0
            && velocity_x.abs() > self.commit.velocity
            && velocity_x.signum() == (dx as f32).signum();
        let should_commit = commit_by_distance || commit_by_velocity;

        if should_commit {
            self.advance(Direction::revealed_at(dx));
            true
        } else {
            false
        }
    }

    #[must_use]
    pub fn drag_offset(&self) -> Option<i32> {
        self.drag_offset
    }

    #[must_use]
    pub fn automatic_transition_active(&self) -> bool {
        self.automatic_transition.is_some()
    }

    pub fn begin_automatic_transition_to_next(&mut self) -> Option<SceneTransitionTarget> {
        if self.drag_offset.is_some() {
            return None;
        }
        let to_index = self.neighbor_index(Direction::Next)?;
        let target = SceneTransitionTarget {
            from_index: self.current_index,
            to_index,
        };
        self.automatic_transition = Some(AutomaticTransition { target });
        Some(target)
    }

    pub fn cancel_automatic_transition(&mut self) {
        self.automatic_transition = None;
    }

    pub fn finish_automatic_transition(&mut self) -> Option<usize> {
        let transition = self.automatic_transition.take()?;
        self.current_index = transition.target.to_index;
        self.drag_offset = None;
        Some(self.current_index)
    }

    #[cfg(test)]
    #[must_use]
    pub fn current_index(&self) -> usize {
        self.current_index
    }

    #[must_use]
    pub fn scene_count(&self) -> usize {
        self.scenes.len()
    }

    #[must_use]
    pub fn rendered_scenes(
        &self,
        transition_frame: Option<TransitionFrame>,
    ) -> Vec<RenderedScene<'_>> {
        if let Some(transition) = self.automatic_transition {
            let outgoing = &self.scenes[transition.target.from_index];
            let incoming = &self.scenes[transition.target.to_index];
            if let Some(TransitionFrame::Fade { progress }) = transition_frame {
                // Source-over with complementary alphas dips toward the black clear
                // (~25% at midpoint). Deliberate: it matches the 25.10 Slint fade
                // and was verified on device.
                return vec![
                    RenderedScene {
                        scene: outgoing,
                        x_offset: 0,
                        alpha: 1.0 - progress,
                    },
                    RenderedScene {
                        scene: incoming,
                        x_offset: 0,
                        alpha: progress,
                    },
                ];
            }
            // Pre-transition warm-up frames (`transition_frame` is `None`) park the incoming scene off screen.
            let (outgoing_offset, incoming_offset) = match transition_frame {
                Some(TransitionFrame::Slide { to_rest }) => {
                    let outgoing = to_rest - self.logical_width();
                    (outgoing, self.over_offset(outgoing, Direction::Next))
                }
                Some(TransitionFrame::Fade { .. }) | None => (0, self.logical_width()),
            };
            return vec![
                RenderedScene {
                    scene: outgoing,
                    x_offset: outgoing_offset,
                    alpha: 1.0,
                },
                RenderedScene {
                    scene: incoming,
                    x_offset: incoming_offset,
                    alpha: 1.0,
                },
            ];
        }

        let drag_offset = self.drag_offset.unwrap_or(0);
        let mut rendered = vec![RenderedScene {
            scene: self.active_scene(),
            x_offset: drag_offset,
            alpha: 1.0,
        }];
        if let Some(dx) = self.drag_offset
            && let Some(neighbor) = self.drag_neighbor_scene()
        {
            rendered.push(RenderedScene {
                scene: neighbor,
                x_offset: self.over_offset(dx, Direction::revealed_at(dx)),
                alpha: 1.0,
            });
        }
        rendered
    }

    /// Where the scene pulled over the `over_side` edge of the one at `under_offset` is drawn.
    fn over_offset(&self, under_offset: i32, over_side: Direction) -> i32 {
        under_offset + over_side.sign() * (self.logical_width() - self.seam_overlap(under_offset))
    }

    /// The overlap at the seam of a scene `offset` px from rest.
    /// It closes toward either end of the travel,
    /// so neither a sliver of the other scene nor a gap stays on screen.
    fn seam_overlap(&self, offset: i32) -> i32 {
        let travelled = offset.abs();
        self.seam_overlap_px
            .min(travelled)
            .min(self.logical_width() - travelled)
            .max(0)
    }

    fn logical_width(&self) -> i32 {
        i32::try_from(self.screen_width).unwrap_or(i32::MAX)
    }

    /// Derive the lifecycle state of every widget reachable from the
    /// scene-cycling list.
    ///
    /// - The widget in the active scene is `Visible` (idle) or `Leaving`
    ///   (during a drag).
    /// - The widgets in the immediate cycle neighbours (in both directions)
    ///   are `Prepared` regardless of drag state. In a 2-scene cycle the
    ///   two neighbour indices wrap to the same scene, so the single
    ///   neighbouring widget is simply marked `Prepared` once.
    /// - During a drag, the widget in the drag-direction neighbour scene
    ///   is promoted from `Prepared` to `Entering`.
    /// - During an automatic transition, the outgoing scene is `Leaving`,
    ///   the incoming scene is `Entering`, and the outgoing scene's idle
    ///   neighbours remain `Prepared`; post-transition neighbour changes
    ///   are emitted only after the transition commits.
    ///
    /// Pure function of tracker scene state — no GL, no Wayland.
    #[must_use]
    pub fn lifecycle_states(&self) -> std::collections::HashMap<InstanceId, LifecycleState> {
        let mut out: std::collections::HashMap<InstanceId, LifecycleState> =
            std::collections::HashMap::new();

        for scene in &self.scenes {
            for widget in &scene.widgets {
                if widget.visible {
                    out.insert(widget.instance_id.clone(), LifecycleState::Dormant);
                }
            }
        }

        if let Some(transition) = self.automatic_transition {
            self.apply_transition_lifecycle(transition.target, &mut out);
            return out;
        }

        // A drag with offset 0 has ambiguous direction (the user has
        // touched but not yet moved). Treat it as idle so the active
        // widget stays Visible and the "next" scene is not erroneously
        // flagged as Entering until motion picks a direction.
        let dragging = matches!(self.drag_offset, Some(dx) if dx != 0);
        let active = self.active_scene();

        let active_state = if dragging {
            LifecycleState::Leaving
        } else {
            LifecycleState::Visible
        };
        for widget in &active.widgets {
            if widget.visible {
                out.insert(widget.instance_id.clone(), active_state);
            }
        }

        for direction in [Direction::Previous, Direction::Next] {
            if let Some(neighbour) = self.neighbor_scene(direction) {
                for widget in &neighbour.widgets {
                    if widget.visible {
                        out.insert(widget.instance_id.clone(), LifecycleState::Prepared);
                    }
                }
            }
        }

        if dragging && let Some(neighbour) = self.drag_neighbor_scene() {
            for widget in &neighbour.widgets {
                if widget.visible {
                    out.insert(widget.instance_id.clone(), LifecycleState::Entering);
                }
            }
        }

        out
    }

    fn apply_transition_lifecycle(
        &self,
        target: SceneTransitionTarget,
        out: &mut std::collections::HashMap<InstanceId, LifecycleState>,
    ) {
        for index in [Direction::Previous, Direction::Next]
            .into_iter()
            .filter_map(|direction| self.neighbor_index_from(target.from_index, direction))
        {
            if index != target.from_index && index != target.to_index {
                for widget in &self.scenes[index].widgets {
                    if widget.visible {
                        out.insert(widget.instance_id.clone(), LifecycleState::Prepared);
                    }
                }
            }
        }

        for widget in &self.scenes[target.from_index].widgets {
            if widget.visible {
                out.insert(widget.instance_id.clone(), LifecycleState::Leaving);
            }
        }
        for widget in &self.scenes[target.to_index].widgets {
            if widget.visible {
                out.insert(widget.instance_id.clone(), LifecycleState::Entering);
            }
        }
    }

    fn neighbor_index_from(&self, index: usize, direction: Direction) -> Option<usize> {
        let len = self.scenes.len();
        if len <= 1 || index >= len {
            return None;
        }
        Some(match direction {
            Direction::Next => (index + 1) % len,
            Direction::Previous => index.checked_sub(1).unwrap_or(len - 1),
        })
    }

    fn neighbor_index(&self, direction: Direction) -> Option<usize> {
        self.neighbor_index_from(self.current_index, direction)
    }

    fn advance(&mut self, direction: Direction) {
        if let Some(idx) = self.neighbor_index(direction) {
            tracing::info!(
                "Scene change: {} -> {} (of {})",
                self.current_index,
                idx,
                self.scenes.len()
            );
            self.current_index = idx;
        }
    }
}

fn collect_visible_widget_ids(scene: &SceneLayout, ids: &mut HashSet<InstanceId>) {
    ids.extend(
        scene
            .widgets
            .iter()
            .filter(|widget| widget.visible)
            .map(|widget| widget.instance_id.clone()),
    );
}

#[cfg(test)]
mod tests;
