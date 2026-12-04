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

//! A damage-tracked frame matches a full repaint, pixel for pixel, every frame.
//!
//! One runtime repaints every frame into a cleared target. The other paints
//! the way the wasm host does: it keeps the target whenever the runtime says it
//! may, and alternates two colour attachments on one framebuffer, so a kept
//! target holds the frame before last, as the export buffers do.

#![cfg(target_os = "linux")]

use std::f32::consts::PI;

use bmc_render::gpu::FemtoVgRenderer;
use bmc_render::interaction::TouchEvent;
use bmc_render::renderer::FrameBackground;
use bmc_render::renderer::prelude::*;
use bmc_render::test_harness::RotatingTarget;
use bmc_render::tree::StaticLayer;
use bmc_ui::{
    AnimProperty, ArcCap, ArcSegments, Color, Draw, Easing, ICON_INFO, LoopMode, Node, PropsData,
    SwitcherTab, TextStyle, canvas, col, encode, row, scroll, switcher_with_ids, text,
};
use bmc_wasm_runtime::{RenderStatus, RuntimeConfig, TargetContents, WasmWidgetRuntime};

#[path = "common/asset_fixtures.rs"]
#[expect(
    dead_code,
    reason = "shared fixtures; this test needs only two of them"
)]
mod asset_fixtures;
mod common;
use asset_fixtures::{renderer_ptr, wat_string_literal};
use common::headless_egl;

// `u16` so every use converts losslessly, to `u32`, `f32` or `usize`.
const W: u16 = 320;
const H: u16 = 240;
const CENTRE: (f32, f32) = (160.0, 120.0);
const FRAME_MS: u32 = 16;
/// How long every transition and animation below runs.
const ANIMATION_MS: u32 = 500;
/// Past every animation below. The frames after they settle have nothing to damage,
/// so they are compared on the full-repaint path.
const REPLAYED_FRAMES: usize = 50;

const BACKGROUND: Color = Color::from_rgb(40, 60, 80);
const HAND: Color = Color::from_rgb(240, 240, 240);
const GAUGE: Color = Color::from_rgb(250, 160, 30);

/// When a guest built from [`frames_wat`] asks the host for its next frame.
#[derive(Clone, Copy)]
enum Requests {
    /// After the first render only, so the frames past the second replay the cached tree
    /// while anything animates.
    AfterFirst,
    /// On every render, so every frame runs the guest and submits a tree.
    EveryRender,
}

/// Where a guest built from [`frames_wat`] runs out of fuel in a render.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Spin {
    Never = 0,
    BeforeSubmitting = 1,
    AfterSubmitting = 2,
}

/// Where a guest built from [`frames_wat`] fills [`FILL`] straight onto the target,
/// outside its tree.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fill {
    Never = 0,
    BeforeSubmitting = 1,
    AfterSubmitting = 2,
}

/// The rect and colour a [`Fill`] paints.
/// Below the rows, where no patch of them reaches.
const FILL: (i32, i32, u32, u32, u32) = (40, 180, 80, 40, 0xFF20_C040);

/// One render of a guest built from [`frames_wat`].
#[derive(Clone, Copy)]
struct Render {
    /// The index of the tree it submits; `None` to submit nothing.
    tree: Option<usize>,
    /// The size it submits the tree at.
    size: (u16, u16),
    spin: Spin,
    /// The index of a tree it submits after the first, in the same render.
    second_tree: Option<usize>,
    fill: Fill,
}

impl Render {
    fn submitting(tree: usize) -> Self {
        Self {
            tree: Some(tree),
            size: (W, H),
            spin: Spin::Never,
            second_tree: None,
            fill: Fill::Never,
        }
    }
}

/// The words in each render's entry in the guest's memory.
const ENTRY_WORDS: usize = 8;

/// The guest's memory: an entry of [`ENTRY_WORDS`] words per render, then the trees.
fn guest_memory(trees: &[Vec<u8>], renders: &[Render]) -> Vec<u8> {
    let word = |value: usize| {
        u32::try_from(value)
            .expect("BUG: fixture trees fit in the guest's memory")
            .to_le_bytes()
    };
    let mut offsets = Vec::with_capacity(trees.len());
    let mut ptr = renders.len() * ENTRY_WORDS * 4;
    for tree in trees {
        offsets.push(ptr);
        ptr += tree.len();
    }
    let table: Vec<u8> = renders
        .iter()
        .flat_map(|render| {
            let located = |tree: Option<usize>| {
                tree.map_or((0, 0), |tree| {
                    assert!(tree < trees.len(), "BUG: the render names a fixture tree");
                    (offsets[tree], trees[tree].len())
                })
            };
            let (ptr, len) = located(render.tree);
            let (second_ptr, second_len) = located(render.second_tree);
            [
                ptr,
                len,
                usize::from(render.size.0),
                usize::from(render.size.1),
                render.spin as usize,
                second_ptr,
                second_len,
                render.fill as usize,
            ]
            .into_iter()
            .flat_map(word)
        })
        .collect();
    table.into_iter().chain(trees.concat()).collect()
}

