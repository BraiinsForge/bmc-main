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

//! One frame's pass over the tree: layout, the static/dynamic split, and rendering.

use super::Node;
use super::decode::deserialize_tree;
#[cfg(feature = "frame-timings")]
use super::gpu_pass_timing_enabled;
use super::layer_nodes::LayerWalk;
use super::layout::NodeContext;
use super::layout::build_taffy_node;
use super::layout::compute_taffy_layout;
use super::paint::render_taffy_node;
use super::walk::AnimationContext;
use super::walk::DynamicHalf;
use super::walk::EmitMode;
use super::walk::Outlines;
use super::walk::StaticLayer;
use super::walk::TreeResult;
use crate::components::modal::{ModalInfo, render_modal};
use crate::interaction::InteractionState;
use crate::interaction::Rect;
use crate::partition::HostPaintState;
use crate::partition::subtree::{self, LayerNodes, NodeHashes};
use crate::renderer::prelude::*;
use crate::renderer::{LayerOwner, RenderTarget, RendererAssetResolver};
use crate::{
    AnimationState, FrameTimings, ModalState, ScrollState, TransitionState, TransitionStateKey,
};
use anyhow::Result;
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hasher;
#[cfg(feature = "frame-timings")]
use std::time::Instant;
use taffy::prelude::*;

/// What a frame does with the renderer's cached static layer.
///
/// Capturing and reusing are alternatives, not flags: a frame either rebuilds
/// the layer or paints the stored one. Only meaningful under [`EmitMode::All`].
///
/// Capturing and reusing name the owner whose layer they use:
/// one renderer serves every widget slot and system overlay.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum LayerUse<'a> {
    /// Leave the layer alone and emit the whole tree: for a caller with no layer,
    /// as the gallery, or a frame that must not use one, as a prewarm.
    #[default]
    Ignore,
    /// Re-render the static half into the layer, then emit the dynamic half
    /// over it. For a frame whose static content has changed, or the first one.
    Capture(&'a LayerOwner),
    /// Blit the stored layer instead of rasterising the static half again.
    /// Recaptures a layer captured over another background,
    /// and falls back to a full pass if the blit fails.
    Reuse(&'a LayerOwner),
    /// Re-render only the parts of the layer whose subtrees changed since it held these nodes,
    /// then blit it as a reuse does. Captures it whole when too much changed,
    /// or when the frame was handed no node hashes.
    Patch(&'a LayerOwner, &'a LayerNodes),
}

/// Per-frame mutable state passed through the render pipeline.
///
/// Bundles the persistent interaction/modal/scroll/animation/transition
/// caches plus the current frame's counter and delta into a single
/// reference-bag, so [`process_tree`] and [`layout_and_render`] don't need
/// a 12-argument signature each.
#[expect(missing_debug_implementations)]
pub struct ProcessContext<'a> {
    pub interaction: &'a mut InteractionState,
    pub modal_states: &'a mut HashMap<String, ModalState>,
    pub scroll_states: &'a mut HashMap<String, ScrollState>,
    pub animation_states: &'a mut HashMap<u64, AnimationState>,
    pub transition_states: &'a mut HashMap<TransitionStateKey, TransitionState>,
    pub taffy: &'a mut TaffyTree<NodeContext>,
    pub frame_counter: u64,
    pub delta_ms: u32,
    /// Injected unix-seconds clock for host-formatted time nodes.
    pub now_unix_secs: i64,
    /// Words host-formatted labels, such as a relative time, in the device language.
    pub intl: &'a bmc_intl::Intl,
    /// The relative times already worded, kept by whoever renders the tree frame after frame.
    pub rel_time: &'a crate::components::RelTimeWords,
    /// Which half of the static/dynamic partition to emit; see [`EmitMode`].
    /// [`EmitMode::All`] reproduces a full frame.
    pub emit: EmitMode,

    pub target: WalkTarget<'a>,
    /// What this frame does with the cached static layer; see [`LayerUse`].
    pub static_layer: LayerUse<'a>,
    /// Report the laid-out boxes in [`TreeResult::layout_outlines`],
    /// for a host to outline over the frame.
    pub layout_outlines: bool,
    /// Stroke an outline around each laid-out box into the frame itself,
    /// as [`super::debug_layout_enabled`] asks of a host whose flag cannot change.
    pub stroke_outlines: bool,
    /// The tree's per-node hashes, so a frame that draws the static layer
    /// reports its nodes in [`TreeResult::layer_nodes`].
    pub node_hashes: Option<&'a NodeHashes>,
    /// What the walk does with the layout of the last frame and of this one.
    pub layout_cache: LayoutCache<'a>,
}

