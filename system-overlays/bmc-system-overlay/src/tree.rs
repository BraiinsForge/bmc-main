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

//! Retained per-frame state for rendering a `bmc_render` `Node`.
//!
//! [`TreeUi`] owns the persistent interaction/animation/transition caches that
//! [`layout_and_render`] reads and updates, so an overlay can draw a declarative
//! UI tree against a [`Renderer`] without threading that state by hand.
//! It also keeps the last tree it drew, so a frame where only animations move
//! replays it instead of building a new one,
//! and the tree's static half in a renderer layer,
//! so a frame where only dynamic content moves blits it back.
//! When the host keeps the target such a frame paints into,
//! it repaints only the regions that moved.

use std::time::{Duration, Instant};

use bmc_render::FrameTimings;
use bmc_render::interaction::{Rect, RegionHit, Stroke};
use bmc_render::partition::static_layer::{
    AssetGeneration, FrameTree, MissPolicy, StaticLayerCache,
};
use bmc_render::partition::subtree::{TreeHashes, host_tree_key};
use bmc_render::renderer::{LayerOwner, OverlayId, Renderer};
use bmc_render::repaint::{
    FrameRepaint, FrameSource, LayeredFrame, LayeredTree, RepaintProfile, TargetContents,
    WalkOutcome,
};
use bmc_render::tree::{Node, ProcessContext, TouchHit, TreeResult, WalkState, layout_and_render};

use crate::overlay::{FrameKind, NextFrame, RenderOutcome, TreeFrameProfile};

/// Whether a frame may draw its tree's static half from the layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layering {
    /// Draw the static half from the layer: the host cleared the frame to its background.
    Layered,
    /// Paint the tree in full and leave the layer alone.
    /// For a frame that holds the caller's own drawing, as the gallery's backdrop,
    /// which a layer blit would replace, or one that must leave no layer behind, as a prewarm.
    Unlayered,
}

/// One frame an overlay draws: why it renders, whether it may use the layer, and when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayFrame {
    pub kind: FrameKind,
    pub layering: Layering,
    /// The instant the frame's animations advance to.
    pub now: Instant,
}

impl OverlayFrame {
    /// A frame of the host's surface, drawn now.
    #[must_use]
    pub fn on_surface(kind: FrameKind) -> Self {
        Self {
            kind,
            layering: crate::SURFACE_LAYERING,
            now: Instant::now(),
        }
    }

    /// A frame kept off the layer, drawn now.
    #[must_use]
    pub fn unlayered(kind: FrameKind) -> Self {
        Self {
            kind,
            layering: Layering::Unlayered,
            now: Instant::now(),
        }
    }
}

/// The last successfully rendered tree, the size it was laid out at, and its static key.
struct CachedTree {
    node: Node,
    size: (u32, u32),
    key: TreeKey,
}

/// What the wire format makes of a tree's static half.
#[derive(Debug, Clone)]
enum TreeKey {
    Keyed(TreeHashes),
    /// The wire format cannot carry the tree, or the decoder refuses it.
    Unkeyable,
    /// Not keyed yet. Keying costs a full encode and decode of the tree,
    /// so it waits for the first frame that may use the layer.
    NotKeyed,
}

/// A layer cache owned by this overlay tree alone,
/// so two overlays of one kind never capture over each other.
///
/// After a miss it waits for a release, as an overlay's trees change often:
/// a progress step is a fresh tree.
fn overlay_layer() -> StaticLayerCache {
    StaticLayerCache::new(LayerOwner::Overlay(OverlayId::next()), MissPolicy::Release)
}

/// A rendered frame: its interaction read-back, how it drew its tree,
/// and what it asks of the schedule.
#[derive(Debug)]
pub struct TreeFrame {
    pub result: TreeResult,
    pub profile: TreeFrameProfile,
    next: NextFrame,
    host_frame_delay_ms: Option<u32>,
}

impl TreeFrame {
    /// What the frame asks of the schedule, with its profile for the host.
    pub fn outcome(&self) -> RenderOutcome {
        RenderOutcome {
            next: self.next,
            host_frame_delay_ms: self.host_frame_delay_ms,
            tree: Some(self.profile),
        }
    }
}