/// Runs `renders[n]` on the `n`th render and the last one after,
/// each submitting one of `trees`, and asks for frames as `requests` says.
#[expect(
    clippy::too_many_lines,
    reason = "the guest's text format, one instruction per line"
)]
fn frames_wat(trees: &[Vec<u8>], renders: &[Render], requests: Requests) -> String {
    let data = guest_memory(trees, renders);
    let pages = data.len().div_ceil(65_536).max(1);
    let request = match requests {
        Requests::AfterFirst => "global.get $frame\n i32.eqz",
        Requests::EveryRender => "i32.const 1",
    };
    format!(
        r#"
        (module
          (import "env" "host_submit_tree"
            (func $submit_tree (param i32 i32 i32 i32)))
          (import "env" "host_request_frame" (func $request_frame))
          (import "env" "host_fill_rect"
            (func $fill_rect (param i32 i32 i32 i32 i32)))
          (memory (export "memory") {pages})
          (data (i32.const 0) "{data}")
          (global $frame (mut i32) (i32.const 0))
          (func (export "__bmc_sdk_init") (result i64) i64.const {protocol})
          (func $spin_if (param $entry i32) (param $when i32)
            local.get $entry
            i32.load offset=16
            local.get $when
            i32.eq
            if
              loop $spin
                br $spin
              end
            end)
          (func $fill_if (param $entry i32) (param $when i32)
            local.get $entry
            i32.load offset=28
            local.get $when
            i32.eq
            if
              i32.const {fill_x}
              i32.const {fill_y}
              i32.const {fill_w}
              i32.const {fill_h}
              i32.const {fill_color}
              call $fill_rect
            end)
          (func (export "render") (param i32)
            (local $entry i32)
            global.get $frame
            i32.const {last}
            global.get $frame
            i32.const {last}
            i32.lt_u
            select
            i32.const {entry_bytes}
            i32.mul
            local.set $entry
            local.get $entry
            i32.const 1
            call $spin_if
            local.get $entry
            i32.const 1
            call $fill_if
            local.get $entry
            i32.load offset=4
            if
              local.get $entry
              i32.load
              local.get $entry
              i32.load offset=4
              local.get $entry
              i32.load offset=8
              local.get $entry
              i32.load offset=12
              call $submit_tree
            end
            local.get $entry
            i32.load offset=24
            if
              local.get $entry
              i32.load offset=20
              local.get $entry
              i32.load offset=24
              i32.const {W}
              i32.const {H}
              call $submit_tree
            end
            local.get $entry
            i32.const 2
            call $fill_if
            local.get $entry
            i32.const 2
            call $spin_if
            {request}
            if
              call $request_frame
            end
            global.get $frame
            i32.const 1
            i32.add
            global.set $frame))
        "#,
        data = wat_string_literal(&data),
        last = renders.len() - 1,
        entry_bytes = ENTRY_WORDS * 4,
        fill_x = FILL.0,
        fill_y = FILL.1,
        fill_w = FILL.2,
        fill_h = FILL.3,
        fill_color = FILL.4,
        protocol = bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION),
    )
}

struct Painter {
    runtime: WasmWidgetRuntime,
    renderer: FemtoVgRenderer,
    target: RotatingTarget,
}

impl Painter {
    fn new(gl: &headless_egl::HeadlessGl, wasm: &[u8]) -> Self {
        let target = RotatingTarget::new(gl.as_ref(), u32::from(W), u32::from(H));
        let mut proc = gl.proc_address();
        // SAFETY: HeadlessGl keeps the GL context current.
        let renderer = unsafe {
            FemtoVgRenderer::new(&mut proc, u32::from(W), u32::from(H), target.fbo_id(), 0)
        }
        .expect("BUG: renderer must construct");
        let runtime = WasmWidgetRuntime::new(
            wasm,
            u32::from(W),
            u32::from(H),
            bmc_ui::ViewportShape::Rectangular,
            common::test_display(u32::from(W), u32::from(H)),
            chrono::Local::now().fixed_offset(),
            RuntimeConfig::default(),
        )
        .expect("BUG: runtime must construct");
        Self {
            runtime,
            renderer,
            target,
        }
    }

    /// Paint a frame that captures the static layer whole, as no earlier frame left one:
    /// the full paint a damage-tracked or patched frame has to match.
    fn paint_in_full(&mut self) -> RenderStatus {
        self.runtime
            .release_static_layer(renderer_ptr(&mut self.renderer));
        self.paint(TargetContents::Cleared)
    }

    fn paint(&mut self, contents: TargetContents) -> RenderStatus {
        contents.begin_frame(
            &mut self.renderer,
            (u32::from(W), u32::from(H)),
            FrameBackground::OpaqueBlack,
        );
        let status = self
            .runtime
            .with_renderer(renderer_ptr(&mut self.renderer), |runtime| {
                runtime.render(FRAME_MS, contents)
            })
            .expect("BUG: render must not trap");
        self.renderer.flush();
        status
    }
}