/// What the target a walk paints holds before it starts.
#[derive(Debug, Clone, Copy)]
pub enum WalkTarget<'a> {
    /// Cleared or undefined, so the walk repaints all of it.
    Cleared,
    /// Holds the frame these regions, in logical pixels, were worked out against:
    /// the layer is blitted back only under them and the rects the walk patches,
    /// even when there are none.
    ///
    /// They come from the *previous* frames' walks: the damage has to be known
    /// before the layer is composited rather than after the walk that would discover it.
    /// Everything painted outside the layer records its rect each walk,
    /// so the rest of the target holds nothing but layer pixels.
    Kept(&'a [Rect]),
}

/// Where a walk keeps its layout for a later frame
/// of the same tree, and whether it may use it.
#[derive(Debug, Default)]
pub enum LayoutCache<'a> {
    /// Lay out every frame and keep nothing.
    #[default]
    Off,
    /// Lay out and keep the layout here.
    Keep(&'a mut Option<LaidOut>),
    /// The tree is the one the kept layout
    /// was computed for, so reuse it while it fits.
    SameTree(&'a mut Option<LaidOut>),
}

impl LayoutCache<'_> {
    /// The same store, telling the walk its tree
    /// is the one it was kept for.
    #[must_use]
    pub fn for_the_same_tree(self) -> Self {
        match self {
            Self::Keep(kept) | Self::SameTree(kept) => Self::SameTree(kept),
            Self::Off => Self::Off,
        }
    }
}

/// A tree's layout as a frame computed it,
/// which a later frame of the same tree reuses.
///
/// Kept only for a tree whose layout cannot change
/// from frame to frame: no relative time, whose words
/// follow the clock, and no modal, whose rendering
/// lays its body out in the same taffy tree.
#[derive(Debug)]
pub struct LaidOut {
    pub(crate) root_id: taffy::NodeId,
    pub(crate) size: (f32, f32),
    /// `Intl::wording`, as the layout holds its paragraphs already cased.
    pub(crate) wording: (bmc_intl::Language, u64),
    pub(crate) content_size: (f32, f32),
}

impl ProcessContext<'_> {
    fn outlines(&self) -> Outlines {
        Outlines {
            record: self.layout_outlines,
            stroke: self.stroke_outlines,
        }
    }
}

/// Process a tree: deserialize, layout, render.
///
/// Returns `(tree_node, result, has_active_animations, timings)` — the caller
/// can cache `tree_node` for animation-only frames to skip deserialization.
pub fn process_tree(
    data: &[u8],
    width: f32,
    height: f32,
    renderer: &mut dyn Renderer,
    ctx: &mut ProcessContext<'_>,
) -> Result<(Node, TreeResult, bool, FrameTimings)> {
    let mut timings = FrameTimings::default();

    // Phase 1: Deserialize
    #[cfg(feature = "frame-timings")]
    let t0 = Instant::now();
    let tree_node = deserialize_tree(data)?;
    #[cfg(feature = "frame-timings")]
    {
        timings.deserialize_us = elapsed_us(t0);
    }

    let (result, has_active) =
        layout_and_render(&tree_node, width, height, renderer, &mut timings, ctx)?;

    Ok((tree_node, result, has_active, timings))
}

/// Layout and render a previously deserialized tree.
///
/// Populates `timings.layout_us` and `timings.render_us`.
pub fn layout_and_render(
    tree_node: &Node,
    width: f32,
    height: f32,
    renderer: &mut dyn Renderer,
    timings: &mut FrameTimings,
    ctx: &mut ProcessContext<'_>,
) -> Result<(TreeResult, bool)> {
    layout_and_render_inner(tree_node, width, height, renderer, None, timings, ctx)
}

/// Layout and render a tree, resolving suspended assets immediately before their draws.
pub fn layout_and_render_with_asset_resolver(
    tree_node: &Node,
    width: f32,
    height: f32,
    renderer: &mut dyn Renderer,
    resolver: &mut dyn RendererAssetResolver,
    timings: &mut FrameTimings,
    ctx: &mut ProcessContext<'_>,
) -> Result<(TreeResult, bool)> {
    layout_and_render_inner(
        tree_node,
        width,
        height,
        renderer,
        Some(resolver),
        timings,
        ctx,
    )
}

