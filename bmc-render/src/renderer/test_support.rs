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

//! A [`Renderer`] double that shapes text exactly as the GPU renderer does.
//!
//! Its [`RenderText::measure_text`] and [`RenderText::measure_paragraph`] run the layout
//! [`crate::gpu::FemtoVgRenderer`] runs, rather than returning a canned width:
//! a canned width keeps every geometry assertion passing across a shaper swap,
//! which is what these tests exist to catch. Draws are recorded or discarded;
//! no GL context is involved.
//!
//! Asset tags go through the GPU registries' own reservation table,
//! so a host that resolves a reservation before drawing gets back the id it reserved.
//! No payload is decoded, validated or kept.

use std::convert::Infallible;
use std::hash::Hash;

use bmc_ui::colors::Color;
use bmc_ui::{
    ArcAnchor, ArcCap, ArcFill, ArcSegments, ArcTextFacing, AutoFit, BitmapId, Fill, MeshId,
    SVG_RESERVED_MIN, Span, SvgId, TextStyle,
};
use bmc_wasm_protocol::ReusableId;
use femtovg::ImageFlags;

use crate::gpu::bitmap::{BITMAP_ID_EXCLUSIVE_CAP, reserve_sampled};
use crate::gpu::mesh::{MESH_ID_EXCLUSIVE_CAP, MeshDrawArgs};
use crate::gpu::renderer::{Fonts, build_font_system, sans_line_style};
use crate::gpu::text::ParagraphLayoutCache;
use crate::renderer::LayerOwner;
use crate::renderer::prelude::*;
use crate::renderer::reservations::TagReservations;
use crate::renderer::{AssetSuspendResult, AssetTagState, FrameBackground, FrameClear};

/// One recorded line of text: a [`RenderText::draw_text`]
/// or [`RenderText::draw_canvas_text`] call.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnText {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub size: f32,
}

/// One recorded paragraph draw, its span texts joined.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnParagraph {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub max_width: f32,
    /// `(clip_top, clip_bottom)` of a [`RenderText::draw_paragraph_clipped`] call.
    pub clip: Option<(f32, f32)>,
}

/// One recorded [`RenderShapes::fill_rect`], [`RenderShapes::fill_rounded_rect`]
/// or [`RenderShapes::stroke_rect`] call.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawnRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub color: Color,
}

/// One recorded [`RenderShapes::fill_circle`] or [`RenderShapes::fill_circle_paint`] call.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawnCircle {
    pub cx: f32,
    pub cy: f32,
    pub r: f32,
}

/// One recorded [`RenderShapes::stroke_arc`] call.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawnArc {
    pub cx: f32,
    pub cy: f32,
    pub radius: f32,
    pub width: f32,
    pub fill: ArcFill,
}

/// Stands in for a successful load: the tag turns resident without a payload.
fn register<Id, M>(reservations: &mut TagReservations<Id, (), M>, tag: &str, meta: M) -> Option<Id>
where
    Id: ReusableId + Eq + Hash,
    M: Copy,
{
    reservations
        .register_with(tag, meta, |_| Ok::<(), Infallible>(()))
        .ok()
}

/// Records draw calls while measuring text through the production shaper.
pub struct ShapingRecorder {
    pub texts: Vec<DrawnText>,
    pub paragraphs: Vec<DrawnParagraph>,
    pub rects: Vec<DrawnRect>,
    pub rounded_rects: Vec<DrawnRect>,
    pub strokes: Vec<DrawnRect>,
    pub circles: Vec<DrawnCircle>,
    pub arcs: Vec<DrawnArc>,
    pub path_fills: Vec<Fill>,
    /// How many times a frame was cleared after it began.
    pub clears: usize,
    font_system: cosmic_text::FontSystem,
    layouts: ParagraphLayoutCache,
    svgs: TagReservations<SvgId, ()>,
    bitmaps: TagReservations<BitmapId, (), ImageFlags>,
    meshes: TagReservations<MeshId, ()>,
    width: f32,
    height: f32,
    /// The static layers captured so far and the background each was captured over,
    /// once [`Self::with_static_layers`] lets the recorder capture any.
    static_layers: Option<Vec<(LayerOwner, FrameBackground)>>,
    /// What the last frame cleared to, which a layer captured over another is stale against.
    background: FrameBackground,
}