/// The touches [`TreeUi::resolve_input`] found,
/// keyed by the `touch_key` they landed on.
#[derive(Debug, Clone, Default)]
pub struct TouchInput {
    /// A finger lifted on the element it went down on.
    pub click: Option<(String, TouchHit)>,
    /// The element a finger is held on, and where the finger is.
    pub held: Option<(String, TouchHit)>,
    /// Each finger's contact through the frame,
    /// from the element it went down on.
    pub strokes: Vec<Stroke>,
    /// Whether touches arrived since the last frame,
    /// so the next one builds rather than replays.
    pub arrived: bool,
}

impl TouchInput {
    /// Where the finger lifted, if it clicked `key`.
    #[must_use]
    pub fn click(&self, key: &str) -> Option<TouchHit> {
        hit_on(self.click.as_ref(), key)
    }

    /// Where the finger is, if it is held on `key`.
    #[must_use]
    pub fn held(&self, key: &str) -> Option<TouchHit> {
        hit_on(self.held.as_ref(), key)
    }
}

fn hit_on(entry: Option<&(String, TouchHit)>, key: &str) -> Option<TouchHit> {
    entry
        .filter(|(hit_key, _)| hit_key == key)
        .map(|(_, hit)| *hit)
}

fn keyed_hit(hit: RegionHit) -> (String, TouchHit) {
    let RegionHit { key, bounds, local } = hit;
    (
        key,
        TouchHit {
            x: local.0,
            y: local.1,
            width: bounds.w,
            height: bounds.h,
        },
    )
}

/// Who resolves the next frame's touches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum TouchResolution {
    /// The frame, as its walk starts.
    #[default]
    Frame,
    /// The caller, with [`TreeUi::resolve_input`], once or more.
    Caller {
        /// Whether any of those calls found a touch, so the frame must build.
        touched: bool,
    },
}

/// Holds the layout/animation/interaction context for rendering a `Node`.
#[expect(missing_debug_implementations)]
pub struct TreeUi {
    walk: WalkState,
    cached: Option<CachedTree>,
    layered: LayeredTree,
    /// How the last frame repainted its buffer.
    last_repaint: FrameRepaint,
    warned_unkeyed: bool,
    touches: TouchResolution,
    /// The instant the last frame's animations advanced to;
    /// `None` starts them from the next frame.
    last_render: Option<Instant>,
    #[cfg(any(test, feature = "test-support"))]
    replayed_last_frame: bool,
    /// Fails the next walk once its layer is planned, as no real tree makes taffy fail.
    #[cfg(test)]
    fail_next_walk: bool,
}

#[cfg(test)]
impl Default for TreeUi {
    fn default() -> Self {
        Self::new(Instant::now())
    }
}

impl TreeUi {
    /// A tree whose first frame's animations advance from `now`.
    #[must_use]
    pub fn new(now: Instant) -> Self {
        Self {
            walk: WalkState::default(),
            cached: None,
            layered: LayeredTree::new(overlay_layer()),
            last_repaint: FrameRepaint::NoTree,
            warned_unkeyed: false,
            touches: TouchResolution::Frame,
            last_render: Some(now),
            #[cfg(any(test, feature = "test-support"))]
            replayed_last_frame: false,
            #[cfg(test)]
            fail_next_walk: false,
        }
    }

    /// Whether the host may keep the target the next `kind` frame at `size` paints into,
    /// held for that frame until [`Self::settle`] ends it.
    ///
    /// Asked before the host clears,
    /// which would wipe exactly the pixels a damage-tracked frame reuses.
    /// A replay of the cached tree over its static layer keeps them when there is damage
    /// to scissor to; a new tree does when it may patch the layer.
    /// The tree is not built yet, so the next [`Self::render`] decides:
    /// it clears the target when it can neither reuse nor patch the layer,
    /// and repaints all of it when a patch has to capture after all.
    pub fn prepare_target(&mut self, kind: FrameKind, size: (u32, u32)) -> TargetContents {
        // A frame that draws no tree says nothing of how it repainted.
        self.last_repaint = FrameRepaint::NoTree;
        let target = if crate::SURFACE_LAYERING == Layering::Layered {
            let source = if self.replays(kind, size) {
                FrameSource::Replay
            } else {
                FrameSource::NewTree
            };
            self.layered.next_target(source, size)
        } else {
            TargetContents::Cleared
        };
        self.layered.hold_target(target);
        target
    }

    /// Repaint every export buffer in full, as after a frame that never reached its buffer:
    /// none may hold the frame the damage history describes.
    pub fn invalidate_target(&mut self) {
        let _ = self.layered.take_target();
        self.last_repaint = FrameRepaint::NoTree;
        self.layered.owe_every_buffer();
    }