/// Build the Taffy tree for `tree_node` and compute its layout at `width` x `height`.
fn lay_out(
    tree_node: &Node,
    width: f32,
    height: f32,
    renderer: &mut dyn Renderer,
    timings: &mut FrameTimings,
    ctx: &mut ProcessContext<'_>,
) -> Result<(taffy::NodeId, TreeResult, Vec<ModalInfo>)> {
    if let LayoutCache::SameTree(Some(laid_out)) = &ctx.layout_cache
        && laid_out.size == (width, height)
        && laid_out.wording == ctx.intl.wording()
    {
        let result = TreeResult {
            content_size: laid_out.content_size,
            ..TreeResult::default()
        };
        return Ok((laid_out.root_id, result, Vec::new()));
    }

    #[cfg(feature = "frame-timings")]
    let t1 = Instant::now();

    let mut result = TreeResult::default();
    let mut modals: Vec<ModalInfo> = Vec::new();

    // Reuse taffy tree — clear nodes but keep internal allocations
    ctx.taffy.clear();
    ctx.rel_time.begin_frame();
    let root_id = build_taffy_node(
        ctx.taffy,
        tree_node,
        ctx.now_unix_secs,
        ctx.intl,
        ctx.rel_time,
        &mut result,
        &mut modals,
    )?;

    pin_root_size(ctx.taffy, root_id, width, height)?;

    #[cfg(feature = "frame-timings")]
    {
        timings.taffy_build_us = elapsed_us(t1);
    }

    #[cfg(feature = "frame-timings")]
    let t_compute = Instant::now();
    compute_taffy_layout(ctx.taffy, root_id, renderer)?;
    #[cfg(feature = "frame-timings")]
    {
        timings.taffy_compute_us = elapsed_us(t_compute);
        let (misses, entries) = renderer.paragraph_cache_stats();
        timings.paragraph_misses = misses;
        timings.paragraph_entries = u32::try_from(entries).unwrap_or(u32::MAX);
    }

    result.content_size = root_content_size(ctx.taffy, root_id);
    if let LayoutCache::Keep(kept) | LayoutCache::SameTree(kept) = &mut ctx.layout_cache {
        **kept = (result.next_frame_delay_ms.is_none() && modals.is_empty()).then_some(LaidOut {
            root_id,
            size: (width, height),
            wording: ctx.intl.wording(),
            content_size: result.content_size,
        });
    }

    #[cfg(feature = "frame-timings")]
    {
        timings.layout_us = elapsed_us(t1);
    }
    #[cfg(not(feature = "frame-timings"))]
    let _ = timings;
    Ok((root_id, result, modals))
}