/// Require `tracked`'s target to hold what `reference`'s does after `frame`.
fn assert_same_pixels(
    gl: &headless_egl::HeadlessGl,
    reference: &Painter,
    tracked: &Painter,
    frame: usize,
    contents: TargetContents,
) {
    let expected = reference.target.read(gl.as_ref());
    let actual = tracked.target.read(gl.as_ref());
    let width = usize::from(W);
    let differing: Vec<(usize, usize, &[u8; 4], &[u8; 4])> = expected
        .chunks_exact(width)
        .zip(actual.chunks_exact(width))
        .enumerate()
        .flat_map(|(y, (want, got))| {
            want.iter()
                .zip(got)
                .enumerate()
                .filter(|(_, (want, got))| want != got)
                .map(move |(x, (want, got))| (x, y, want, got))
        })
        .collect();
    if let Some(&(x, y, want, got)) = differing.first() {
        panic!(
            "frame {frame} ({contents:?}, buffer {}) differs from a full repaint \
             in {} px, first at ({x}, {y}): expected {want:?}, got {got:?}",
            frame % 2,
            differing.len(),
        );
    }
}

/// Paint `trees` both ways and require identical pixels after every frame.
fn assert_damage_tracking_matches_full_repaints(trees: &[Vec<u8>; 2]) {
    let Some(gl) = headless_egl::try_init(u32::from(W), u32::from(H)) else {
        return;
    };
    // Both painters bring their own framebuffer rather than the harness's.
    let _force_use = gl.fbo_id;
    let renders = [Render::submitting(0), Render::submitting(1)];
    let wasm = wat::parse_str(frames_wat(trees, &renders, Requests::AfterFirst))
        .expect("BUG: WAT must parse");
    let mut reference = Painter::new(&gl, &wasm);
    let mut tracked = Painter::new(&gl, &wasm);

    let mut frames = Vec::with_capacity(2 + REPLAYED_FRAMES);
    for frame in 0..2 + REPLAYED_FRAMES {
        assert_eq!(reference.paint_in_full(), RenderStatus::Ok);

        tracked.target.attach(gl.as_ref(), frame % 2);
        let asked_for = tracked.runtime.wants_next_frame();
        let contents = tracked
            .runtime
            .next_frame_target(u32::from(W), u32::from(H));
        frames.push((asked_for, contents == TargetContents::Preserved));
        assert_eq!(tracked.paint(contents), RenderStatus::Ok);

        assert_same_pixels(&gl, &reference, &tracked, frame, contents);
    }
    assert_every_animating_frame_took_the_damage_path(&frames);
}

/// One frame of a guest that runs on every render:
/// the tree it submits, how, and the touches the host delivers before it.
struct GuestFrame {
    /// Empty to submit nothing.
    tree: Vec<u8>,
    size: (u16, u16),
    spin: Spin,
    /// A tree submitted after `tree` in the same render; empty for none.
    second_tree: Vec<u8>,
    fill: Fill,
    touches: Vec<TouchEvent>,
    /// The wall and monotonic clocks, in ms since the epoch; `None` leaves them as they were.
    clock_ms: Option<u64>,
}

impl GuestFrame {
    fn of(tree: &[u8]) -> Self {
        Self {
            tree: tree.to_vec(),
            size: (W, H),
            spin: Spin::Never,
            second_tree: Vec::new(),
            fill: Fill::Never,
            touches: Vec::new(),
            clock_ms: None,
        }
    }

    /// `tree` rendered `clock_ms` past the epoch.
    fn at_clock(tree: &[u8], clock_ms: u64) -> Self {
        Self {
            clock_ms: Some(clock_ms),
            ..Self::of(tree)
        }
    }

    /// A render that submits `first` and then `second`.
    fn twice(first: &[u8], second: &[u8]) -> Self {
        Self {
            second_tree: second.to_vec(),
            ..Self::of(first)
        }
    }

    /// `tree` with [`FILL`] drawn `fill` outside it.
    fn filling(tree: &[u8], fill: Fill) -> Self {
        Self {
            fill,
            ..Self::of(tree)
        }
    }

    fn touched(tree: &[u8], touches: impl IntoIterator<Item = TouchEvent>) -> Self {
        Self {
            touches: touches.into_iter().collect(),
            ..Self::of(tree)
        }
    }

    /// A render that submits no tree.
    fn nothing() -> Self {
        Self::of(&[])
    }

    /// `tree` submitted at a size the surface does not have.
    fn at_size(tree: &[u8], size: (u16, u16)) -> Self {
        Self {
            size,
            ..Self::of(tree)
        }
    }

    /// A render that runs out of fuel `spin`, submitting `tree` unless it spins before.
    fn spinning(tree: &[u8], spin: Spin) -> Self {
        Self {
            spin,
            ..Self::of(tree)
        }
    }
}

