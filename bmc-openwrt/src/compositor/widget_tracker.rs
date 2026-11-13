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
use std::time::Instant;

use bmc::compositor::{InstanceId, SceneLayout};

use super::scene_cycling::TransitionFrame;
use super::settle_spring::SettleSpring;

pub use bmc_widget_protocol::server::deck_widget_surface_v2::LifecycleState;

/// Default drag distance (fraction of screen width) required to commit a
/// scene change.
pub const COMMIT_DISTANCE_FRACTION: f32 = 0.30;

/// Default velocity threshold (px/s) to commit even if distance is short.
pub const COMMIT_VELOCITY: f32 = 800.0;

/// Angular frequency of the spring that settles a released swipe, in 1/s.
const SETTLE_OMEGA: f64 = 36.0;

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

    fn opposite(self) -> Self {
        match self {
            Self::Next => Self::Previous,
            Self::Previous => Self::Next,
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

/// What a lift does to the strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Release {
    /// Nothing moves: the strip was at rest or the tracker no longer follows the drag.
    AtRest,
    /// The strip settles back onto the scene it left.
    SnapsBack,
    /// The neighbour became the active scene and settles into place.
    Commits,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Motion {
    Rest,
    Drag { offset: i32 },
    Settle(Settle),
}

/// How the moving strip lies: one scene drawn underneath, the other pulled over its edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Arrangement {
    /// The side of the scene underneath that the other one is pulled over from.
    over_side: Direction,
    on_top: OnTop,
}

/// Which scene of the moving strip is pulled over the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OnTop {
    /// The neighbour, while dragging and settling back.
    Neighbor,
    /// The active scene, while a commit settles it over the scene it left.
    Active,
}

impl Arrangement {
    /// The side of the active scene that the neighbour on show is on.
    fn neighbor_side(self) -> Direction {
        match self.on_top {
            OnTop::Neighbor => self.over_side,
            OnTop::Active => self.over_side.opposite(),
        }
    }
}

/// A settle keeps the arrangement of the drag it ends, so the frame after the lift is the last drag frame.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Settle {
    /// Carries the scene underneath to `rest_offset`.
    spring: SettleSpring,
    started_at: Instant,
    /// 0 on a snap-back; a full width off screen for the scene a commit left.
    rest_offset: i32,
    /// Pinned at the lift, as the sign of an offset that rounds to 0 can no longer tell its side.
    arrangement: Arrangement,
}

impl Settle {
    fn under_offset_at(&self, now: Instant) -> i32 {
        self.rest_offset
            + self
                .spring
                .offset_at(now.saturating_duration_since(self.started_at))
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
    /// How the scene strip moves, offsets in logical pixels (negative = left).
    motion: Motion,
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
            motion: Motion::Rest,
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
        self.motion = Motion::Rest;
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
        self.motion = Motion::Rest;
    }

    /// Show scene at `index` if it exists.
    #[cfg(test)]
    pub fn set_active_scene_index(&mut self, index: usize) {
        self.automatic_transition = None;
        if index < self.scenes.len() {
            self.current_index = index;
            self.motion = Motion::Rest;
        }
    }