fn layout_and_render_inner(
    tree_node: &Node,
    width: f32,
    height: f32,
    renderer: &mut dyn Renderer,
    resolver: Option<&mut dyn RendererAssetResolver>,
    timings: &mut FrameTimings,
    ctx: &mut ProcessContext<'_>,
) -> Result<(TreeResult, bool)> {
    let (root_id, mut result, modals) = lay_out(tree_node, width, height, renderer, timings, ctx)?;
    let layer_walk = layer_walk(tree_node, root_id, renderer, ctx);
    let scroll_before = layer_walk
        .is_some()
        .then(|| scroll_offsets(ctx.scroll_states));

    // Phase 3: Render
    #[cfg(feature = "frame-timings")]
    let t2 = Instant::now();

    let outlines = ctx.outlines();
    let mut anim_ctx = AnimationContext {
        emit: ctx.emit,
        animation_states: ctx.animation_states,
        transition_states: ctx.transition_states,
        delta_ms: ctx.delta_ms,
        frame_counter: ctx.frame_counter,
        draw_counter: 0,
        canvas_index: 0,
        draw_in_canvas: 0,
        mesh_slot_counter: 0,
        dynamic_half: DynamicHalf::default(),
        layer_painted: false,
        has_active: false,
        now_unix_secs: ctx.now_unix_secs,
        intl: ctx.intl,
        rel_time: ctx.rel_time,
        outlines,
        layer_walk,
    };
    let resolver = resolver.map(RefCell::new);
    let mut target = RenderTarget::new(renderer, resolver.as_ref());

    render_tree(
        root_id,
        width,
        height,
        &mut target,
        ctx.taffy,
        ctx.interaction,
        ctx.scroll_states,
        ctx.static_layer,
        ctx.target,
        &mut result,
        timings,
        &mut anim_ctx,
    );

    render_modal_overlays(
        &modals,
        width,
        height,
        &mut target,
        ctx.interaction,
        ctx.modal_states,
        ctx.scroll_states,
        ctx.delta_ms,
        ctx.taffy,
        &mut result,
        &mut anim_ctx,
    );

    record_modal_damage(ctx.modal_states, width, height, &mut result);

    sweep_stale_state(&mut anim_ctx, ctx.frame_counter, timings);
    #[cfg(feature = "frame-timings")]
    {
        timings.hit_region_count = ctx.interaction.hit_region_count();
        timings.dynamic_node_count = result.dynamic_node_count;
        timings.dynamic_area_pct = dynamic_area_pct(result.dynamic_bounds, width, height);
        timings.render_us = elapsed_us(t2);
    }

    // Ends `anim_ctx`'s borrows of `ctx` before the check below takes it.
    let has_active = anim_ctx.has_active;
    let layer_walk = anim_ctx.layer_walk.take();
    let _ = anim_ctx;
    // A drag or a clamp that moved a scroll container during the walk
    // leaves the layer at an offset its nodes were not hashed at.
    let drew_nodes = match result.static_layer {
        StaticLayer::Captured { .. } | StaticLayer::Patched => true,
        // A patch that found nothing to re-render still diffed the tree's nodes.
        StaticLayer::Blitted => matches!(ctx.static_layer, LayerUse::Patch(..)),
        StaticLayer::Unused | StaticLayer::Missed => false,
    };
    if drew_nodes && scroll_before.is_some_and(|before| scroll_offsets(ctx.scroll_states) == before)
    {
        result.layer_nodes = layer_walk.map(|walk| walk.nodes);
    }

    // Progress alone is ambiguous: 0.0 means "fully closed" only when `is_open`
    // is false, and otherwise means the modal has just started opening.
    let modal_animating = ctx.modal_states.values().any(|s| {
        if s.is_open {
            s.animation_progress < 1.0
        } else {
            s.animation_progress > 0.0
        }
    });

    Ok((result, has_active || modal_animating))
}

/// The nodes of the tree laid out from `root_id`, for a frame that draws the static layer.
fn layer_walk(
    tree_node: &Node,
    root_id: NodeId,
    renderer: &mut dyn Renderer,
    ctx: &ProcessContext<'_>,
) -> Option<LayerWalk> {
    let hashes = ctx.node_hashes?;
    match ctx.static_layer {
        LayerUse::Capture(_) | LayerUse::Patch(..) => {}
        LayerUse::Ignore | LayerUse::Reuse(_) => return None,
    }
    let host = HostPaintState {
        pressed_key: ctx.interaction.pressed_key(),
        scroll_offsets: ctx.scroll_states,
    };
    LayerWalk::build(tree_node, hashes, ctx.taffy, root_id, renderer, host)
}

/// Every scroll container's offset folded into one value, to tell whether any moved.
fn scroll_offsets(scroll_states: &HashMap<String, ScrollState>) -> u64 {
    // `HashMap` iteration order is unspecified, so fold with XOR rather than in sequence.
    scroll_states.iter().fold(0, |acc, (key, state)| {
        let mut entry = crate::partition::seeded_hasher();
        entry.write(key.as_bytes());
        entry.write_u32(state.scroll_offset.to_bits());
        acc ^ entry.finish()
    })
}

/// Damage the whole surface while a modal is on screen.
///
/// A modal lays out as a `Display::None` leaf and is painted by a later overlay
/// pass, so nothing has described its backdrop to damage tracking. Left
/// unrecorded, the darkening lands only inside the rects the walk reported, and
/// the pixels it covered never repaint once it closes.
///
/// The whole surface, not the panel: the backdrop dims everything. Call after
/// the overlay pass, where a modal's state first appears, or the frame it opens
/// on records nothing.
fn record_modal_damage(
    modal_states: &HashMap<String, ModalState>,
    width: f32,
    height: f32,
    result: &mut TreeResult,
) {
    let visible = modal_states
        .values()
        .any(|s| s.is_open || s.animation_progress > 0.0);
    if !visible {
        return;
    }
    let surface = Rect::new(0.0, 0.0, width, height);
    Rect::union_bounds(&mut result.dynamic_bounds, surface);
    result.dynamic_rects.push(surface);
    result.dynamic_node_count += 1;
}