/// Run `frames` through a guest that submits each one's tree,
/// painting each over the target the runtime asks for,
/// and require the pixels a full repaint of the same frames leaves after every one.
///
/// Returns those pixels and what each damage-tracked frame did with its layer,
/// or `None` without a GL context to paint in.
fn assert_guest_frames_match_full_repaints(frames: &[GuestFrame]) -> Option<GuestRun> {
    let gl = headless_egl::try_init(u32::from(W), u32::from(H))?;
    let _force_use = gl.fbo_id;
    let mut trees: Vec<Vec<u8>> = Vec::new();
    let mut index_of = |tree: &Vec<u8>| {
        (!tree.is_empty()).then(|| {
            trees
                .iter()
                .position(|known| known == tree)
                .unwrap_or_else(|| {
                    trees.push(tree.clone());
                    trees.len() - 1
                })
        })
    };
    let renders: Vec<Render> = frames
        .iter()
        .map(|frame| Render {
            tree: index_of(&frame.tree),
            size: frame.size,
            spin: frame.spin,
            second_tree: index_of(&frame.second_tree),
            fill: frame.fill,
        })
        .collect();
    let wasm = wat::parse_str(frames_wat(&trees, &renders, Requests::EveryRender))
        .expect("BUG: WAT must parse");
    let mut reference = Painter::new(&gl, &wasm);
    let mut tracked = Painter::new(&gl, &wasm);
    let mut run = GuestRun {
        shots: Vec::with_capacity(frames.len()),
        layers: Vec::with_capacity(frames.len()),
        kept: Vec::with_capacity(frames.len()),
    };
    for (index, frame) in frames.iter().enumerate() {
        if let Some(clock_ms) = frame.clock_ms {
            let wall = chrono::DateTime::from_timestamp_millis(
                i64::try_from(clock_ms).expect("BUG: a test clock fits i64"),
            )
            .expect("BUG: a test clock is a valid time")
            .fixed_offset();
            reference.runtime.set_time(wall, clock_ms);
            tracked.runtime.set_time(wall, clock_ms);
        }
        for &touch in &frame.touches {
            reference.runtime.push_touch_event(touch);
            tracked.runtime.push_touch_event(touch);
        }
        let status = reference.paint_in_full();

        tracked.target.attach(gl.as_ref(), index % 2);
        let contents = tracked
            .runtime
            .next_frame_target(u32::from(W), u32::from(H));
        assert_eq!(tracked.paint(contents), status, "frame {index}");

        assert_same_pixels(&gl, &reference, &tracked, index, contents);
        run.kept.push(contents == TargetContents::Preserved);
        run.shots.push(reference.target.read(gl.as_ref()));
        run.layers
            .push(tracked.runtime.last_layer().map(|layer| layer.static_layer));
    }
    Some(run)
}

/// What [`assert_guest_frames_match_full_repaints`] saw, frame by frame.
struct GuestRun {
    shots: Vec<Vec<[u8; 4]>>,
    layers: Vec<Option<StaticLayer>>,
    /// Whether the damage-tracked frame was painted over the target the host kept.
    kept: Vec<bool>,
}

/// The frames before the damage path can start: the two guest frames,
/// then the first replay, which catches the second export buffer up on them.
const FULL_REPAINTS: usize = 3;

/// Every frame past [`FULL_REPAINTS`] that the runtime asked for kept its target,
/// so each animating replay went through the damage path the comparison checks.
///
/// The frames after everything settles are not asked for; the loop renders them anyway,
/// on the full-repaint path.
fn assert_every_animating_frame_took_the_damage_path(frames: &[(bool, bool)]) {
    let pattern: String = frames
        .iter()
        .map(|&(asked_for, kept)| match (asked_for, kept) {
            (_, true) => 'P',
            (true, false) => 'C',
            (false, false) => '.',
        })
        .collect();
    let replays = &frames[FULL_REPAINTS..];
    assert!(
        replays.iter().any(|&(asked_for, _)| asked_for),
        "{pattern}: nothing animated past the full repaints, so the damage path went untested"
    );
    assert!(
        replays.iter().all(|&(asked_for, kept)| kept || !asked_for),
        "{pattern}: an animating replay fell back to a full repaint the comparison cannot fault"
    );
}

fn tree(draws: Vec<Draw>) -> Vec<u8> {
    let props = PropsData {
        width: f32::from(W),
        height: f32::from(H),
        ..PropsData::default()
    };
    let mut all = vec![Draw::rect(0.0, 0.0, f32::from(W), f32::from(H), BACKGROUND)];
    all.extend(draws);
    encode(&canvas(props, all))
}