    pub fn reset_to_first_scene(&mut self) {
        if self.scenes.is_empty() {
            return;
        }
        self.current_index = 0;
        self.motion = Motion::Rest;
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

    /// The neighbour shown beside the active scene while the strip moves.
    fn moving_neighbor_scene(&self) -> Option<&SceneLayout> {
        self.neighbor_scene(self.moving_neighbor_direction()?)
    }

    fn moving_neighbor_direction(&self) -> Option<Direction> {
        Some(self.arrangement()?.neighbor_side())
    }

    fn arrangement(&self) -> Option<Arrangement> {
        match self.motion {
            Motion::Rest => None,
            Motion::Drag { offset } => Some(Arrangement {
                over_side: Direction::revealed_at(offset),
                on_top: OnTop::Neighbor,
            }),
            Motion::Settle(settle) => Some(settle.arrangement),
        }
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
        if let Some(neighbor) = self.moving_neighbor_scene() {
            collect_visible_widget_ids(neighbor, &mut ids);
        }
        ids
    }

    /// Begin a drag gesture. Only activates if there are multiple scenes.
    pub fn start_drag(&mut self) {
        if self.can_drag() {
            self.automatic_transition = None;
            self.motion = Motion::Drag { offset: 0 };
        }
    }

    /// Update the drag offset (logical pixels from touch start).
    pub fn update_drag(&mut self, dx: i32) {
        if let Motion::Drag { offset } = &mut self.motion {
            *offset = dx;
        }
    }

    /// End the drag on a lift, and settle the strip from where it was last drawn.
    ///
    /// A commit changes the scene here, at the lift,
    /// so a quick second flick moves on from the new scene rather than only finishing this one.
    ///
    /// A drag the tracker no longer follows ends at rest:
    /// a screen-off reset, night mode or a new cycling list may stop it mid-touch.
    #[expect(clippy::cast_precision_loss)]
    pub fn end_drag(&mut self, velocity_x: f32, now: Instant) -> Release {
        let Some(offset) = self.take_drag() else {
            return Release::AtRest;
        };

        let width = self.screen_width as f32;
        let distance = offset.abs() as f32;
        let commit_by_distance = distance > width * self.commit.distance_fraction;
        let commit_by_velocity = velocity_x.abs() > self.commit.velocity
            && velocity_x.signum() == (offset as f32).signum();
        if !(commit_by_distance || commit_by_velocity) {
            self.snap_back(offset, velocity_x, now);
            return Release::SnapsBack;
        }

        let over_side = Direction::revealed_at(offset);
        self.advance(over_side);
        self.settle_commit(offset, over_side, velocity_x, now);
        Release::Commits
    }

    /// End the drag without a commit, however far it went, and settle back from a standstill.
    pub fn cancel_drag(&mut self, now: Instant) -> Release {
        let Some(offset) = self.take_drag() else {
            return Release::AtRest;
        };
        self.snap_back(offset, 0.0, now);
        Release::SnapsBack
    }

    /// Stop a running settle at its target. Returns whether one was running.
    pub fn land_settle(&mut self) -> bool {
        if !self.settling() {
            return false;
        }
        self.motion = Motion::Rest;
        true
    }

    /// End the settle once its spring has landed. Returns whether it ended now.
    pub fn finish_landed_settle(&mut self, now: Instant) -> bool {
        let Motion::Settle(settle) = self.motion else {
            return false;
        };
        let elapsed = now.saturating_duration_since(settle.started_at);
        if !settle.spring.landed(elapsed) {
            return false;
        }
        self.motion = Motion::Rest;
        true
    }

    #[must_use]
    pub fn settling(&self) -> bool {
        matches!(self.motion, Motion::Settle(_))
    }

    /// Whether the strip is off rest, following a finger or settling.
    #[must_use]
    pub fn strip_moving(&self) -> bool {
        !matches!(self.motion, Motion::Rest)
    }

    #[cfg(test)]
    #[must_use]
    pub fn drag_offset(&self) -> Option<i32> {
        match self.motion {
            Motion::Drag { offset } => Some(offset),
            Motion::Rest | Motion::Settle(_) => None,
        }
    }

    /// Take the drag's offset if a lift should move the strip at all.
    fn take_drag(&mut self) -> Option<i32> {
        let Motion::Drag { offset } = self.motion else {
            return None;
        };
        self.motion = Motion::Rest;
        (offset != 0 && self.scenes.len() > 1 && self.screen_width > 0).then_some(offset)
    }

    fn snap_back(&mut self, offset: i32, velocity_x: f32, now: Instant) {
        self.motion = Motion::Settle(Settle {
            spring: SettleSpring::new(f64::from(offset), f64::from(velocity_x), SETTLE_OMEGA),
            started_at: now,
            rest_offset: 0,
            arrangement: Arrangement {
                over_side: Direction::revealed_at(offset),
                on_top: OnTop::Neighbor,
            },
        });
    }

    /// The scene the commit left stays underneath and settles a full width off screen,
    /// carrying the new scene pulled over its edge into place.
    fn settle_commit(&mut self, offset: i32, over_side: Direction, velocity_x: f32, now: Instant) {
        let width = self.logical_width();
        // Clamped so a drag past a full width cannot set off away from rest.
        let offset = offset.clamp(-width, width);
        let rest_offset = -over_side.sign() * width;
        self.motion = Motion::Settle(Settle {
            spring: SettleSpring::new(
                f64::from(offset - rest_offset),
                f64::from(velocity_x),
                SETTLE_OMEGA,
            ),
            started_at: now,
            rest_offset,
            arrangement: Arrangement {
                over_side,
                on_top: OnTop::Active,
            },
        });
    }

    fn under_offset_at(&self, now: Instant) -> Option<i32> {
        match self.motion {
            Motion::Rest => None,
            Motion::Drag { offset } => Some(offset),
            Motion::Settle(settle) => Some(settle.under_offset_at(now)),
        }
    }

    fn logical_width(&self) -> i32 {
        i32::try_from(self.screen_width).unwrap_or(i32::MAX)
    }

    #[must_use]
    pub fn automatic_transition_active(&self) -> bool {
        self.automatic_transition.is_some()
    }

    pub fn begin_automatic_transition_to_next(&mut self) -> Option<SceneTransitionTarget> {
        if self.strip_moving() {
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
        self.motion = Motion::Rest;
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
        now: Instant,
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

        let active = self.active_scene();
        let (Some(arrangement), Some(under_offset)) =
            (self.arrangement(), self.under_offset_at(now))
        else {
            return vec![RenderedScene {
                scene: active,
                x_offset: 0,
                alpha: 1.0,
            }];
        };
        let neighbor = self.neighbor_scene(arrangement.neighbor_side());
        let (under, over) = match arrangement.on_top {
            OnTop::Neighbor => (Some(active), neighbor),
            OnTop::Active => (neighbor, Some(active)),
        };
        [
            (under, under_offset),
            (over, self.over_offset(under_offset, arrangement.over_side)),
        ]
        .into_iter()
        .filter_map(|(scene, x_offset)| {
            Some(RenderedScene {
                scene: scene?,
                x_offset,
                alpha: 1.0,
            })
        })
        .collect()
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

    /// Derive the lifecycle state of every widget reachable from the
    /// scene-cycling list.
    ///
    /// - The widget in the active scene is `Visible` (idle, a settle
    ///   included) or `Leaving` (during a drag).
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
        let dragging = matches!(self.motion, Motion::Drag { offset } if offset != 0);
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

        if dragging && let Some(neighbour) = self.moving_neighbor_scene() {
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