/// Paint the frame's open modals, always emitting in full.
///
/// A modal is never in the cached layer, so the static half of its body has
/// nowhere else to come from: emitting under [`EmitMode::DynamicOnly`], which is
/// where [`render_tree`] leaves `emit` after a blit, drops the body text.
#[expect(clippy::too_many_arguments, reason = "render plumbing is irreducible")]
fn render_modal_overlays(
    modals: &[ModalInfo],
    width: f32,
    height: f32,
    renderer: &mut RenderTarget<'_, '_, '_>,
    interaction: &mut InteractionState,
    modal_states: &mut HashMap<String, ModalState>,
    scroll_states: &mut HashMap<String, ScrollState>,
    delta_ms: u32,
    taffy: &mut TaffyTree<NodeContext>,
    result: &mut TreeResult,
    anim_ctx: &mut AnimationContext<'_>,
) {
    if modals.is_empty() {
        return;
    }
    let emit_before = anim_ctx.emit;
    anim_ctx.emit = EmitMode::All;
    // An overlay paints over the whole frame, layer and dynamic half alike,
    // so it starts its own paint order rather than inheriting the tree's.
    let painted_before = std::mem::take(&mut anim_ctx.dynamic_half);
    for modal in modals {
        render_modal(
            modal,
            width,
            height,
            renderer,
            interaction,
            modal_states,
            scroll_states,
            delta_ms,
            result,
            anim_ctx,
            taffy,
        );
    }
    anim_ctx.emit = emit_before;
    anim_ctx.dynamic_half = painted_before;
}

/// Render the tree, splitting into a static and a dynamic pass when this frame
/// is refreshing the cached layer.
///
/// A refreshing frame renders in the same shape as one reusing the layer:
/// static into the layer, blit, dynamic on top — so static content is
/// rasterised once per guest frame rather than once for the screen and again
/// for the layer. Falls back to one full pass when the layer is unavailable.
#[expect(clippy::too_many_arguments, reason = "render plumbing is irreducible")]
fn render_tree(
    root_id: taffy::NodeId,
    width: f32,
    height: f32,
    renderer: &mut RenderTarget<'_, '_, '_>,
    taffy: &TaffyTree<NodeContext>,
    interaction: &mut InteractionState,
    scroll_states: &mut HashMap<String, ScrollState>,
    static_layer: LayerUse<'_>,
    walk_target: WalkTarget<'_>,
    result: &mut TreeResult,
    timings: &mut FrameTimings,
    anim_ctx: &mut AnimationContext<'_>,
) {
    // The parameter stays either way, so callers need no cfg of their own.
    #[cfg(not(feature = "frame-timings"))]
    let _ = timings;

    // Drain whatever is already queued so the first measured pass is not
    // charged for work recorded before it.
    #[cfg(feature = "frame-timings")]
    let pass_timing = gpu_pass_timing_enabled();
    #[cfg(feature = "frame-timings")]
    if pass_timing {
        renderer.flush_and_fence_us();
    }

    let mut walk = TreeWalk {
        taffy,
        root_id,
        size: (width, height),
        interaction,
        scroll_states,
    };
    let static_layer = checked_layer_use(static_layer, renderer);
    match (anim_ctx.emit, static_layer) {
        (EmitMode::All, LayerUse::Capture(owner)) => {
            capture_layer(owner, renderer, &mut walk, result, timings, anim_ctx);
        }
        (EmitMode::All, LayerUse::Patch(owner, held)) => {
            match patch_layer(owner, held, renderer, &mut walk, result, anim_ctx) {
                Some(rects) => {
                    #[cfg(feature = "frame-timings")]
                    if pass_timing {
                        timings.gpu_capture_us = renderer.flush_and_fence_us();
                    }
                    result.presented = match walk_target {
                        WalkTarget::Kept(damage) => {
                            let changed: Vec<Rect> = damage.iter().chain(&rects).copied().collect();
                            subtree::presented_rects(&changed, walk.size.0, walk.size.1)
                        }
                        WalkTarget::Cleared => None,
                    };
                    let blitted = match &result.presented {
                        Some(presented) => {
                            presented.is_empty()
                                || renderer.blit_static_layer_rects(owner, presented)
                        }
                        None => renderer.blit_static_layer(owner),
                    };
                    if blitted {
                        #[cfg(feature = "frame-timings")]
                        if pass_timing {
                            timings.gpu_blit_us = renderer.flush_and_fence_us();
                        }
                        // With nothing to re-render, the layer was simply reused.
                        result.static_layer = if rects.is_empty() {
                            StaticLayer::Blitted
                        } else {
                            StaticLayer::Patched
                        };
                        result.patch_rects = rects;
                        anim_ctx.emit = EmitMode::DynamicOnly;
                    } else {
                        paint_in_full(renderer, result, anim_ctx);
                    }
                }
                None => capture_layer(owner, renderer, &mut walk, result, timings, anim_ctx),
            }
        }
        // Nothing static changed since the layer was captured,
        // so paint it rather than rasterising the same content again.
        (EmitMode::All, LayerUse::Reuse(owner)) => {
            // Over a kept target, blit back only under the damage:
            // the rest of the target still holds a correct earlier frame.
            result.presented = match walk_target {
                WalkTarget::Kept(damage) => Some(damage.to_vec()),
                WalkTarget::Cleared => None,
            };
            let blitted = match &result.presented {
                Some(presented) => {
                    presented.is_empty() || renderer.blit_static_layer_rects(owner, presented)
                }
                None => renderer.blit_static_layer(owner),
            };
            if blitted {
                result.static_layer = StaticLayer::Blitted;
                #[cfg(feature = "frame-timings")]
                if pass_timing {
                    timings.gpu_blit_us = renderer.flush_and_fence_us();
                }
                anim_ctx.emit = EmitMode::DynamicOnly;
            } else {
                paint_in_full(renderer, result, anim_ctx);
            }
        }
        (EmitMode::All, LayerUse::Ignore) | (EmitMode::StaticOnly | EmitMode::DynamicOnly, _) => {}
    }
    walk.pass(renderer, result, anim_ctx);

    #[cfg(feature = "frame-timings")]
    if pass_timing {
        timings.gpu_dynamic_us = renderer.flush_and_fence_us();
    }
}

