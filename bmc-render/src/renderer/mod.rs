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

//! Abstract rendering backend for the widget tree.
//!
//! All coordinates are f32. Implementations may round to integer
//! internally if the backend requires it.

use bmc_ui::colors::Color;
use bmc_ui::{
    ArcAnchor, ArcCap, ArcFill, ArcSegments, ArcTextFacing, AutoFit, BitmapId, Fill, MeshId, Span,
    SvgId, TextStyle,
};

use crate::gpu::mesh::MeshDrawArgs;
use crate::interaction::Rect;

pub(crate) mod reservations;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

/// Renamed on re-export: `Counters` alone says nothing at this surface,
/// where a second set of text counters lives beside it.
pub use crate::gpu::glyph_cache::Counters as GlyphCacheCounters;

mod render_target;

pub(crate) use render_target::RenderTarget;

/// Brings every renderer sub-trait into scope, so their methods resolve on a
/// concrete renderer as well as on `dyn Renderer`.
pub mod prelude {
    pub use super::{
        RenderAssets, RenderFrame, RenderOffscreen, RenderShapes, RenderText, Renderer,
    };
}

/// Paragraph layout cache tallies, monotonic over the renderer's lifetime.
/// Kept apart from [`GlyphCacheCounters`]: shaping and rasterization are
/// separate caches, and a warm frame must reshape nothing.
#[derive(Debug, Default, Clone, Copy)]
pub struct TextLayoutCounters {
    pub layout_cache_hits: u64,
    pub layout_cache_shapes: u64,
    pub layout_cache_capacity_evictions: u64,
    pub layout_cache_peak_entries: usize,
    pub layout_cache_peak_frame_keys: usize,
    pub layout_cache_repeat_shapes_same_frame: u64,
    pub layout_cache_draw_misses_after_measure: u64,
    pub layout_cache_single_line_hits: u64,
    pub layout_cache_single_line_shapes: u64,
    pub layout_cache_paragraph_hits: u64,
    pub layout_cache_paragraph_shapes: u64,
    pub layout_cache_single_line_entries: usize,
    pub layout_cache_single_line_peak_entries: usize,
    pub layout_cache_paragraph_entries: usize,
    pub layout_cache_paragraph_peak_entries: usize,
    pub layout_cache_resident_glyphs: usize,
    pub layout_cache_peak_resident_glyphs: usize,
    pub layout_cache_single_line_resident_glyphs: usize,
    pub layout_cache_single_line_peak_resident_glyphs: usize,
    pub layout_cache_paragraph_resident_glyphs: usize,
    pub layout_cache_paragraph_peak_resident_glyphs: usize,
    pub layout_cache_peak_frame_glyph_instances: usize,
    pub layout_cache_peak_frame_distinct_glyphs: usize,
}

/// State of an asset tag's registry reservation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetTagState<Id> {
    /// The ID has a drawable payload without further registration work.
    Resident(Id),
    /// The ID and tag remain reserved, but it has no drawable payload.
    /// Successful re-registration must restore its payload.
    Suspended(Id),
    /// No reservation is known for the tag.
    Unknown,
}

/// What a registered icon's paths can paint, in its viewBox units.
#[derive(Debug, Clone, Copy)]
pub struct SvgContent {
    /// Every point of the paths that fill or stroke, before stroking.
    pub bounds: Rect,
    pub viewbox_w: f32,
    pub viewbox_h: f32,
    /// `None` when nothing strokes.
    pub stroke: Option<StrokeReach>,
    /// Whether any path fills.
    pub fills: bool,
}

/// How far an icon's strokes reach past their points.
#[derive(Debug, Clone, Copy)]
pub struct StrokeReach {
    /// Half the widest stroke, in viewBox units.
    pub half_width: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetSuspendResult<Id> {
    Suspended(Id),
    AlreadySuspended(Id),
    Unknown,
}

/// Whether a frame starts by clearing its target to its [`FrameBackground`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameClear {
    /// Start from the background alone.
    Clear,
    /// Leave the target's existing pixels alone.
    ///
    /// For a damage-tracked frame: everything outside the repainted regions is
    /// still correct from an earlier frame, and clearing would destroy exactly
    /// the pixels the damage tracking exists to preserve.
    Keep,
}