/// Hands pointing apart, rotating about the canvas centre, under a static disc.
fn clock(angles: [f32; 3]) -> Vec<u8> {
    let hands = angles
        .into_iter()
        .zip(["hour", "minute", "second"])
        .map(|(angle, id)| {
            let hand = Draw::rect(CENTRE.0 - 3.0, CENTRE.1 - 100.0, 6.0, 110.0, HAND);
            Draw::rotated(angle, hand).transition(id, ANIMATION_MS, Easing::EaseOut)
        });
    let mut draws: Vec<Draw> = hands.collect();
    draws.push(Draw::circle(CENTRE.0, CENTRE.1, 8.0, BACKGROUND));
    tree(draws)
}

fn gauge(end_angle: f32, easing: Easing) -> Vec<u8> {
    tree(vec![
        Draw::arc(
            CENTRE.0,
            CENTRE.1,
            80.0,
            0.0,
            end_angle,
            12.0,
            GAUGE,
            ArcSegments::Continuous,
            ArcCap::Round,
        )
        .transition("gauge", ANIMATION_MS, easing),
    ])
}

/// A thick butt-capped arc whose radius transitions to `radius`.
fn arc_of_radius(radius: f32) -> Vec<u8> {
    tree(vec![
        Draw::arc(
            CENTRE.0,
            CENTRE.1,
            radius,
            0.0,
            1.2,
            24.0,
            GAUGE,
            ArcSegments::Continuous,
            ArcCap::Butt,
        )
        .transition("ring", ANIMATION_MS, Easing::EaseOutCubic),
    ])
}

/// A short arc about 12 o'clock, shrinking towards the ring's centre once `shrinks`.
fn shrinking_arc(shrinks: bool) -> Vec<u8> {
    let arc = Draw::arc(
        CENTRE.0,
        CENTRE.1,
        80.0,
        -0.3,
        0.3,
        12.0,
        GAUGE,
        ArcSegments::Continuous,
        ArcCap::Round,
    );
    tree(vec![if shrinks {
        arc.animate(
            AnimProperty::Scale,
            1.0,
            0.35,
            ANIMATION_MS,
            Easing::EaseOutElastic,
            LoopMode::Once,
        )
    } else {
        arc
    }])
}

#[test]
fn moving_clock_hands_repaint_like_a_full_frame() {
    assert_damage_tracking_matches_full_repaints(&[
        clock([0.0, 0.4 * PI, 1.2 * PI]),
        clock([0.3, 0.9 * PI, 1.7 * PI]),
    ]);
}

/// Draining is the direction that needs the range back to where it started:
/// a filling gauge stays inside its target's sector.
#[test]
fn a_draining_gauge_repaints_like_a_full_frame() {
    assert_damage_tracking_matches_full_repaints(&[
        gauge(1.4, Easing::EaseOutCubic),
        gauge(0.6, Easing::EaseOutCubic),
    ]);
}

/// The overshoot drives the sweep below zero, which femtovg paints the long way round.
#[test]
fn a_gauge_emptying_past_zero_repaints_like_a_full_frame() {
    assert_damage_tracking_matches_full_repaints(&[
        gauge(0.6, Easing::EaseOutBack),
        gauge(0.0, Easing::EaseOutBack),
    ]);
}

/// A transition moves the radius but keeps the stroke's width,
/// so the frames near the centre paint as thick as the ones at the rim.
#[test]
fn an_arc_growing_its_radius_repaints_like_a_full_frame() {
    assert_damage_tracking_matches_full_repaints(&[arc_of_radius(20.0), arc_of_radius(90.0)]);
}

/// The renderer scales an arc about the ring's centre, which pulls the stroke
/// out of the sector box it was bounded by at full size.
#[test]
fn a_shrinking_arc_repaints_like_a_full_frame() {
    assert_damage_tracking_matches_full_repaints(&[shrinking_arc(false), shrinking_arc(true)]);
}

const ENTITY_ROWS: usize = 20;

/// An entity row as the Home Assistant widget lays one out: its name beside a gauge filled to `value`.
fn entity_row(index: usize, value: f32) -> Node {
    row(
        PropsData {
            height: 28.0,
            gap: 8.0,
            background: Color::from_rgb(20, 24, 28),
            ..PropsData::default()
        },
        [
            text(
                format!("Sensor {index}"),
                TextStyle {
                    size: 14,
                    color: HAND,
                    ..TextStyle::default()
                },
            ),
            canvas(
                PropsData {
                    width: 100.0,
                    height: 20.0,
                    ..PropsData::default()
                },
                [Draw::rect(0.0, 0.0, 100.0 * value, 20.0, GAUGE)],
            ),
        ],
    )
}

