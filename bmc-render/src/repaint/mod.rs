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

//! Repainting only what moved into a rotating pair of export buffers.
//!
//! A frame painted into a buffer that still holds an earlier frame can blit the
//! static layer back under the regions that moved and leave the rest alone.
//! [`DamageHistory`] keeps what that takes: the regions the last two walks moved,
//! and how many buffers no longer hold what the frame before them showed.

use std::cell::RefCell;

use crate::interaction::{CoalesceIterExt, Rect};
use crate::partition::static_layer::{
    AssetGeneration, FrameTree, LayerCommit, LayerPlan, StaticLayerCache,
};
use crate::partition::subtree::NodeHashes;
use crate::renderer::{FrameBackground, FrameClear, Renderer};
use crate::tree::{LayerUse, ProcessContext, StaticLayer, TreeResult, WalkTarget};

/// Frames that must reach every buffer, rather than only the one they paint,
/// repeat this many times. The hosts own the real count
/// (`bmc_widget::egl::EXPORT_BUFFER_SLOTS`) and assert the two agree at
/// compile time; this crate cannot see it to check for itself.
pub const EXPORT_BUFFERS: usize = 2;

/// What the caller left in the target a frame is about to paint.
///
/// A damage-tracked frame repaints only the regions that moved,
/// which is correct only if the rest of the target is still there.
/// The walk cannot see the target — the caller owns it, clears it,
/// rotates it — so the caller has to say. Answering [`Self::Cleared`]
/// is always safe: the frame repaints everything and costs a full pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetContents {
    /// The caller left the previous frame in place (`FrameClear::Keep`).
    Preserved,
    /// The caller cleared the target, or handed over one whose contents are
    /// undefined — nothing outside this frame's own drawing survives.
    Cleared,
}

impl TargetContents {
    /// How the renderer starts a frame over a target holding this:
    /// clearing would wipe the regions a damage-tracked frame deliberately keeps.
    #[must_use]
    pub fn frame_clear(self) -> FrameClear {
        match self {
            Self::Preserved => FrameClear::Keep,
            Self::Cleared => FrameClear::Clear,
        }
    }

    /// Start `renderer`'s `width`×`height` frame over a target holding this,
    /// cleared to `background` unless the frame keeps it.
    pub fn begin_frame(
        self,
        renderer: &mut dyn Renderer,
        (width, height): (u32, u32),
        background: FrameBackground,
    ) {
        renderer.begin_frame_with_clear(width, height, 1.0, background, self.frame_clear());
    }
}

/// How a frame repainted its target.
#[derive(Debug, Clone)]
pub enum FrameRepaint {
    /// No tree was painted this frame;
    /// the target holds whatever was laid down before it.
    NoTree,
    /// A tree was painted and the whole target counts as repainted:
    /// it was painted over all of it, or the frame also drew outside it or walked a second tree.
    Full,
    /// No tree was painted, but the frame drew outside one,
    /// so the whole target counts as repainted.
    OutsideTree,
    /// The static layer was blitted back only under `blitted`,
    /// and the dynamic draws painted over the rest an earlier frame left.
    Damage { blitted: Vec<Rect> },
}

impl FrameRepaint {
    /// How a walk that did `static_layer` with the layer repainted its target,
    /// `presented` when it kept the target and blitted the layer back only under those rects.
    #[must_use]
    pub fn of_walk(static_layer: StaticLayer, presented: Option<Vec<Rect>>) -> Self {
        match (static_layer, presented) {
            (StaticLayer::Blitted | StaticLayer::Patched, Some(blitted)) => {
                Self::Damage { blitted }
            }
            (
                StaticLayer::Unused
                | StaticLayer::Captured { .. }
                | StaticLayer::Blitted
                | StaticLayer::Patched
                | StaticLayer::Missed,
                _,
            ) => Self::Full,
        }
    }

    /// Pixels the frame repainted on a `width`×`height` target.
    #[must_use]
    pub fn area(&self, width: f32, height: f32) -> f32 {
        match self {
            Self::NoTree => 0.0,
            Self::Full | Self::OutsideTree => width * height,
            Self::Damage { blitted } => blitted.iter().map(Rect::area).sum(),
        }
    }
}

/// What a walk did with its static layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WalkOutcome {
    pub static_layer: StaticLayer,
    /// The area of the layer the walk re-rendered in place; zero unless it patched the layer.
    pub patched_area: f32,
}

impl WalkOutcome {
    #[must_use]
    pub fn of(result: &TreeResult) -> Self {
        Self {
            static_layer: result.static_layer,
            patched_area: result.patch_rects.iter().map(Rect::area).sum(),
        }
    }
}