impl ShapingRecorder {
    /// A recorder that captures static layers and blits back the ones it holds,
    /// as a renderer with offscreen targets does.
    #[must_use]
    pub fn with_static_layers(mut self) -> Self {
        self.static_layers = Some(Vec::new());
        self
    }

    #[must_use]
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            texts: Vec::new(),
            paragraphs: Vec::new(),
            rects: Vec::new(),
            rounded_rects: Vec::new(),
            strokes: Vec::new(),
            circles: Vec::new(),
            arcs: Vec::new(),
            path_fills: Vec::new(),
            clears: 0,
            font_system: build_font_system(Fonts::shared()),
            layouts: ParagraphLayoutCache::new(),
            svgs: TagReservations::new(SVG_RESERVED_MIN),
            bitmaps: TagReservations::new(BITMAP_ID_EXCLUSIVE_CAP),
            meshes: TagReservations::new(MESH_ID_EXCLUSIVE_CAP),
            width,
            height,
            static_layers: None,
            background: FrameBackground::OpaqueBlack,
        }
    }

    /// Owners of the static layers the recorder holds.
    #[must_use]
    pub fn static_layer_owners(&self) -> Vec<LayerOwner> {
        self.static_layers
            .iter()
            .flatten()
            .map(|(owner, _)| owner.clone())
            .collect()
    }

    /// The single recorded line of text, for tests that expect exactly one.
    ///
    /// # Panics
    ///
    /// Panics unless exactly one [`DrawnText`] was recorded.
    #[must_use]
    pub fn only_text(&self) -> &DrawnText {
        assert_eq!(
            self.texts.len(),
            1,
            "expected exactly one text draw, got {:?}",
            self.texts
        );
        &self.texts[0]
    }

    /// The text of every recorded line and paragraph.
    #[must_use]
    pub fn drawn_texts(&self) -> Vec<&str> {
        self.texts
            .iter()
            .map(|text| text.text.as_str())
            .chain(self.paragraphs.iter().map(|p| p.text.as_str()))
            .collect()
    }
}

impl std::fmt::Debug for ShapingRecorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShapingRecorder")
            .field("texts", &self.texts)
            .field("paragraphs", &self.paragraphs)
            .field("rects", &self.rects)
            .field("rounded_rects", &self.rounded_rects)
            .finish_non_exhaustive()
    }
}

impl Default for ShapingRecorder {
    fn default() -> Self {
        Self::new(0.0, 0.0)
    }
}

impl RenderFrame for ShapingRecorder {
    fn save(&mut self) {}

    fn restore(&mut self) {}

    fn translate(&mut self, _x: f32, _y: f32) {}

    fn rotate(&mut self, _angle_radians: f32) {}

    fn push_scissor(&mut self, _x: f32, _y: f32, _w: f32, _h: f32) {}

    fn pop_scissor(&mut self) {}

    fn brightness(&self) -> f32 {
        1.0
    }

    fn set_brightness(&mut self, _brightness: f32) {}

    fn begin_frame(&mut self, _width: u32, _height: u32, _dpi_scale: f32) {}

    fn begin_frame_with_clear(
        &mut self,
        _width: u32,
        _height: u32,
        _dpi_scale: f32,
        background: FrameBackground,
        _clear: FrameClear,
    ) {
        self.background = background;
    }

    fn clear_frame(&mut self) {
        self.clears += 1;
    }

    fn flush(&mut self) {}

    fn width(&self) -> f32 {
        self.width
    }

    fn height(&self) -> f32 {
        self.height
    }
}

