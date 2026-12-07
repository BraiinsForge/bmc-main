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

/// When a guest built from [`trees_wat`] asks the host for its next frame.
#[derive(Clone, Copy)]
enum Requests {
    /// After the first render only, so the frames past the second replay the cached tree
    /// while anything animates.
    AfterFirst,
    /// On every render, so every frame runs the guest and submits a tree.
    EveryRender,
}

/// Submits `trees[sequence[n]]` on the `n`th render and the last one's after,
/// asking for frames as `requests` says.
fn trees_wat(trees: &[Vec<u8>], sequence: &[usize], requests: Requests) -> String {
    let word = |value: usize| {
        u32::try_from(value)
            .expect("BUG: fixture trees fit in the guest's memory")
            .to_le_bytes()
    };
    let mut entries = Vec::new();
    let mut ptr = (sequence.len() + trees.len()) * 4 + trees.len() * 4;
    let mut lens = Vec::new();
    for tree in trees {
        entries.extend_from_slice(&word(ptr));
        lens.extend_from_slice(&word(tree.len()));
        ptr += tree.len();
    }
    // Each sequence slot holds the byte offset of its tree's entry.
    let slots: Vec<u8> = sequence
        .iter()
        .flat_map(|&tree| {
            assert!(tree < trees.len(), "BUG: the sequence names a fixture tree");
            word(sequence.len() * 4 + tree * 4)
        })
        .collect();
    let data: Vec<u8> = slots
        .into_iter()
        .chain(entries)
        .chain(lens)
        .chain(trees.concat())
        .collect();
    let pages = data.len().div_ceil(65_536).max(1);
    let lens_offset = trees.len() * 4;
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
          (memory (export "memory") {pages})
          (data (i32.const 0) "{data}")
          (global $frame (mut i32) (i32.const 0))
          (func (export "__bmc_sdk_init") (result i64) i64.const {protocol})
          (func (export "render") (param i32)
            (local $entry i32)
            global.get $frame
            i32.const {last}
            global.get $frame
            i32.const {last}
            i32.lt_u
            select
            i32.const 4
            i32.mul
            i32.load
            local.set $entry
            local.get $entry
            i32.load
            local.get $entry
            i32.load offset={lens_offset}
            i32.const {W}
            i32.const {H}
            call $submit_tree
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
        last = sequence.len() - 1,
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
    fn paint_in_full(&mut self) {
        self.runtime
            .release_static_layer(renderer_ptr(&mut self.renderer));
        self.paint(TargetContents::Cleared);
    }

    fn paint(&mut self, contents: TargetContents) {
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
        assert!(
            matches!(status, RenderStatus::Ok),
            "every frame must render"
        );
        self.renderer.flush();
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
    let wasm = wat::parse_str(trees_wat(trees, &[0, 1], Requests::AfterFirst))
        .expect("BUG: WAT must parse");
    let mut reference = Painter::new(&gl, &wasm);
    let mut tracked = Painter::new(&gl, &wasm);

    let mut frames = Vec::with_capacity(2 + REPLAYED_FRAMES);
    for frame in 0..2 + REPLAYED_FRAMES {
        reference.paint_in_full();

        tracked.target.attach(gl.as_ref(), frame % 2);
        let asked_for = tracked.runtime.wants_next_frame();
        let contents = tracked
            .runtime
            .next_frame_target(u32::from(W), u32::from(H));
        frames.push((asked_for, contents == TargetContents::Preserved));
        tracked.paint(contents);

        assert_same_pixels(&gl, &reference, &tracked, frame, contents);
    }
    assert_every_animating_frame_took_the_damage_path(&frames);
}

/// One frame of a guest that submits a tree on every render:
/// the tree it submits, and the touches the host delivers before it.
struct GuestFrame {
    tree: Vec<u8>,
    touches: Vec<TouchEvent>,
}

impl GuestFrame {
    fn of(tree: &[u8]) -> Self {
        Self {
            tree: tree.to_vec(),
            touches: Vec::new(),
        }
    }

    fn touched(tree: &[u8], touches: impl IntoIterator<Item = TouchEvent>) -> Self {
        Self {
            tree: tree.to_vec(),
            touches: touches.into_iter().collect(),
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
    let sequence: Vec<usize> = frames
        .iter()
        .map(|frame| {
            trees
                .iter()
                .position(|tree| *tree == frame.tree)
                .unwrap_or_else(|| {
                    trees.push(frame.tree.clone());
                    trees.len() - 1
                })
        })
        .collect();
    let wasm = wat::parse_str(trees_wat(&trees, &sequence, Requests::EveryRender))
        .expect("BUG: WAT must parse");
    let mut reference = Painter::new(&gl, &wasm);
    let mut tracked = Painter::new(&gl, &wasm);
    let mut run = GuestRun {
        shots: Vec::with_capacity(frames.len()),
        layers: Vec::with_capacity(frames.len()),
    };
    for (index, frame) in frames.iter().enumerate() {
        for &touch in &frame.touches {
            reference.runtime.push_touch_event(touch);
            tracked.runtime.push_touch_event(touch);
        }
        reference.paint_in_full();

        tracked.target.attach(gl.as_ref(), index % 2);
        let contents = tracked
            .runtime
            .next_frame_target(u32::from(W), u32::from(H));
        tracked.paint(contents);

        assert_same_pixels(&gl, &reference, &tracked, index, contents);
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
    let Some(GuestRun { shots, layers }) = assert_guest_frames_match_full_repaints(&frames) else {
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
    let Some(GuestRun { shots, layers }) = assert_guest_frames_match_full_repaints(&frames) else {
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
        GuestFrame::of(&rows(&[0.2, 0.9, 0.6])),
        GuestFrame::of(&rows(&[0.2, 0.9, 0.6])),
    ];
    let Some(GuestRun { layers, .. }) = assert_guest_frames_match_full_repaints(&frames) else {
        return;
    };
    assert_eq!(layers[1], Some(StaticLayer::Patched), "{layers:?}");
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
        GuestFrame::of(&rows(&[0.2, 0.4, 0.6])),
        GuestFrame::of(&rows(&[0.2, 0.4, 0.6])),
    ];
    let Some(GuestRun { layers, .. }) = assert_guest_frames_match_full_repaints(&frames) else {
        return;
    };
    assert_eq!(layers[1], Some(StaticLayer::Patched), "{layers:?}");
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
        GuestFrame::of(&spinner(300)),
        GuestFrame::of(&spinner(900)),
    ];
    let Some(GuestRun { layers, .. }) = assert_guest_frames_match_full_repaints(&frames) else {
        return;
    };
    assert_eq!(
        layers[1],
        Some(StaticLayer::Blitted),
        "a changed animation leaves the layer as it is: {layers:?}"
    );
}