/// The Home Assistant widget's screen: a header over a scroll list of `rows` entities,
/// the one at `index` of them filled to `changed` and the rest half,
/// or the waiting message while there are none.
fn entities(rows: usize, (index, changed): (usize, f32)) -> Vec<u8> {
    let style = TextStyle {
        size: 16,
        color: HAND,
        ..TextStyle::default()
    };
    let body = if rows == 0 {
        text("Waiting for state changes\u{2026}", style)
    } else {
        scroll(
            "entities",
            PropsData {
                height: 100.0,
                gap: 4.0,
                ..PropsData::default()
            },
            (0..rows).map(|row| entity_row(row, if row == index { changed } else { 0.5 })),
        )
    };
    encode(&col(
        PropsData {
            width: f32::from(W),
            height: f32::from(H),
            padding: 12.0,
            gap: 8.0,
            background: Color::from_rgb(0, 0, 0),
            ..PropsData::default()
        },
        [text("Home", style), body],
    ))
}

/// A finger drags the list up by `steps` moves of 15 px, one per frame, and lifts;
/// each frame submits `tree`.
fn drag_up(tree: &[u8], steps: usize) -> Vec<GuestFrame> {
    let (x, mut y) = (160.0, 120.0);
    let mut frames = vec![GuestFrame::touched(tree, [TouchEvent::Down { x, y }])];
    for _ in 0..steps {
        y -= 15.0;
        frames.push(GuestFrame::touched(tree, [TouchEvent::Move { x, y }]));
    }
    frames.push(GuestFrame::touched(tree, [TouchEvent::Up]));
    frames
}

/// The Home Assistant widget swaps its list for the waiting message on a reconnect,
/// and the list comes back scrolled to the top: its scroll state went with it.
#[test]
fn a_scrolled_list_that_resets_to_the_top_repaints_like_a_full_frame() {
    let list = entities(ENTITY_ROWS, (usize::MAX, 0.0));
    let waiting = entities(0, (usize::MAX, 0.0));
    let mut frames = vec![GuestFrame::of(&list)];
    frames.extend(drag_up(&list, 4));
    let settled = frames.len();
    frames.extend([GuestFrame::of(&list), GuestFrame::of(&waiting)]);
    frames.extend((0..4).map(|step| {
        #[expect(clippy::cast_precision_loss, reason = "a handful of steps")]
        let value = 0.2 * step as f32;
        GuestFrame::of(&entities(ENTITY_ROWS, (1, value)))
    }));
    let Some(GuestRun { shots, layers, .. }) = assert_guest_frames_match_full_repaints(&frames)
    else {
        return;
    };
    assert_ne!(shots[settled], shots[0], "the drag scrolls the list");
    assert_patched_after(&layers, settled);
}

/// A row scrolled into view changes on every frame after the drag settles.
#[test]
fn a_change_in_a_scrolled_list_repaints_like_a_full_frame() {
    let list = entities(ENTITY_ROWS, (usize::MAX, 0.0));
    let mut frames = vec![GuestFrame::of(&list)];
    frames.extend(drag_up(&list, 4));
    let settled = frames.len();
    frames.push(GuestFrame::of(&list));
    frames.extend((0..4).map(|step| {
        #[expect(clippy::cast_precision_loss, reason = "a handful of steps")]
        let value = 0.2 * step as f32;
        GuestFrame::of(&entities(ENTITY_ROWS, (4, value)))
    }));
    let Some(GuestRun { shots, layers, .. }) = assert_guest_frames_match_full_repaints(&frames)
    else {
        return;
    };
    assert_ne!(shots[settled], shots[0], "the drag scrolls the list");
    assert_ne!(
        shots[settled + 1],
        shots[settled + 2],
        "the changed row is in view"
    );
    assert_patched_after(&layers, settled);
}

/// Every frame after the drag settled at `settled` patched the layer,
/// so the comparison checked the patches rather than captures.
fn assert_patched_after(layers: &[Option<StaticLayer>], settled: usize) {
    assert!(
        layers[settled + 1..]
            .iter()
            .all(|layer| *layer == Some(StaticLayer::Patched)),
        "{layers:?}"
    );
}

/// A header over a column of entity rows, one per value.
fn rows(values: &[f32]) -> Vec<u8> {
    encode(&col(
        PropsData {
            width: f32::from(W),
            height: f32::from(H),
            padding: 12.0,
            gap: 8.0,
            background: Color::from_rgb(0, 0, 0),
            ..PropsData::default()
        },
        [
            text(
                "Home",
                TextStyle {
                    size: 16,
                    color: HAND,
                    ..TextStyle::default()
                },
            ),
            col(
                PropsData {
                    gap: 4.0,
                    ..PropsData::default()
                },
                values
                    .iter()
                    .enumerate()
                    .map(|(index, &value)| entity_row(index, value)),
            ),
        ],
    ))
}

#[test]
fn a_changed_row_patches_the_layer() {
    let frames = [
        GuestFrame::of(&rows(&[0.2, 0.4, 0.6])),
        GuestFrame::of(&rows(&[0.2, 0.4, 0.6])),
        GuestFrame::of(&rows(&[0.2, 0.9, 0.6])),
        GuestFrame::of(&rows(&[0.2, 0.9, 0.6])),
    ];
    let Some(GuestRun { layers, kept, .. }) = assert_guest_frames_match_full_repaints(&frames)
    else {
        return;
    };
    assert_eq!(layers[2], Some(StaticLayer::Patched), "{layers:?}");
    assert!(
        kept[2] && kept[3],
        "the patch, and the frame catching the other buffer up on it, paint over kept targets: {kept:?}"
    );
}