impl RenderShapes for ShapingRecorder {
    fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color) {
        self.rects.push(DrawnRect { x, y, w, h, color });
    }

    fn fill_rounded_rect(&mut self, x: f32, y: f32, w: f32, h: f32, _radius: f32, color: Color) {
        self.rounded_rects.push(DrawnRect { x, y, w, h, color });
    }

    fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, _color: Color) {
        self.circles.push(DrawnCircle { cx, cy, r });
    }

    fn fill_rect_paint(&mut self, _x: f32, _y: f32, _w: f32, _h: f32, _fill: &Fill) {}

    fn fill_circle_paint(&mut self, cx: f32, cy: f32, r: f32, _fill: &Fill) {
        self.circles.push(DrawnCircle { cx, cy, r });
    }

    fn stroke_arc(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        _start_angle: f32,
        _end_angle: f32,
        width: f32,
        fill: &ArcFill,
        _segments: &ArcSegments,
        _cap: ArcCap,
    ) {
        self.arcs.push(DrawnArc {
            cx,
            cy,
            radius,
            width,
            fill: *fill,
        });
    }

    fn stroke_rect(&mut self, x: f32, y: f32, w: f32, h: f32, _border_width: f32, color: Color) {
        self.strokes.push(DrawnRect { x, y, w, h, color });
    }

    fn stroke_rounded_rect(
        &mut self,
        _x: f32,
        _y: f32,
        _w: f32,
        _h: f32,
        _radius: f32,
        _border_width: f32,
        _color: Color,
    ) {
    }

    fn draw_line(&mut self, _x1: f32, _y1: f32, _x2: f32, _y2: f32, _width: f32, _color: Color) {}

    fn stroke_path(
        &mut self,
        _points: &[(f32, f32)],
        _stroke_width: f32,
        _color: Color,
        _closed: bool,
        _smooth: bool,
    ) {
    }

    fn fill_path_paint(&mut self, _points: &[(f32, f32)], fill: &Fill, _smooth: bool) {
        self.path_fills.push(*fill);
    }
}

impl RenderText for ShapingRecorder {
    fn measure_text(&mut self, text: &str, size: f32) -> f32 {
        self.layouts
            .layout_single_line(&mut self.font_system, sans_line_style(size), text)
            .width
    }

    fn draw_text(&mut self, text: &str, x: f32, y: f32, size: f32, _color: Color) {
        self.texts.push(DrawnText {
            text: text.to_owned(),
            x,
            y,
            size,
        });
    }

    fn measure_paragraph(
        &mut self,
        style: &TextStyle,
        spans: &[Span],
        max_width: Option<f32>,
    ) -> (f32, f32) {
        self.layouts
            .measure(&mut self.font_system, style, spans, max_width)
    }

    fn draw_paragraph(
        &mut self,
        _style: &TextStyle,
        spans: &[Span],
        x: f32,
        y: f32,
        max_width: f32,
    ) {
        self.paragraphs.push(DrawnParagraph {
            text: spans.iter().map(|span| span.text.as_str()).collect(),
            x,
            y,
            max_width,
            clip: None,
        });
    }

    fn draw_paragraph_clipped(
        &mut self,
        _style: &TextStyle,
        spans: &[Span],
        x: f32,
        y: f32,
        max_width: f32,
        clip_top: f32,
        clip_bottom: f32,
    ) {
        self.paragraphs.push(DrawnParagraph {
            text: spans.iter().map(|span| span.text.as_str()).collect(),
            x,
            y,
            max_width,
            clip: Some((clip_top, clip_bottom)),
        });
    }