    /// End the frame [`Self::prepare_target`] began in `renderer`,
    /// clearing a kept target no tree drew over.
    pub fn settle(&mut self, renderer: &mut dyn Renderer) {
        if self.layered.settle() {
            renderer.clear_frame();
        }
    }

    /// As [`LayeredTree::committed_damage`], for the last frame.
    #[must_use]
    pub fn committed_damage(&self) -> Option<Vec<Rect>> {
        self.layered.committed_damage(&self.last_repaint)
    }

    /// Whether a `kind` frame at `size` replays the cached tree rather than building one.
    fn replays(&self, kind: FrameKind, size: (u32, u32)) -> bool {
        kind == FrameKind::AnimationOnly
            && !self.touched()
            && self
                .cached
                .as_ref()
                .is_some_and(|cached| cached.size == size)
    }

    /// Whether touches arrived for the next frame, pending or already resolved.
    fn touched(&self) -> bool {
        self.walk.interaction.has_pending_events()
            || self.touches == TouchResolution::Caller { touched: true }
    }

    /// Resolve the queued touches against the frame on screen,
    /// so the caller acts on them before it builds the next tree,
    /// and that frame already shows the result.
    ///
    /// The next [`Self::render`] then builds rather than replays,
    /// and its walk reports no click the caller took here.
    pub fn resolve_input(&mut self) -> TouchInput {
        let arrived = self.touched();
        let interaction = &mut self.walk.interaction;
        interaction.resolve_events();
        self.touches = TouchResolution::Caller { touched: arrived };
        TouchInput {
            click: interaction.take_click().map(keyed_hit),
            held: interaction.held().map(keyed_hit),
            strokes: interaction.strokes().to_vec(),
            arrived,
        }
    }

    /// Lay out and draw `frame` at `size` against `renderer`,
    /// advancing animations by the time since the last frame.
    ///
    /// An [`FrameKind::AnimationOnly`] frame replays the cached tree.
    /// `build` runs instead when the frame is fresh, nothing is cached,
    /// the size changed, or touch events are pending, as widgets do.
    /// A failed render drops the cache, so the next frame builds again.
    ///
    /// A [`Layering::Layered`] frame draws the static half from the layer
    /// while its key holds, and captures it again when it does not.
    /// `intl` words the labels the renderer formats itself, such as a relative time.
    /// Over a target [`Self::prepare_target`] kept, it repaints only what moved.
    pub fn render(
        &mut self,
        frame: OverlayFrame,
        size: (u32, u32),
        renderer: &mut dyn Renderer,
        intl: &bmc_intl::Intl,
        build: impl FnOnce() -> Node,
    ) -> anyhow::Result<TreeFrame> {
        let OverlayFrame {
            kind,
            layering,
            now,
        } = frame;
        let since_last = self
            .last_render
            .map_or(Duration::ZERO, |last| now.saturating_duration_since(last));
        let delta_ms = u32::try_from(since_last.as_millis()).unwrap_or(u32::MAX);
        self.last_render = Some(now);
        self.render_after(kind, layering, size, delta_ms, renderer, intl, build)
    }