/// How much of its target and of its static layer a frame repainted, in whole pixels,
/// for a host to tell a patched frame from a capture by its cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RepaintProfile {
    /// `None` for a frame that walked no tree.
    pub static_layer: Option<StaticLayer>,
    /// Fewer than the whole target only when the frame kept it and scissored to its damage.
    pub repainted_px: usize,
    /// Zero unless the frame patched the layer rather than capturing it whole.
    pub patched_px: usize,
}

impl RepaintProfile {
    /// The profile of a frame whose walk did `walk`, if it walked a tree,
    /// and that repainted its `width`×`height` target as `repaint`.
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "pixel counts of a display-sized surface, rounded for a log"
    )]
    pub fn of(
        walk: Option<WalkOutcome>,
        repaint: &FrameRepaint,
        (width, height): (u32, u32),
    ) -> Self {
        let whole_pixels = |area: f32| area.round().max(0.0) as usize;
        Self {
            static_layer: walk.map(|walk| walk.static_layer),
            repainted_px: whole_pixels(repaint.area(width as f32, height as f32)),
            patched_px: whole_pixels(walk.map_or(0.0, |walk| walk.patched_area)),
        }
    }

    /// What the frame did with its static layer, as one log value with no spaces in it.
    #[must_use]
    pub fn static_layer_name(&self) -> &'static str {
        match self.static_layer {
            None => "none",
            Some(StaticLayer::Unused) => "Unused",
            Some(StaticLayer::Captured { empty: false }) => "Captured",
            Some(StaticLayer::Captured { empty: true }) => "CapturedEmpty",
            Some(StaticLayer::Blitted) => "Blitted",
            Some(StaticLayer::Patched) => "Patched",
            Some(StaticLayer::Missed) => "Missed",
        }
    }
}

/// What a tree painted into rotating export buffers has to remember
/// to repaint only what moved.
#[derive(Debug, Default)]
pub struct DamageHistory {
    /// Dynamic regions from the last two walks, in logical pixels.
    ///
    /// Two, because the export buffers rotate: the buffer being drawn into was
    /// last painted two frames ago, so anything that moved in *either* of the
    /// intervening frames still has to be repainted or a stale pixel survives.
    recent: [Vec<Rect>; EXPORT_BUFFERS],

    /// How many upcoming frames must repaint in full because the export buffer
    /// they will paint does not hold what the frame before it showed.
    ///
    /// A frame paints one buffer, so changed static content reaches only that
    /// one while the next frame scissors to damage — and the two alternate on
    /// screen, flickering the change in and out at the display rate.
    stale_buffers: usize,

    /// [`Self::frame_damage`]'s last answer and the inputs it came from:
    /// a host asks twice a frame, and merging the rects costs more than comparing them.
    memo: RefCell<Option<DamageMemo>>,
}

/// A [`DamageHistory::frame_damage`] answer with the surface size, as bits,
/// and the two walks' rects it was worked out from.
#[derive(Debug)]
struct DamageMemo {
    size: (u32, u32),
    recent: [Vec<Rect>; EXPORT_BUFFERS],
    damage: Option<Vec<Rect>>,
}