/// The laid-out tree and the state a pass over it updates.
struct TreeWalk<'w> {
    taffy: &'w TaffyTree<NodeContext>,
    root_id: taffy::NodeId,
    size: (f32, f32),
    interaction: &'w mut InteractionState,
    scroll_states: &'w mut HashMap<String, ScrollState>,
}

impl TreeWalk<'_> {
    /// Walk the whole tree once, painting what `anim_ctx` emits.
    fn pass(
        &mut self,
        renderer: &mut RenderTarget<'_, '_, '_>,
        result: &mut TreeResult,
        anim_ctx: &mut AnimationContext<'_>,
    ) {
        render_taffy_node(
            self.taffy,
            self.root_id,
            0.0,
            0.0,
            renderer,
            self.interaction,
            self.scroll_states,
            result,
            anim_ctx,
            0,
        );
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "surface dimensions are small positive values"
    )]
    fn whole_size(&self) -> (u32, u32) {
        (self.size.0 as u32, self.size.1 as u32)
    }
}

/// Paint the static half into `owner`'s layer anew and blit it,
/// or the whole tree when the layer is unavailable.
fn capture_layer(
    owner: &LayerOwner,
    renderer: &mut RenderTarget<'_, '_, '_>,
    walk: &mut TreeWalk<'_>,
    result: &mut TreeResult,
    timings: &mut FrameTimings,
    anim_ctx: &mut AnimationContext<'_>,
) {
    #[cfg(not(feature = "frame-timings"))]
    let _ = timings;
    #[cfg(feature = "frame-timings")]
    let pass_timing = gpu_pass_timing_enabled();
    let (width, height) = walk.whole_size();
    let on_screen = if renderer.begin_static_layer(owner, width, height) {
        anim_ctx.emit = EmitMode::StaticOnly;
        walk.pass(renderer, result, anim_ctx);
        renderer.end_static_layer(owner);
        #[cfg(feature = "frame-timings")]
        if pass_timing {
            timings.gpu_capture_us = renderer.flush_and_fence_us();
        }
        let blitted = renderer.blit_static_layer(owner);
        #[cfg(feature = "frame-timings")]
        if pass_timing {
            timings.gpu_blit_us = renderer.flush_and_fence_us();
        }
        restart_walk(anim_ctx);
        blitted
    } else {
        false
    };
    if on_screen {
        result.static_layer = StaticLayer::Captured {
            empty: !anim_ctx.layer_painted,
        };
        anim_ctx.emit = EmitMode::DynamicOnly;
    } else {
        paint_in_full(renderer, result, anim_ctx);
    }
}