/// The surface a frame paints on, whether the frame clears its target or keeps it.
///
/// The renderer holds it for the whole frame:
/// a static layer is captured against it, and a miss clears back to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameBackground {
    /// Widget surfaces.
    OpaqueBlack,
    /// Composited overlays, whose transparent pixels show what lies beneath.
    TransparentBlack,
}

/// Rendering backend trait.
///
/// Implemented by [`crate::gpu::FemtoVgRenderer`] for GPU-accelerated rendering.
/// The trait is object-safe so `process_tree` can accept `&mut dyn Renderer`.
///
/// A backend implements the sub-traits, one per area of the backend,
/// and gets `Renderer` from the blanket impl below.
pub trait Renderer:
    RenderFrame + RenderShapes + RenderText + RenderAssets + RenderOffscreen
{
}

impl<T> Renderer for T where
    T: RenderFrame + RenderShapes + RenderText + RenderAssets + RenderOffscreen
{
}

/// Frame lifecycle and canvas state: transforms, scissors, brightness.
pub trait RenderFrame {
    // -- Transform stack --

    fn save(&mut self);

    fn restore(&mut self);

    fn translate(&mut self, x: f32, y: f32);

    fn rotate(&mut self, angle_radians: f32);

    // -- Scissor clipping --

    fn push_scissor(&mut self, x: f32, y: f32, w: f32, h: f32);

    fn pop_scissor(&mut self);

    // -- Brightness --

    /// The factor every colour drawn from here on is scaled by,
    /// as [`Color::brightness`] scales one: RGB only, alpha kept.
    /// `1.0` draws colours as given, and each frame starts there.
    fn brightness(&self) -> f32;

    /// `brightness` lies in `0.0..=1.0`: it only dims.
    /// No default: an implementor that ignored it would draw dimmed content lit.
    fn set_brightness(&mut self, brightness: f32);

    // -- Frame lifecycle --

    /// Begin a frame with DPI scaling, cleared to [`FrameBackground::OpaqueBlack`].
    ///
    /// `dpi_scale` > 1.0 renders at higher internal resolution for sharper text.
    /// The coordinate system stays at `width × height` logical pixels.
    fn begin_frame(&mut self, width: u32, height: u32, dpi_scale: f32);

    /// Begin a frame on `background`, clearing the target to it or keeping what it holds.
    ///
    /// No default, as [`Self::clear_frame`] has none:
    /// a renderer that dropped the background could not know what to clear to.
    fn begin_frame_with_clear(
        &mut self,
        width: u32,
        height: u32,
        dpi_scale: f32,
        background: FrameBackground,
        clear: FrameClear,
    );

    /// Replace every pixel of the current target with the frame's background.
    ///
    /// A replacement, not a fill: painting transparent black over a target
    /// changes nothing, so a fill cannot reset an overlay's frame.
    /// No default: an implementor that ignored it would leave the previous
    /// frame showing wherever the repaint draws nothing.
    fn clear_frame(&mut self);

    fn flush(&mut self);

    fn width(&self) -> f32;

    fn height(&self) -> f32;

    /// Submit everything recorded so far and block until the GPU has finished
    /// it, returning how long that took in microseconds.
    ///
    /// Diagnostic only, for attributing a frame's GPU cost to individual passes;
    /// `0` for renderers with no GPU behind them. This defeats the pipelining
    /// between CPU recording and GPU execution, so it belongs behind
    /// [`crate::tree::gpu_pass_timing_enabled`] rather than on a normal path.
    fn flush_and_fence_us(&mut self) -> u32 {
        0
    }
}

/// Filled and stroked geometry.
pub trait RenderShapes {
    // -- Shapes --

    fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color);

    fn fill_rounded_rect(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Color);

    fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, color: Color);

    /// Fill a rectangle with a [`Fill`] paint (solid or gradient).
    fn fill_rect_paint(&mut self, x: f32, y: f32, w: f32, h: f32, fill: &Fill);

    /// Fill a circle with a [`Fill`] paint (solid or gradient).
    fn fill_circle_paint(&mut self, cx: f32, cy: f32, r: f32, fill: &Fill);

    /// Stroke a circular arc with an along-arc paint and optional segmentation.
    ///
    /// Angles are radians, `0` at 12 o'clock, increasing clockwise. The gradient
    /// is parameterised over the full `[start_angle, end_angle]` sweep, so it
    /// flows continuously across segment gaps.
    #[expect(clippy::too_many_arguments, reason = "arc geometry is irreducible")]
    fn stroke_arc(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        start_angle: f32,
        end_angle: f32,
        width: f32,
        fill: &ArcFill,
        segments: &ArcSegments,
        cap: ArcCap,
    );

    fn stroke_rect(&mut self, x: f32, y: f32, w: f32, h: f32, border_width: f32, color: Color);

    /// Stroke a rounded rectangle outline.
    #[expect(
        clippy::too_many_arguments,
        reason = "rect + radius + stroke geometry is irreducible"
    )]
    fn stroke_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        border_width: f32,
        color: Color,
    );

    fn draw_line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, color: Color);

    // -- Paths --

    /// Stroke a path through the given points.
    /// If `smooth` is true, use Catmull-Rom spline interpolation.
    /// If `closed` is true, join last point to first.
    fn stroke_path(
        &mut self,
        points: &[(f32, f32)],
        stroke_width: f32,
        color: Color,
        closed: bool,
        smooth: bool,
    );

    /// Fill a closed polygon through `points` with a [`Fill`] paint.
    /// If `smooth` is true, use Catmull-Rom spline interpolation.
    fn fill_path_paint(&mut self, points: &[(f32, f32)], fill: &Fill, smooth: bool);
}

/// Text drawing and measuring, and the text caches' statistics.
pub trait RenderText {
    // -- Simple text --

    fn draw_text(&mut self, text: &str, x: f32, y: f32, size: f32, color: Color);

    fn measure_text(&mut self, text: &str, size: f32) -> f32;

    // -- Rich text paragraphs --

    /// Measure a paragraph laid out as `style.text_overflow` asks:
    /// wrapped at `max_width`, or one line per hard break, ellipsized to it.
    fn measure_paragraph(
        &mut self,
        style: &TextStyle,
        spans: &[Span],
        max_width: Option<f32>,
    ) -> (f32, f32);

    fn draw_paragraph(&mut self, style: &TextStyle, spans: &[Span], x: f32, y: f32, max_width: f32);

    /// [`Self::draw_paragraph`], scissored to `x..x + max_width`
    /// horizontally and `clip_top..clip_bottom` vertically.
    #[expect(clippy::too_many_arguments)]
    fn draw_paragraph_clipped(
        &mut self,
        style: &TextStyle,
        spans: &[Span],
        x: f32,
        y: f32,
        max_width: f32,
        clip_top: f32,
        clip_bottom: f32,
    );

    // -- Canvas text --

    /// Draw styled text on a canvas at an explicit position.
    ///
    /// Alignment is handled by the caller via `TextStyle.align`:
    /// Left = text starts at x, Center = centered on x, Right = text ends at x.
    fn draw_canvas_text(&mut self, text: &str, x: f32, y: f32, style: &TextStyle);

    /// Draw `text` scaled to fit the `(box_width, box_height)` rectangle whose
    /// top-left is `(x, y)`. The font size is searched per `mode` within
    /// `[min_size, max_size]` (0 = use defaults: floor 12 / bounded by box).
    #[expect(clippy::too_many_arguments)]
    fn draw_autofit_text(
        &mut self,
        x: f32,
        y: f32,
        box_width: f32,
        box_height: f32,
        text: &str,
        style: &TextStyle,
        mode: AutoFit,
        min_size: u16,
        max_size: u16,
    );

    /// Draw styled text with glyph centers placed on a circular arc.
    #[expect(clippy::too_many_arguments)]
    fn draw_curved_text(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        angle: f32,
        anchor: ArcAnchor,
        facing: ArcTextFacing,
        text: &str,
        style: &TextStyle,
    );

    // -- Text profiling --
    //
    // Defaulted, not required: the trait has implementors with no glyph cache
    // at all, for which zero is the honest answer.

    /// Nominal bytes held by the application-owned glyph atlas pages.
    fn text_atlas_resident_bytes(&self) -> u64 {
        0
    }

    /// Lifetime glyph cache tallies: hits, misses, evictions,
    /// and the pressure paths the memory bound is argued from.
    fn glyph_cache_counters(&self) -> GlyphCacheCounters {
        GlyphCacheCounters::default()
    }