impl DamageHistory {
    /// A history whose last two walks both moved `rects` and that owes no buffer a repaint,
    /// as a settled animation leaves it.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn settled(rects: &[Rect]) -> Self {
        Self {
            recent: [rects.to_vec(), rects.to_vec()],
            ..Self::default()
        }
    }

    /// Damage for the frame about to render, or empty to repaint everything.
    ///
    /// Empty while a buffer is owed a full repaint: a frame catching a buffer
    /// up on content it never received is painting exactly what the dynamic
    /// regions leave out.
    #[must_use]
    pub fn frame_damage(&self, width: f32, height: f32) -> Vec<Rect> {
        self.known_damage(width, height).unwrap_or_default()
    }

    /// Damage for the frame about to render, empty when nothing moved,
    /// or `None` to repaint everything: a buffer is owed a full repaint,
    /// or the damage covers too much of the surface to be worth tracking.
    #[must_use]
    pub fn known_damage(&self, width: f32, height: f32) -> Option<Vec<Rect>> {
        if self.stale_buffers > 0 {
            return None;
        }
        let size = (width.to_bits(), height.to_bits());
        let mut memo = self.memo.borrow_mut();
        if let Some(memo) = memo.as_ref()
            && memo.size == size
            && memo.recent == self.recent
        {
            return memo.damage.clone();
        }
        let damage = damage_rects(&self.recent, width, height);
        *memo = Some(DamageMemo {
            size,
            recent: self.recent.clone(),
            damage: damage.clone(),
        });
        damage
    }

    /// What the next frame may find in its target:
    /// kept only for a frame that `replays_over_layer`, the cached tree over its static layer,
    /// with damage to scissor to.
    #[must_use]
    fn target_for(&self, replays_over_layer: bool, width: f32, height: f32) -> TargetContents {
        if replays_over_layer && !self.frame_damage(width, height).is_empty() {
            TargetContents::Preserved
        } else {
            TargetContents::Cleared
        }
    }

    /// Whether every buffer holds what the damage describes, short enough to track,
    /// so a frame that patches the layer may keep its target.
    fn tracks(&self, width: f32, height: f32) -> bool {
        self.known_damage(width, height).is_some()
    }

    /// Account for a walk that painted a frame into the next buffer.
    ///
    /// A frame whose static half may differ from what the other buffers hold
    /// owes them a full repaint: one that drew the layer anew,
    /// or a `fresh` tree painted without one.
    /// One that patched the layer owes them only the parts it patched,
    /// which [`Self::patched`] adds to its damage.
    fn walked(&mut self, committed: LayerCommit, fresh: bool, dynamic_rects: &[Rect]) {
        self.painted_in_full();
        self.recent.swap(0, 1);
        let newest = &mut self.recent[0];
        newest.clear();
        newest.extend_from_slice(dynamic_rects);
        let static_changed = match committed {
            LayerCommit::Reused | LayerCommit::Missed | LayerCommit::Patched => false,
            LayerCommit::Rewritten => true,
            LayerCommit::Unlayered => fresh,
        };
        if static_changed {
            self.stale_buffers = EXPORT_BUFFERS - 1;
        }
    }

    /// Count `rects` of the static layer, which the last walk re-rendered, among what it moved.
    fn patched(&mut self, rects: &[Rect]) {
        self.recent[0].extend_from_slice(rects);
    }

    /// The regions the last walk moved.
    #[must_use]
    pub fn newest(&self) -> &[Rect] {
        &self.recent[0]
    }

    /// What the last two walks moved, merged:
    /// where the buffer the last walk painted differs from the one painted before it.
    #[must_use]
    pub fn last_two_walks(&self) -> Vec<Rect> {
        self.recent
            .iter()
            .flatten()
            .copied()
            .coalesce_within(DAMAGE_MERGE_TOLERANCE)
    }

    fn painted_in_full(&mut self) {
        self.stale_buffers = self.stale_buffers.saturating_sub(1);
    }

    fn owe_every_buffer(&mut self) {
        self.stale_buffers = EXPORT_BUFFERS;
    }

    /// How many upcoming frames must repaint in full.
    #[must_use]
    pub fn owed_full_repaints(&self) -> usize {
        self.stale_buffers
    }
}

/// A tree's static layer together with the damage history of the buffers it paints into,
/// so every host plans, scissors and commits a frame by the same rules.
///
/// The walk itself stays with the host, which brings its own context to it.
#[derive(Debug)]
pub struct LayeredTree {
    static_layer: StaticLayerCache,
    damage: DamageHistory,
    /// What the host left in the target the running render paints;
    /// `None` once a draw took it, or outside a render.
    held_target: Option<TargetContents>,
}

/// Where the tree the next frame draws comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameSource {
    /// The cached tree, replayed.
    Replay,
    /// A tree built for the frame.
    NewTree,
}

/// What one frame does with its tree's layer, and the damage it scissors to.
#[derive(Debug)]
pub struct LayeredFrame {
    plan: LayerPlan,
    fresh: bool,
    /// The damage the frame scissors to when it keeps its target,
    /// which only a reuse or a patch of the layer over a tracked history does.
    kept: Option<Vec<Rect>>,
}

impl LayeredFrame {
    /// What the walk of the frame finds in its target.
    #[must_use]
    pub fn walk_target(&self) -> WalkTarget<'_> {
        match &self.kept {
            Some(damage) => WalkTarget::Kept(damage),
            None => WalkTarget::Cleared,
        }
    }

    #[must_use]
    pub fn plan(&self) -> &LayerPlan {
        &self.plan
    }
}

impl LayeredTree {
    #[must_use]
    pub fn new(static_layer: StaticLayerCache) -> Self {
        Self {
            static_layer,
            damage: DamageHistory::default(),
            held_target: None,
        }
    }