/// A header over a switcher of `tabs` icon tabs, squeezed into a column shorter than its icons.
fn squeezed_switcher(tabs: usize) -> Vec<u8> {
    let tabs = (0..tabs)
        .map(|tab| SwitcherTab {
            icon: Some(ICON_INFO),
            click_id: format!("tab-{tab}"),
        })
        .collect();
    encode(&col(
        PropsData {
            width: f32::from(W),
            height: f32::from(H),
            padding: 12.0,
            gap: 8.0,
            background: Color::from_rgb(0, 0, 0),
            ..PropsData::default()
        },
        [
            text(
                "Home",
                TextStyle {
                    size: 16,
                    color: HAND,
                    ..TextStyle::default()
                },
            ),
            col(
                PropsData {
                    height: 6.0,
                    ..PropsData::default()
                },
                [switcher_with_ids(0, false, tabs)],
            ),
        ],
    ))
}

#[test]
fn a_squeezed_switcher_losing_a_tab_patches_the_layer() {
    let frames = [
        GuestFrame::of(&squeezed_switcher(3)),
        GuestFrame::of(&squeezed_switcher(3)),
        GuestFrame::of(&squeezed_switcher(2)),
        GuestFrame::of(&squeezed_switcher(2)),
    ];
    let Some(GuestRun { layers, .. }) = assert_guest_frames_match_full_repaints(&frames) else {
        return;
    };
    assert_eq!(layers[2], Some(StaticLayer::Patched), "{layers:?}");
}

#[test]
fn an_inserted_row_patches_the_layer() {
    let frames = [
        GuestFrame::of(&rows(&[0.2, 0.6])),
        GuestFrame::of(&rows(&[0.2, 0.6])),
        GuestFrame::of(&rows(&[0.2, 0.4, 0.6])),
        GuestFrame::of(&rows(&[0.2, 0.4, 0.6])),
    ];
    let Some(GuestRun { layers, kept, .. }) = assert_guest_frames_match_full_repaints(&frames)
    else {
        return;
    };
    assert_eq!(layers[2], Some(StaticLayer::Patched), "{layers:?}");
    assert!(
        kept[2] && kept[3],
        "the patch, and the frame catching the other buffer up on it, paint over kept targets: {kept:?}"
    );
}

/// A spinner beside a label: a bar sliding along its canvas, `period_ms` per pass.
fn spinner(period_ms: u32) -> Vec<u8> {
    encode(&row(
        PropsData {
            width: f32::from(W),
            height: f32::from(H),
            padding: 12.0,
            background: Color::from_rgb(0, 0, 0),
            ..PropsData::default()
        },
        [
            canvas(
                PropsData {
                    width: 40.0,
                    height: 40.0,
                    ..PropsData::default()
                },
                [Draw::rect(12.0, 4.0, 16.0, 32.0, HAND).animate(
                    AnimProperty::TranslateX,
                    0.0,
                    8.0,
                    period_ms,
                    Easing::Linear,
                    LoopMode::Forever,
                )],
            ),
            text(
                "Busy",
                TextStyle {
                    size: 16,
                    color: HAND,
                    ..TextStyle::default()
                },
            ),
        ],
    ))
}

#[test]
fn a_dynamic_change_keeps_the_layer() {
    let frames = [
        GuestFrame::of(&spinner(900)),
        GuestFrame::of(&spinner(900)),
        GuestFrame::of(&spinner(300)),
        GuestFrame::of(&spinner(900)),
    ];
    let Some(GuestRun { layers, kept, .. }) = assert_guest_frames_match_full_repaints(&frames)
    else {
        return;
    };
    assert_eq!(
        layers[2],
        Some(StaticLayer::Blitted),
        "a changed animation leaves the layer as it is: {layers:?}"
    );
    assert!(
        kept[2],
        "the new tree paints over the kept target: {kept:?}"
    );
}

/// Frames that settle on `rows(&[0.2, 0.6])` until the target is kept,
/// then `odd` and a frame patching in a third row.
fn settled_then(odd: GuestFrame) -> [GuestFrame; 5] {
    let settled = rows(&[0.2, 0.6]);
    let patched = rows(&[0.2, 0.4, 0.6]);
    [
        GuestFrame::of(&settled),
        GuestFrame::of(&settled),
        odd,
        GuestFrame::of(&patched),
        GuestFrame::of(&patched),
    ]
}

/// The odd frame of [`settled_then`] met the kept target it was asked for.
fn assert_odd_frame_was_kept(run: Option<GuestRun>) {
    if let Some(GuestRun { kept, .. }) = run {
        assert!(kept[2], "the odd frame gets a kept target: {kept:?}");
    }
}