/// `static_layer`, turned into a capture when
/// the renderer has dropped the layer it would use.
fn checked_layer_use<'a>(
    static_layer: LayerUse<'a>,
    renderer: &RenderTarget<'_, '_, '_>,
) -> LayerUse<'a> {
    match static_layer {
        LayerUse::Reuse(owner) | LayerUse::Patch(owner, _)
            if renderer.static_layer_stale(owner) =>
        {
            log_capture("layer stale");
            LayerUse::Capture(owner)
        }
        LayerUse::Capture(_) => {
            log_capture("planned");
            static_layer
        }
        LayerUse::Ignore | LayerUse::Reuse(_) | LayerUse::Patch(..) => static_layer,
    }
}

/// Why a frame re-records its whole static layer
/// rather than patching or reusing it.
#[cfg_attr(
    not(feature = "profiling"),
    expect(unused_variables, reason = "logged when profiling")
)]
fn log_capture(reason: &str) {
    #[cfg(feature = "profiling")]
    tracing::info!(target: crate::profile::TARGET, reason, "static layer captured whole");
}

/// Repaint the parts of `owner`'s layer whose subtrees changed since it held `held`,
/// walking the static half once per part, scissored to it.
///
/// Returns the parts, or `None` when the layer has to be captured whole:
/// too much changed, the layer is gone, a node the patch left alone changed bands,
/// or the walk moved a scroll container off the offset its nodes were culled at.
fn patch_layer(
    owner: &LayerOwner,
    held: &LayerNodes,
    renderer: &mut RenderTarget<'_, '_, '_>,
    walk: &mut TreeWalk<'_>,
    result: &mut TreeResult,
    anim_ctx: &mut AnimationContext<'_>,
) -> Option<Vec<Rect>> {
    let Some(layer_walk) = anim_ctx.layer_walk.as_mut() else {
        log_capture("no nodes to diff");
        return None;
    };
    let diff = subtree::diff(held, &layer_walk.nodes);
    let Some(rects) = subtree::patch_rects(&diff.damage, walk.size.0, walk.size.1) else {
        #[cfg(feature = "profiling")]
        tracing::info!(target: crate::profile::TARGET, reason = "too much changed",
            damage_rects = diff.damage.len(),
            damage_px = diff.damage.iter().map(|rect| rect.w * rect.h).sum::<f32>(),
            "static layer captured whole");
        return None;
    };
    if rects.is_empty() {
        // No static walk runs to band the nodes, so they keep the bands the layer was drawn with,
        // as a reused layer does. A dynamic draw that comes or goes can still re-band a later node.
        layer_walk.nodes.copy_bands(held, &diff);
        return Some(rects);
    }
    let (width, height) = walk.whole_size();
    // The dynamic pass records them again, from the state its draws advance.
    let recorded = (
        result.dynamic_rects.len(),
        result.dynamic_bounds,
        result.dynamic_node_count,
    );
    let offsets_before = scroll_offsets(walk.scroll_states);
    anim_ctx.emit = EmitMode::StaticOnly;
    let mut patched = true;
    for &rect in &rects {
        // Taken before the layer is targeted, so giving up leaves nothing to end.
        let Some(layer_walk) = anim_ctx.layer_walk.as_mut() else {
            patched = false;
            break;
        };
        layer_walk.clip = Some(rect);
        // Cleared just before its own walk: cleared ahead of an earlier rect's walk,
        // the part the two share would be painted twice.
        if !renderer.begin_static_layer_patch(owner, width, height, rect) {
            log_capture("layer cannot be patched");
            patched = false;
            break;
        }
        renderer.push_scissor(rect.x, rect.y, rect.w, rect.h);
        walk.pass(renderer, result, anim_ctx);
        renderer.pop_scissor();
        renderer.end_static_layer(owner);
        restart_walk(anim_ctx);
    }
    anim_ctx.emit = EmitMode::All;
    // The walk clamps an offset to content that shrank under it.
    patched &= scroll_offsets(walk.scroll_states) == offsets_before;
    let (rects_before, bounds_before, count_before) = recorded;
    result.dynamic_rects.truncate(rects_before);
    result.dynamic_bounds = bounds_before;
    result.dynamic_node_count = count_before;
    let layer_walk = anim_ctx.layer_walk.as_mut()?;
    layer_walk.clip = None;
    let bands_match = layer_walk.nodes.bands_match(held, &diff);
    #[cfg(feature = "profiling")]
    if patched && !bands_match {
        tracing::info!(target: crate::profile::TARGET, reason = "untouched nodes moved bands",
            patch_rects = rects.len(), "static layer captured whole");
    }
    (patched && bands_match).then_some(rects)
}