    /// What the next frame at `size` may find in its target:
    /// a replay keeps it over a live layer with damage to scissor to,
    /// and a new tree keeps it when it [`Self::may_patch`] the layer.
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        reason = "display sizes are well below f32 mantissa precision"
    )]
    pub fn next_target(&self, source: FrameSource, size: (u32, u32)) -> TargetContents {
        match source {
            FrameSource::Replay => {
                self.damage
                    .target_for(self.static_layer.is_on(), size.0 as f32, size.1 as f32)
            }
            FrameSource::NewTree if self.may_patch(size) => TargetContents::Preserved,
            FrameSource::NewTree => TargetContents::Cleared,
        }
    }

    /// Hold `target`, what the host left in the target the render about to start paints,
    /// for the render's first draw to take.
    pub fn hold_target(&mut self, target: TargetContents) {
        self.held_target = Some(target);
    }

    /// What the host left in the target, for the render's first draw to plan against.
    /// A later draw finds the target as the first left it, which it treats as cleared.
    pub fn take_target(&mut self) -> TargetContents {
        self.held_target.take().unwrap_or(TargetContents::Cleared)
    }

    /// End the render, returning whether the caller must clear the target.
    /// A target no draw took holds nothing the damage history describes,
    /// so every buffer is owed a full repaint, and a kept one still shows the frame before last.
    #[must_use = "a kept target no draw took still shows the frame before last"]
    pub fn settle(&mut self) -> bool {
        let Some(untaken) = self.held_target.take() else {
            return false;
        };
        self.damage.owe_every_buffer();
        untaken == TargetContents::Preserved
    }

    /// Whether a frame of a new tree at `size` may keep its target:
    /// it can patch the held layer, and every buffer holds what the damage describes.
    /// The frame decides once its tree is planned: a plan that can neither reuse nor patch the layer
    /// clears the target, and a patch that has to capture after all repaints all of it.
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        reason = "display sizes are well below f32 mantissa precision"
    )]
    pub fn may_patch(&self, size: (u32, u32)) -> bool {
        self.static_layer.can_patch(size) && self.damage.tracks(size.0 as f32, size.1 as f32)
    }

    /// Plan `tree`'s frame over a target holding `target`, clearing a kept target
    /// the plan cannot draw over or the damage history no longer describes.
    pub fn begin(
        &mut self,
        renderer: &mut dyn Renderer,
        tree: FrameTree,
        target: TargetContents,
        width: f32,
        height: f32,
    ) -> LayeredFrame {
        let fresh = tree.fresh;
        let plan = self.static_layer.plan(renderer, tree);
        let draws_over = matches!(plan, LayerPlan::Reuse(_) | LayerPlan::Patch(_));
        // A buffer the history no longer describes holds pixels no damage covers.
        let kept = match target {
            TargetContents::Preserved if draws_over => self.damage.known_damage(width, height),
            TargetContents::Preserved | TargetContents::Cleared => None,
        };
        if target == TargetContents::Preserved && kept.is_none() {
            renderer.clear_frame();
        }
        LayeredFrame { plan, fresh, kept }
    }

    /// Plan a frame that paints the tree in full and leaves the layer alone,
    /// clearing the target first if it was kept.
    pub fn begin_unlayered(
        renderer: &mut dyn Renderer,
        target: TargetContents,
        fresh: bool,
    ) -> LayeredFrame {
        if target == TargetContents::Preserved {
            renderer.clear_frame();
        }
        LayeredFrame {
            plan: LayerPlan::Ignore,
            fresh,
            kept: None,
        }
    }

    /// What the walk of `frame` is asked to do with the layer.
    #[must_use]
    pub fn layer_use(&self, frame: &LayeredFrame) -> LayerUse<'_> {
        self.static_layer.layer_use(frame.plan)
    }

    /// `ctx` set up to walk `frame` of a tree hashed as `node_hashes`:
    /// what to do with the layer, the damage to scissor to over a kept target,
    /// and the hashes a walk patches the layer by and records its nodes from.
    #[must_use]
    pub fn walk_context<'a>(
        &'a self,
        frame: &'a LayeredFrame,
        node_hashes: Option<&'a NodeHashes>,
        ctx: ProcessContext<'a>,
    ) -> ProcessContext<'a> {
        ProcessContext {
            static_layer: self.layer_use(frame),
            target: frame.walk_target(),
            node_hashes,
            ..ctx
        }
    }

    /// Account for the walk of `frame`, which `result` describes,
    /// and say how it repainted its target.
    ///
    /// Keeps the nodes the walk drew the layer from, so the next frame can patch it.
    /// `walked_assets` is the asset generation after the walk,
    /// as [`StaticLayerCache::commit`] takes it.
    pub fn finish_walk(
        &mut self,
        renderer: &mut dyn Renderer,
        frame: &LayeredFrame,
        result: &mut TreeResult,
        walked_assets: AssetGeneration,
    ) -> FrameRepaint {
        let committed = self.static_layer.commit(
            renderer,
            frame.plan,
            result.static_layer,
            result.layer_nodes.take(),
            walked_assets,
        );
        self.damage
            .walked(committed, frame.fresh, &result.dynamic_rects);
        self.damage.patched(&result.patch_rects);
        FrameRepaint::of_walk(result.static_layer, result.presented.take())
    }

    /// Account for a frame whose walk failed partway through its target:
    /// count on the layer no more, and repaint every buffer in full.
    pub fn fail(&mut self) {
        self.static_layer.forget();
        self.damage.owe_every_buffer();
    }

    /// [`Self::fail`] for a walk of `frame` that failed partway,
    /// clearing a target it kept in `renderer`:
    /// whatever the render draws after would show the frame before last through what the walk left.
    pub fn fail_walk(&mut self, renderer: &mut dyn Renderer, frame: &LayeredFrame) {
        if frame.kept.is_some() {
            renderer.clear_frame();
        }
        self.fail();
    }

    /// Repaint every buffer in full, for a target whose buffers
    /// hold nothing the damage history describes.
    pub fn owe_every_buffer(&mut self) {
        self.damage.owe_every_buffer();
    }

    /// Free the layer in `renderer`, as [`StaticLayerCache::release`] does.
    pub fn release(&mut self, renderer: &mut dyn Renderer) {
        self.static_layer.release(renderer);
    }

    #[must_use]
    pub fn static_layer(&self) -> &StaticLayerCache {
        &self.static_layer
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn static_layer_mut(&mut self) -> &mut StaticLayerCache {
        &mut self.static_layer
    }

    #[must_use]
    pub fn damage(&self) -> &DamageHistory {
        &self.damage
    }

    /// Where the buffer the frame that repainted as `last` painted differs
    /// from the one painted before it, `None` when the whole buffer has to count.
    ///
    /// Only a damage repaint left the rest as it was,
    /// and the last two walks moved what differs.
    #[must_use]
    pub fn committed_damage(&self, last: &FrameRepaint) -> Option<Vec<Rect>> {
        match last {
            FrameRepaint::Damage { .. } => Some(self.damage.last_two_walks()),
            FrameRepaint::NoTree | FrameRepaint::Full | FrameRepaint::OutsideTree => None,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn damage_mut(&mut self) -> &mut DamageHistory {
        &mut self.damage
    }
}

/// How much larger than the two rects apart a merged damage rect may be.
///
/// The blit paints each rect separately, so merging only pays while the union
/// covers no more than the pair does.
pub(crate) const DAMAGE_MERGE_TOLERANCE: f32 = 1.0;

/// Damage covering the last two frames, empty when nothing moved,
/// or `None` to repaint everything.
///
/// `None` when the regions cover more of the surface than the cap from [`damage_max_fraction`]:
/// past that the bookkeeping and extra draw calls cost more than the pixels they save.
fn damage_rects(
    recent: &[Vec<Rect>; EXPORT_BUFFERS],
    width: f32,
    height: f32,
) -> Option<Vec<Rect>> {
    let surface = width * height;
    if surface <= 0.0 {
        return None;
    }
    if recent.iter().all(Vec::is_empty) {
        return Some(Vec::new());
    }
    let rects = recent
        .iter()
        .flatten()
        .copied()
        .coalesce_within(DAMAGE_MERGE_TOLERANCE);
    // Rectangles that cross survive coalescing,
    // so their shared area counts twice, just as the per-rect blit paints it.
    let covered: f32 = rects.iter().map(|Rect { w, h, .. }| w * h).sum();
    (covered / surface <= damage_max_fraction()).then_some(rects)
}

/// The damage cap in percent of the surface, unless `BMC_DAMAGE_MAX_PCT` sets one.
const DEFAULT_DAMAGE_MAX_PCT: f32 = 80.0;

/// Share of the surface above which damage tracking is abandoned.
pub(crate) fn damage_max_fraction() -> f32 {
    static MAX: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *MAX.get_or_init(|| {
        std::env::var("BMC_DAMAGE_MAX_PCT")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|pct| (0.0..=100.0).contains(pct))
            .unwrap_or(DEFAULT_DAMAGE_MAX_PCT)
            / 100.0
    })
}

#[cfg(test)]
mod tests;