    /// [`Self::render`], `delta_ms` after the last frame.
    #[expect(
        clippy::too_many_arguments,
        reason = "the frame's kind, layering, size, clock, target and wording"
    )]
    pub(crate) fn render_after(
        &mut self,
        frame: FrameKind,
        layering: Layering,
        size: (u32, u32),
        delta_ms: u32,
        renderer: &mut dyn Renderer,
        intl: &bmc_intl::Intl,
        build: impl FnOnce() -> Node,
    ) -> anyhow::Result<TreeFrame> {
        let replay = self.replays(frame, size);
        // Only a frame that finishes its walk says how it repainted.
        self.last_repaint = FrameRepaint::NoTree;
        let touches = std::mem::take(&mut self.touches);
        let target = self.layered.take_target();
        if target == TargetContents::Preserved && layering != Layering::Layered {
            renderer.clear_frame();
            self.layered.fail();
            anyhow::bail!(
                "BUG: a {frame:?} {layering:?} frame at {size:?} kept a target \
                 only a layered frame paints over"
            );
        }
        let mut tree = match self.cached.take() {
            Some(cached) if replay => cached,
            _ => CachedTree {
                node: build(),
                size,
                key: TreeKey::NotKeyed,
            },
        };
        #[cfg(any(test, feature = "test-support"))]
        {
            self.replayed_last_frame = false;
        }
        let frame = self.render_node(
            &mut tree, layering, target, !replay, touches, delta_ms, renderer, intl,
        )?;
        #[cfg(any(test, feature = "test-support"))]
        {
            self.replayed_last_frame = replay;
        }
        self.cached = Some(tree);
        Ok(frame)
    }

    /// Drop the cached tree, so the next frame builds a new one,
    /// count on the layer no more, and repaint every export buffer in full, which a hide frees.
    pub fn clear(&mut self) {
        self.cached = None;
        self.layered.fail();
    }

    /// [`Self::clear`], and start every animation and transition over from the next frame.
    /// The layer keeps its owner, so the next capture overwrites it,
    /// and touches carry on, so a tap under way still lands.
    pub fn restart(&mut self) {
        self.clear();
        self.walk.animation_states.clear();
        self.walk.transition_states.clear();
        self.last_render = None;
    }

    /// Free the static layer in `renderer` and capture again from the next frame,
    /// even after a miss stopped it.
    /// Call it once the surface is hidden, before a renderer is replaced,
    /// and at teardown, with the renderer's GL context current.
    pub fn release(&mut self, renderer: &mut dyn Renderer) {
        self.layered.release(renderer);
    }

    /// Whose static layer this tree's is in the renderer.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn static_layer_owner(&self) -> &LayerOwner {
        self.layered.static_layer().owner()
    }

    /// Whether the last [`Self::render`] replayed the cached tree and drew it.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn replayed_last_frame(&self) -> bool {
        self.replayed_last_frame
    }

    /// Key `node`'s static half, warning once for each run of trees that have no key.
    fn static_key(&mut self, node: &Node, timings: &mut FrameTimings) -> Option<TreeHashes> {
        #[cfg(feature = "frame-timings")]
        let keying = std::time::Instant::now();
        let key = match host_tree_key(node) {
            Ok(key) => {
                self.warned_unkeyed = false;
                Some(key)
            }
            Err(error) => {
                if !std::mem::replace(&mut self.warned_unkeyed, true) {
                    tracing::warn!(
                        "overlay tree has no static key, painting it uncached: {error:#}"
                    );
                }
                None
            }
        };
        #[cfg(feature = "frame-timings")]
        {
            timings.deserialize_us =
                u32::try_from(keying.elapsed().as_micros()).unwrap_or(u32::MAX);
        }
        #[cfg(not(feature = "frame-timings"))]
        let _ = timings;
        key
    }

    /// What this frame does with the layer over a target holding `target`,
    /// keying the tree on its first layered frame.
    #[expect(
        clippy::too_many_arguments,
        reason = "the tree, the frame's layering, target, freshness, clock and wording, and the renderer"
    )]
    fn plan_layer(
        &mut self,
        renderer: &mut dyn Renderer,
        tree: &mut CachedTree,
        layering: Layering,
        target: TargetContents,
        fresh: bool,
        now_unix_secs: i64,
        intl: &bmc_intl::Intl,
        timings: &mut FrameTimings,
    ) -> LayeredFrame {
        if layering == Layering::Unlayered {
            return LayeredTree::begin_unlayered(renderer, target, fresh);
        }
        if matches!(tree.key, TreeKey::NotKeyed) {
            tree.key = self
                .static_key(&tree.node, timings)
                .map_or(TreeKey::Unkeyable, TreeKey::Keyed);
        }
        let bytes = match &tree.key {
            TreeKey::Keyed(key) => Some(key.static_bytes),
            TreeKey::Unkeyable | TreeKey::NotKeyed => None,
        };
        let frame = FrameTree {
            patchable: bytes.is_some(),
            ..self.walk.layer_frame(
                &tree.node,
                bytes,
                tree.size,
                AssetGeneration::Unchanging,
                fresh,
                now_unix_secs,
                intl,
            )
        };
        #[expect(
            clippy::cast_precision_loss,
            reason = "display sizes are well below f32 mantissa precision"
        )]
        let (width, height) = (tree.size.0 as f32, tree.size.1 as f32);
        self.layered.begin(renderer, frame, target, width, height)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the frame's tree, how it is drawn, over what target, with which touches, \
                  and in which words"
    )]
    fn render_node(
        &mut self,
        tree: &mut CachedTree,
        layering: Layering,
        target: TargetContents,
        fresh: bool,
        touches: TouchResolution,
        delta_ms: u32,
        renderer: &mut dyn Renderer,
        intl: &bmc_intl::Intl,
    ) -> anyhow::Result<TreeFrame> {
        // Resolves the queued touches, so the pressed key below is the one this frame paints.
        if matches!(touches, TouchResolution::Frame) {
            self.walk.interaction.resolve_events();
        }
        self.walk.interaction.begin_walk();
        let mut timings = FrameTimings::default();
        // Host-side and not capture-replayed, so the real wall clock
        // is correct for any RelativeTimeLive the system overlay renders.
        let now_unix_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs().cast_signed());
        let frame = self.plan_layer(
            renderer,
            tree,
            layering,
            target,
            fresh,
            now_unix_secs,
            intl,
            &mut timings,
        );
        #[cfg(test)]
        if std::mem::take(&mut self.fail_next_walk) {
            self.layered.fail_walk(renderer, &frame);
            anyhow::bail!("the walk failed on purpose");
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "display sizes are well below f32 mantissa precision"
        )]
        let (width, height) = (tree.size.0 as f32, tree.size.1 as f32);
        let node_hashes = match &tree.key {
            TreeKey::Keyed(key) => Some(&key.nodes),
            TreeKey::Unkeyable | TreeKey::NotKeyed => None,
        };
        let mut ctx = ProcessContext {
            stroke_outlines: bmc_render::tree::debug_layout_enabled(),
            ..self.layered.walk_context(
                &frame,
                node_hashes,
                self.walk.next_context(delta_ms, now_unix_secs, intl),
            )
        };
        if !fresh {
            ctx.layout_cache = std::mem::take(&mut ctx.layout_cache).for_the_same_tree();
        }
        let (mut result, has_active_animations) =
            match layout_and_render(&tree.node, width, height, renderer, &mut timings, &mut ctx) {
                Ok(walked) => walked,
                Err(error) => {
                    self.layered.fail_walk(renderer, &frame);
                    return Err(error);
                }
            };
        let walk = WalkOutcome::of(&result);
        let repaint =
            self.layered
                .finish_walk(renderer, &frame, &mut result, AssetGeneration::Unchanging);
        let profile = TreeFrameProfile {
            repaint: RepaintProfile::of(Some(walk), &repaint, tree.size),
            timings,
        };
        self.last_repaint = repaint;
        Ok(TreeFrame {
            profile,
            next: if has_active_animations {
                NextFrame::Replay
            } else {
                NextFrame::Idle
            },
            host_frame_delay_ms: result.next_frame_delay_ms,
            result,
        })
    }

    /// Feed a touch event into the interaction state so the next [`Self::resolve_input`]
    /// or [`Self::render`] hit-tests it against the tree's `touch_key`s.
    pub fn push_touch(&mut self, event: crate::overlay::TouchEvent) {
        use bmc_render::interaction::TouchEvent as IE;
        #[expect(
            clippy::cast_possible_truncation,
            reason = "surface-local logical coordinates fit f32 comfortably"
        )]
        let mapped = match event {
            crate::overlay::TouchEvent::Down { x, y, .. } => IE::Down {
                x: x as f32,
                y: y as f32,
            },
            crate::overlay::TouchEvent::Motion { x, y, .. } => IE::Move {
                x: x as f32,
                y: y as f32,
            },
            crate::overlay::TouchEvent::Up { .. } => IE::Up,
            crate::overlay::TouchEvent::Cancel => IE::Cancel,
        };
        self.walk.interaction.push_event(mapped);
    }

    /// Cancel the active touch without discarding the last rendered hit regions.
    pub fn cancel_touch(&mut self) {
        self.walk.interaction.cancel_touch();
    }

    /// Whether an element with `key` is pressed, as of the touches the last
    /// [`Self::resolve_input`] or [`Self::render`] resolved. Backs the hold-to-confirm buttons.
    #[must_use]
    pub fn is_pressed(&self, key: &str) -> bool {
        self.walk.interaction.is_pressed(key)
    }

    /// Every element the last render drew that
    /// a touch can land on, by its touch key.
    #[cfg(feature = "scene")]
    pub fn touch_regions(&self) -> impl Iterator<Item = (&str, bmc_render::interaction::Rect)> {
        self.walk.interaction.hit_regions()
    }

    /// Where the last render laid out the element with `key`, if it drew one.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn element_bounds(&self, key: &str) -> Option<bmc_render::interaction::Rect> {
        self.walk.interaction.element_bounds(key)
    }
}

#[cfg(test)]
mod tests;