    /// Bytes the glyph cache's metadata occupies at its allocated capacity —
    /// the ceiling the spec bounds, not the live footprint.
    fn glyph_cache_metadata_capacity_bytes(&self) -> u64 {
        0
    }

    /// Lifetime paragraph layout cache tallies.
    fn text_layout_counters(&self) -> TextLayoutCounters {
        TextLayoutCounters::default()
    }

    /// Paragraph-shaping misses this frame, and cache occupancy. Diagnostic
    /// only — `(0, 0)` when a renderer keeps no such cache.
    fn paragraph_cache_stats(&self) -> (u32, usize) {
        (0, 0)
    }
}

/// SVG, bitmap and mesh registration, drawing and eviction.
pub trait RenderAssets {
    // -- Icons --

    /// Register icon data under a stable `tag`.
    /// A resident tag returns its ID; a suspended tag restores that reservation.
    fn register_svg(&mut self, tag: &str, data: &[u8]) -> Option<SvgId>;

    fn reserve_svg(&mut self, _tag: &str) -> Option<SvgId> {
        None
    }

    fn suspend_svg(&mut self, _tag: &str) -> AssetSuspendResult<SvgId> {
        AssetSuspendResult::Unknown
    }

    /// Return the SVG reservation state for `tag`.
    ///
    /// The default does not inspect backend state and returns [`AssetTagState::Unknown`].
    fn svg_tag_state(&self, _tag: &str) -> AssetTagState<SvgId> {
        AssetTagState::Unknown
    }

    /// What a resident icon's paths can paint.
    ///
    /// `None` when unknown, which bounds the draw by its whole box.
    fn svg_content(&self, _icon_id: SvgId) -> Option<SvgContent> {
        None
    }

    /// Draw a registered SVG at the given position and size.
    ///
    /// `fills` carries optional per-path colour overrides keyed
    /// by the path's `id` attribute (see `Draw::svg(...).fill(id, color)`).
    /// Pass an empty slice when no per-path recolouring is needed;
    /// the renderer falls back to the whole-icon `color` tint or the SVG's own colours.
    #[expect(clippy::too_many_arguments)]
    fn draw_svg(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: Color,
        icon_id: SvgId,
        anti_alias: bool,
        fills: &[(String, Color)],
    );

    // -- Bitmaps --

    /// Register bitmap data under a stable `tag`.
    /// A resident tag returns its ID; a suspended tag restores that reservation.
    fn register_bitmap(&mut self, tag: &str, data: &[u8]) -> Option<BitmapId>;

    /// Register bitmap with nearest-neighbor filtering (no bilinear interpolation).
    /// Use for pixel-art assets (9-patch skins) where bilinear filtering would
    /// cause color bleeding across sub-rect boundaries. Resident and suspended
    /// tags follow [`Self::register_bitmap`]'s reservation semantics.
    fn register_bitmap_nearest(&mut self, tag: &str, data: &[u8]) -> Option<BitmapId>;

    fn reserve_bitmap(&mut self, _tag: &str) -> Option<BitmapId> {
        None
    }

    fn reserve_bitmap_nearest(&mut self, _tag: &str) -> Option<BitmapId> {
        None
    }

    fn suspend_bitmap(&mut self, _tag: &str) -> AssetSuspendResult<BitmapId> {
        AssetSuspendResult::Unknown
    }

    /// Upload a pre-decoded RGBA buffer, replacing a tag's resident payload in place.
    fn register_bitmap_rgba(
        &mut self,
        tag: &str,
        rgba: &[u8],
        width: u32,
        height: u32,
    ) -> Option<BitmapId>;

    fn register_bitmap_rgba_nearest(
        &mut self,
        tag: &str,
        rgba: &[u8],
        width: u32,
        height: u32,
    ) -> Option<BitmapId>;

    /// Return the bitmap reservation state for `tag`.
    ///
    /// The default does not inspect backend state and returns [`AssetTagState::Unknown`].
    fn bitmap_tag_state(&self, _tag: &str) -> AssetTagState<BitmapId> {
        AssetTagState::Unknown
    }

    /// Draw a registered bitmap at the given position and size.
    fn draw_bitmap(&mut self, x: f32, y: f32, w: f32, h: f32, bitmap_id: BitmapId);