/// Restart the positional counters, so the pass after a capture walks the tree
/// as a frame without one does.
fn restart_walk(anim_ctx: &mut AnimationContext<'_>) {
    // Animation state keys on `draw_counter`.
    anim_ctx.draw_counter = 0;
    anim_ctx.canvas_index = 0;
    // Bands are positional too: starting from what the last pass painted
    // would band the whole tree `Above` and repaint what the layer has
    // just supplied.
    anim_ctx.dynamic_half.clear();
    // The mesh atlas caches per slot and skips re-rendering when a slot
    // already holds the same mesh, so a draw landing on a different slot
    // depending on frame type would re-render on every alternation.
    anim_ctx.mesh_slot_counter = 0;
}

/// Give up on the layer for this frame and paint the whole tree over the frame's background.
fn paint_in_full(
    renderer: &mut RenderTarget<'_, '_, '_>,
    result: &mut TreeResult,
    anim_ctx: &mut AnimationContext<'_>,
) {
    // The walk repaints every draw but only where a draw paints,
    // so on a target the caller left uncleared,
    // whatever the dynamic half painted last frame would stay where it was.
    renderer.clear_frame();
    result.static_layer = StaticLayer::Missed;
    result.presented = None;
    anim_ctx.emit = EmitMode::All;
}

/// The root's laid-out content extent, or zero when layout produced none.
fn root_content_size(taffy: &TaffyTree<NodeContext>, root_id: NodeId) -> (f32, f32) {
    taffy.layout(root_id).map_or((0.0, 0.0), |layout| {
        (layout.content_size.width, layout.content_size.height)
    })
}

/// Override the root's size per axis: a non-zero value pins that axis, and zero
/// keeps the node's own style so its content sizes it.
fn pin_root_size(
    taffy: &mut TaffyTree<NodeContext>,
    root_id: NodeId,
    width: f32,
    height: f32,
) -> Result<()> {
    if width <= 0.0 && height <= 0.0 {
        return Ok(());
    }
    if let Ok(style) = taffy.style(root_id) {
        let mut new_style = style.clone();
        if width > 0.0 {
            new_style.size.width = length(width);
        }
        if height > 0.0 {
            new_style.size.height = length(height);
        }
        taffy.set_style(root_id, new_style)?;
    }
    Ok(())
}

/// Microseconds since `start`, saturating rather than wrapping.
#[cfg(feature = "frame-timings")]
fn elapsed_us(start: Instant) -> u32 {
    u32::try_from(start.elapsed().as_micros()).unwrap_or(u32::MAX)
}

/// Share of a `width` x `height` surface covered by `bounds`, in percent.
#[cfg(feature = "frame-timings")]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a percentage of a surface is a small non-negative value"
)]
fn dynamic_area_pct(bounds: Option<Rect>, width: f32, height: f32) -> u32 {
    let surface = width * height;
    if surface <= 0.0 {
        return 0;
    }
    bounds.map_or(0, |Rect { w, h, .. }| {
        (100.0 * w * h / surface).round() as u32
    })
}

/// Drop animation and transition states no walk touched this frame, and record
/// what survived.
///
/// Both are keyed by content, so a node that stopped drawing would otherwise
/// keep its state alive forever. The counts ride along because this is the only
/// point where the swept sizes are known.
fn sweep_stale_state(
    anim_ctx: &mut AnimationContext<'_>,
    frame_counter: u64,
    timings: &mut FrameTimings,
) {
    // The parameter stays either way, so callers need no cfg of their own.
    #[cfg(not(feature = "frame-timings"))]
    let _ = timings;

    anim_ctx
        .animation_states
        .retain(|_, s| s.last_seen_frame >= frame_counter);
    anim_ctx
        .transition_states
        .retain(|_, s| s.last_seen_frame >= frame_counter);

    #[cfg(feature = "frame-timings")]
    {
        timings.animation_state_count = anim_ctx.animation_states.len();
        timings.transition_state_count = anim_ctx.transition_states.len();
    }
}