    fn draw_canvas_text(&mut self, text: &str, x: f32, y: f32, style: &TextStyle) {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a font size fits an f32 mantissa"
        )]
        self.texts.push(DrawnText {
            text: text.to_owned(),
            x,
            y,
            size: style.size as f32,
        });
    }

    fn draw_curved_text(
        &mut self,
        _cx: f32,
        _cy: f32,
        _radius: f32,
        _angle: f32,
        _anchor: ArcAnchor,
        _facing: ArcTextFacing,
        _text: &str,
        _style: &TextStyle,
    ) {
    }

    fn draw_autofit_text(
        &mut self,
        _x: f32,
        _y: f32,
        _box_width: f32,
        _box_height: f32,
        _text: &str,
        _style: &TextStyle,
        _mode: AutoFit,
        _min_size: u16,
        _max_size: u16,
    ) {
    }
}

impl RenderAssets for ShapingRecorder {
    fn register_svg(&mut self, tag: &str, _data: &[u8]) -> Option<SvgId> {
        register(&mut self.svgs, tag, ())
    }

    fn reserve_svg(&mut self, tag: &str) -> Option<SvgId> {
        self.svgs.reserve(tag, ())
    }

    fn suspend_svg(&mut self, tag: &str) -> AssetSuspendResult<SvgId> {
        self.svgs.suspend(tag).result()
    }

    fn svg_tag_state(&self, tag: &str) -> AssetTagState<SvgId> {
        self.svgs.tag_state(tag)
    }

    fn draw_svg(
        &mut self,
        _x: f32,
        _y: f32,
        _w: f32,
        _h: f32,
        _color: Color,
        _icon_id: SvgId,
        _anti_alias: bool,
        _fills: &[(String, Color)],
    ) {
    }

    fn register_bitmap(&mut self, tag: &str, _data: &[u8]) -> Option<BitmapId> {
        register(&mut self.bitmaps, tag, ImageFlags::empty())
    }

    fn register_bitmap_nearest(&mut self, tag: &str, _data: &[u8]) -> Option<BitmapId> {
        register(&mut self.bitmaps, tag, ImageFlags::NEAREST)
    }

    fn reserve_bitmap(&mut self, tag: &str) -> Option<BitmapId> {
        reserve_sampled(&mut self.bitmaps, tag, ImageFlags::empty())
    }

    fn reserve_bitmap_nearest(&mut self, tag: &str) -> Option<BitmapId> {
        reserve_sampled(&mut self.bitmaps, tag, ImageFlags::NEAREST)
    }

    fn suspend_bitmap(&mut self, tag: &str) -> AssetSuspendResult<BitmapId> {
        self.bitmaps.suspend(tag).result()
    }

    fn register_bitmap_rgba(
        &mut self,
        tag: &str,
        _rgba: &[u8],
        _width: u32,
        _height: u32,
    ) -> Option<BitmapId> {
        let (id, _displaced) = self.bitmaps.replace(tag, ImageFlags::empty(), ()).ok()?;
        Some(id)
    }

    fn register_bitmap_rgba_nearest(
        &mut self,
        tag: &str,
        _rgba: &[u8],
        _width: u32,
        _height: u32,
    ) -> Option<BitmapId> {
        let (id, _displaced) = self.bitmaps.replace(tag, ImageFlags::NEAREST, ()).ok()?;
        Some(id)
    }

    fn bitmap_tag_state(&self, tag: &str) -> AssetTagState<BitmapId> {
        self.bitmaps.tag_state(tag)
    }

    fn draw_bitmap(&mut self, _x: f32, _y: f32, _w: f32, _h: f32, _bitmap_id: BitmapId) {}

    fn draw_nine_patch(
        &mut self,
        _x: f32,
        _y: f32,
        _w: f32,
        _h: f32,
        _bitmap_id: BitmapId,
        _left: u16,
        _top: u16,
        _right: u16,
        _bottom: u16,
    ) {
    }

    fn register_mesh(&mut self, tag: &str, _data: &[u8]) -> Option<MeshId> {
        register(&mut self.meshes, tag, ())
    }

    fn reserve_mesh(&mut self, tag: &str) -> Option<MeshId> {
        self.meshes.reserve(tag, ())
    }