    /// Draw a 9-patch bitmap: slice into 9 quads using insets and stretch appropriately.
    ///
    /// Corners stay fixed, edges stretch in one axis, center stretches both.
    /// Insets define the distance from each edge to the stretchable region boundary.
    #[expect(clippy::too_many_arguments)]
    fn draw_nine_patch(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        bitmap_id: BitmapId,
        left: u16,
        top: u16,
        right: u16,
        bottom: u16,
    );

    // -- Meshes --

    /// Register mesh data under a stable `tag`.
    /// A resident tag returns its ID; a suspended tag restores that reservation.
    fn register_mesh(&mut self, tag: &str, data: &[u8]) -> Option<MeshId>;

    fn reserve_mesh(&mut self, _tag: &str) -> Option<MeshId> {
        None
    }

    fn suspend_mesh(&mut self, _tag: &str) -> AssetSuspendResult<MeshId> {
        AssetSuspendResult::Unknown
    }

    /// Return the mesh reservation state for `tag`.
    ///
    /// The default does not inspect backend state and returns [`AssetTagState::Unknown`].
    fn mesh_tag_state(&self, _tag: &str) -> AssetTagState<MeshId> {
        AssetTagState::Unknown
    }

    /// Draw a 3D mesh with quaternion-based orientation and optional directional light.
    ///
    /// `slot_index` selects which atlas slot to render into (0..8 for 3×3 grid).
    /// `args` bundles transform, lighting and highlight parameters; see
    /// `MeshDrawArgs` for sentinel conventions (`MeshLighting.pitch == NaN`
    /// disables lighting, `MeshHighlight.u_min == NaN` disables highlight).
    #[expect(clippy::too_many_arguments)]
    fn draw_mesh(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        slot_index: u8,
        mesh_id: MeshId,
        args: MeshDrawArgs,
    );

    // -- Sphere --

    /// Draw an equirectangular texture mapped onto a 3D sphere with optional light shading.
    ///
    /// When `light_lat` is `f32::NAN`, shading is disabled (full brightness).
    /// When `atmosphere` is true, adds limb darkening and bluish edge glow.
    #[expect(clippy::too_many_arguments)]
    fn draw_sphere(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        bitmap_id: BitmapId,
        center_lat: f32,
        center_lon: f32,
        zoom: f32,
        light_lat: f32,
        light_lon: f32,
        atmosphere: bool,
    );

    // -- Eviction --

    /// Drop every icon, bitmap, and mesh registered under a tag that starts
    /// with `prefix`, releasing the associated GPU resources.
    /// Returns the total count of evicted entries across all three registries.
    fn evict_prefix(&mut self, prefix: &str) -> usize;

    fn evict_prefix_requires_gpu_access(&self, _prefix: &str) -> bool {
        true
    }

    /// Total resident texture bytes across registered bitmaps.
    fn bitmap_resident_bytes(&self) -> u64;

    /// Logical bytes held by resident SVG path commands across the renderer.
    fn svg_resident_path_bytes(&self) -> u64 {
        0
    }

    /// Nominal bytes held by resident mesh buffers and textures.
    fn mesh_resident_bytes(&self) -> u64 {
        0
    }
}

/// Drawing through offscreen targets: the static-layer cache and drop shadows.
pub trait RenderOffscreen {
    // -- Drop shadow --

    /// Backend hook for `Draw::Shadow`. `(cx, cy)` is the canvas origin;
    /// `(fbo_w, fbo_h)` an offscreen size holding the inner content;
    /// `inner` rasterises the wrapped draw at FBO-local coordinates.
    ///
    /// Backends without offscreen targets may stub this to just run `inner`.
    #[expect(clippy::too_many_arguments)]
    fn drop_shadow(
        &mut self,
        cx: f32,
        cy: f32,
        fbo_w: u32,
        fbo_h: u32,
        dx: f32,
        dy: f32,
        blur: f32,
        color: Color,
        inner: &mut dyn FnMut(&mut dyn Renderer),
    );

    // -- Static-layer cache --
    //
    // Lets an animation-only frame reuse the rasterised output of the static
    // half of the tree instead of re-emitting it. Default impls make the whole
    // feature inert, so a renderer that cannot render to a texture keeps
    // drawing every frame in full.