#[test]
fn a_render_that_submits_nothing_over_a_kept_target_repaints_like_a_full_frame() {
    assert_odd_frame_was_kept(assert_guest_frames_match_full_repaints(&settled_then(
        GuestFrame::nothing(),
    )));
}

#[test]
fn a_tree_at_the_wrong_size_over_a_kept_target_repaints_like_a_full_frame() {
    assert_odd_frame_was_kept(assert_guest_frames_match_full_repaints(&settled_then(
        GuestFrame::at_size(&rows(&[0.2, 0.4, 0.6]), (W - 1, H)),
    )));
}

#[test]
fn a_guest_out_of_fuel_before_submitting_repaints_like_a_full_frame() {
    assert_odd_frame_was_kept(assert_guest_frames_match_full_repaints(&settled_then(
        GuestFrame::spinning(&rows(&[0.2, 0.4, 0.6]), Spin::BeforeSubmitting),
    )));
}

#[test]
fn a_guest_out_of_fuel_after_submitting_repaints_like_a_full_frame() {
    assert_odd_frame_was_kept(assert_guest_frames_match_full_repaints(&settled_then(
        GuestFrame::spinning(&rows(&[0.2, 0.4, 0.6]), Spin::AfterSubmitting),
    )));
}

#[test]
fn a_tree_that_fails_to_decode_over_a_kept_target_repaints_like_a_full_frame() {
    assert_odd_frame_was_kept(assert_guest_frames_match_full_repaints(&settled_then(
        GuestFrame::of(&[0xFF; 16]),
    )));
}

/// The first tree captures the layer anew, which owes the other buffer a repaint
/// the second tree's walk must not settle: the frames after reuse the layer
/// and blit only their damage over that buffer.
#[test]
fn two_trees_in_one_render_repaint_like_full_frames() {
    let settled = rows(&[0.2, 0.6]);
    let other = rows(&[0.9, 0.1, 0.5, 0.3]);
    assert_odd_frame_was_kept(assert_guest_frames_match_full_repaints(&[
        GuestFrame::of(&settled),
        GuestFrame::of(&settled),
        GuestFrame::twice(&other, &other),
        GuestFrame::of(&other),
        GuestFrame::of(&other),
    ]));
}

#[test]
fn a_fill_before_the_tree_repaints_like_a_full_frame() {
    assert_odd_frame_was_kept(assert_guest_frames_match_full_repaints(&settled_then(
        GuestFrame::filling(&rows(&[0.2, 0.6]), Fill::BeforeSubmitting),
    )));
}

/// Nothing covers the fill, so the target under it must have been cleared.
#[test]
fn a_fill_without_a_tree_repaints_like_a_full_frame() {
    assert_odd_frame_was_kept(assert_guest_frames_match_full_repaints(&settled_then(
        GuestFrame::filling(&[], Fill::BeforeSubmitting),
    )));
}

#[test]
fn a_fill_over_the_tree_repaints_like_a_full_frame() {
    assert_odd_frame_was_kept(assert_guest_frames_match_full_repaints(&settled_then(
        GuestFrame::filling(&rows(&[0.2, 0.6]), Fill::AfterSubmitting),
    )));
}

/// A backdrop filling the surface under a "Last refresh" pill anchored at the epoch,
/// the shape of a remote image gone stale.
fn stale_backdrop() -> Vec<u8> {
    let backdrop = col(
        PropsData {
            width: f32::from(W),
            height: f32::from(H),
            background: Color::from_rgb(0, 0, 0),
            ..PropsData::default()
        },
        [canvas(
            PropsData {
                flex: 1.0,
                ..PropsData::default()
            },
            vec![Draw::rect(0.0, 0.0, f32::from(W), f32::from(H), BACKGROUND)],
        )],
    );
    encode(&bmc_ui::with_stale_overlay(
        backdrop,
        bmc_ui::SystemTime { unix_secs: 0 },
        bmc_ui::ViewportShape::Rectangular,
    ))
}

/// The pill's label changes width with the clock alone, the tree's bytes unchanged:
/// "9s ago" widening to "10s ago", and "59s ago" narrowing to "1m ago".
#[test]
fn a_stale_pill_whose_label_changes_width_repaints_like_a_full_frame() {
    let tree = stale_backdrop();
    let ticks = |from_ms: u64, to_ms: u64| {
        (from_ms..=to_ms)
            .step_by(250)
            .map(|clock_ms| GuestFrame::at_clock(&tree, clock_ms))
            .collect::<Vec<_>>()
    };
    for frames in [ticks(8_000, 11_000), ticks(58_000, 61_000)] {
        let Some(GuestRun { layers, .. }) = assert_guest_frames_match_full_repaints(&frames) else {
            return;
        };
        assert!(
            layers.contains(&Some(StaticLayer::Patched)),
            "the label's new width must be patched in, or this proves nothing: {layers:?}"
        );
    }
}