    fn suspend_mesh(&mut self, tag: &str) -> AssetSuspendResult<MeshId> {
        self.meshes.suspend(tag).result()
    }

    fn mesh_tag_state(&self, tag: &str) -> AssetTagState<MeshId> {
        self.meshes.tag_state(tag)
    }

    fn draw_mesh(
        &mut self,
        _x: f32,
        _y: f32,
        _w: f32,
        _h: f32,
        _slot_index: u8,
        _mesh_id: MeshId,
        _args: MeshDrawArgs,
    ) {
    }

    fn draw_sphere(
        &mut self,
        _x: f32,
        _y: f32,
        _w: f32,
        _h: f32,
        _bitmap_id: BitmapId,
        _center_lat: f32,
        _center_lon: f32,
        _zoom: f32,
        _light_lat: f32,
        _light_lon: f32,
        _atmosphere: bool,
    ) {
    }

    fn evict_prefix(&mut self, prefix: &str) -> usize {
        self.svgs.evict_prefix(prefix).len()
            + self.bitmaps.evict_prefix(prefix).len()
            + self.meshes.evict_prefix(prefix).len()
    }

    fn bitmap_resident_bytes(&self) -> u64 {
        0
    }
}

impl RenderOffscreen for ShapingRecorder {
    fn drop_shadow(
        &mut self,
        _cx: f32,
        _cy: f32,
        _fbo_w: u32,
        _fbo_h: u32,
        _dx: f32,
        _dy: f32,
        _blur: f32,
        _color: Color,
        inner: &mut dyn FnMut(&mut dyn Renderer),
    ) {
        inner(self);
    }

    fn begin_static_layer(&mut self, key: &LayerOwner, _width: u32, _height: u32) -> bool {
        let background = self.background;
        let Some(layers) = &mut self.static_layers else {
            return false;
        };
        layers.retain(|(captured, _)| captured != key);
        layers.push((key.to_owned(), background));
        true
    }

    fn static_layer_stale(&self, key: &LayerOwner) -> bool {
        self.static_layers
            .iter()
            .flatten()
            .any(|(captured, background)| captured == key && *background != self.background)
    }

    fn blit_static_layer(&mut self, key: &LayerOwner) -> bool {
        self.static_layers
            .iter()
            .flatten()
            .any(|(captured, _)| captured == key)
    }

    fn invalidate_static_layer(&mut self, key: &LayerOwner) {
        if let Some(layers) = &mut self.static_layers {
            layers.retain(|(captured, _)| captured != key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reserved_package_asset_registers_resident_under_its_id() {
        let mut recorder = ShapingRecorder::default();
        let reserved = recorder
            .reserve_svg("w:icon")
            .expect("BUG: the first reservation fits");
        recorder.register_svg("w:icon", b"");

        assert_eq!(
            recorder.svg_tag_state("w:icon"),
            AssetTagState::Resident(reserved)
        );
    }

    #[test]
    fn a_bitmap_reservation_keeps_its_sampling() {
        let mut recorder = ShapingRecorder::default();
        recorder.reserve_bitmap("w:photo");

        assert_eq!(recorder.reserve_bitmap_nearest("w:photo"), None);
    }

    #[test]
    fn evicting_a_prefix_counts_every_asset_kind() {
        let mut recorder = ShapingRecorder::default();
        recorder.register_svg("w1:icon", b"");
        recorder.reserve_bitmap("w1:photo");
        recorder.register_mesh("w1:model", b"");
        recorder.register_mesh("w10:model", b"");

        assert_eq!(recorder.evict_prefix("w1"), 3);
    }

    #[test]
    fn svg_reservations_stop_below_the_host_reserved_range() {
        let mut recorder = ShapingRecorder::default();
        let last = (1..)
            .map_while(|n| recorder.reserve_svg(&format!("w:{n}")))
            .last()
            .expect("BUG: the first reservation fits");

        assert_eq!(last.to_wire(), SVG_RESERVED_MIN - 1);
    }
}