    /// Begin capturing draws into `owner`'s cached static layer, `width` x
    /// `height` logical pixels at the renderer's current device-pixel ratio,
    /// over the frame's background.
    /// Returns `false` if no layer is available, and the caller must then fall back to a full frame.
    ///
    /// The layer stops counting as captured until [`Self::end_static_layer`]
    /// completes, so a capture abandoned halfway is never blitted.
    fn begin_static_layer(&mut self, _owner: &LayerOwner, _width: u32, _height: u32) -> bool {
        false
    }

    /// Begin repainting `rect` of `owner`'s captured layer, in logical pixels,
    /// cleared to the frame's background and the rest of the layer kept.
    /// End it with [`Self::end_static_layer`], as a capture.
    ///
    /// Returns `false` when the layer is missing, stale, or another size,
    /// and the caller must capture it whole instead.
    fn begin_static_layer_patch(
        &mut self,
        _owner: &LayerOwner,
        _width: u32,
        _height: u32,
        _rect: Rect,
    ) -> bool {
        false
    }

    /// Stop capturing `owner`'s layer and restore the previous render target.
    fn end_static_layer(&mut self, _owner: &LayerOwner) {}

    /// Whether `owner` holds a layer captured over a background other than the frame's.
    /// Such a layer is recaptured rather than blitted:
    /// the surface changed, not the layer's usefulness.
    fn static_layer_stale(&self, _owner: &LayerOwner) -> bool {
        false
    }

    /// Composite `owner`'s cached layer into the current target. Returns `false`
    /// when no valid layer exists — the caller must then render a full frame.
    ///
    /// A layer captured over [`FrameBackground::TransparentBlack`] is only ever copied:
    /// blending it would let whatever the target held show through its transparent pixels.
    /// When the copy is unavailable, or the layer is [stale](Self::static_layer_stale),
    /// this returns `false`.
    fn blit_static_layer(&mut self, _owner: &LayerOwner) -> bool {
        false
    }

    /// Composite only `rects` of `owner`'s cached layer, in logical pixels.
    ///
    /// The rest of the target keeps whatever it already held, which is only
    /// sound when the caller knows those pixels are still current. Returns
    /// `false` if the layer is unusable, as [`RenderOffscreen::blit_static_layer`]
    /// does.
    fn blit_static_layer_rects(&mut self, owner: &LayerOwner, _rects: &[Rect]) -> bool {
        self.blit_static_layer(owner)
    }

    /// Drop `owner`'s cached layer and free its storage.
    /// Must be called whenever the caller stops using the layer
    /// without capturing over it, so a stale layer never outlives its tree.
    fn invalidate_static_layer(&mut self, _owner: &LayerOwner) {}
}

/// Who a static layer belongs to, in a renderer every widget slot and system overlay shares.
///
/// Each owner has one layer, so two equally-sized trees never capture over each other.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LayerOwner {
    /// A widget instance, by its asset namespace,
    /// so [`RenderAssets::evict_prefix`] of exactly that namespace reclaims the layer on teardown.
    Widget(String),
    /// A system overlay's tree.
    Overlay(OverlayId),
}

impl LayerOwner {
    /// Whether this is the layer of the widget whose asset namespace is `namespace`.
    #[must_use]
    pub fn is_widget(&self, namespace: &str) -> bool {
        matches!(self, Self::Widget(owner) if owner == namespace)
    }
}

/// A system overlay tree, among the layers one process's renderers hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OverlayId(u64);

impl OverlayId {
    /// An id no other overlay tree in this process has.
    #[must_use]
    pub fn next() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        Self(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

/// Restores suspended renderer assets at the point where a draw first needs them.
pub trait RendererAssetResolver {
    /// Prepare an SVG reservation for drawing. Return `false` to skip the draw.
    fn resolve_svg(&mut self, renderer: &mut dyn Renderer, id: SvgId) -> bool;
    /// Prepare a bitmap reservation for drawing. Return `false` to skip the draw.
    fn resolve_bitmap(&mut self, renderer: &mut dyn Renderer, id: BitmapId) -> bool;
    /// Prepare a mesh reservation for drawing. Return `false` to skip the draw.
    fn resolve_mesh(&mut self, renderer: &mut dyn Renderer, id: MeshId) -> bool;
}

#[cfg(test)]
mod tests;
