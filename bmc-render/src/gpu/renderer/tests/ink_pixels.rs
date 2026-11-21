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

//! A node's ink bounds every pixel it paints, or a patch of the static layer
//! that re-records only the changed nodes' inks leaves their old pixels behind.

use super::FemtoVgRenderer;
use crate::FrameTimings;
use crate::interaction::Rect;
use crate::partition::subtree::{LayerNodes, host_tree_key};
use crate::renderer::prelude::*;
use crate::renderer::{FrameBackground, FrameClear, LayerOwner};
use crate::test_harness::{GlHarness, create_readback_fbo, read_pixels_top_down};
use crate::tree::{Draw, LayerUse, Node, ProcessContext, StaticLayer, layout_and_render};
use bmc_ui::{
    ButtonSize, ButtonStyle, Color, FontFamily, PropsData, TagIcon, TagKind, TextStyle,
    make_button, tag, text,
};

const W: u32 = 240;
const H: u32 = 160;

static KEY: std::sync::LazyLock<LayerOwner> =
    std::sync::LazyLock::new(|| LayerOwner::Widget("ink".to_owned()));

/// `child` alone, well inside the surface, so its ink cannot be clipped by the surface edge.
fn framed(child: Node) -> Node {
    Node::Column(
        PropsData {
            padding: 40.0,
            ..PropsData::default()
        },
        vec![child],
    )
}

/// Paint `tree` in full through a capture, and return its pixels and its nodes.
fn paint(tree: &Node) -> (Vec<[u8; 4]>, LayerNodes) {
    let harness = GlHarness::new().expect("BUG: headless GL setup failed");
    let (fbo, fbo_id) = create_readback_fbo(&harness.gl, W, H);
    // SAFETY: the harness made its context current on this thread and outlives the renderer.
    let mut renderer = unsafe { FemtoVgRenderer::new(harness.load_fn(), W, H, fbo_id, 0) }
        .expect("BUG: renderer init failed");
    let hashes = host_tree_key(tree)
        .expect("BUG: the host keys the tree")
        .nodes;
    let intl = bmc_intl::formatter(bmc_intl::Language::default());
    let mut walk = crate::tree::WalkState::default();
    let mut ctx = ProcessContext {
        frame_counter: 1,
        static_layer: LayerUse::Capture(&KEY),
        node_hashes: Some(&hashes),
        ..walk.context(16, 0, &intl)
    };
    renderer.begin_frame_with_clear(
        W,
        H,
        1.0,
        FrameBackground::TransparentBlack,
        FrameClear::Clear,
    );
    let (result, _) = layout_and_render(
        tree,
        W as f32,
        H as f32,
        &mut renderer,
        &mut FrameTimings::default(),
        &mut ctx,
    )
    .expect("BUG: the tree lays out");
    renderer.flush();
    assert_eq!(result.static_layer, StaticLayer::Captured { empty: false });
    let nodes = result
        .layer_nodes
        .expect("BUG: a capture handed the hashes reports its nodes");
    (read_pixels_top_down(&harness.gl, fbo, W, H), nodes)
}

/// The centres of the painted pixels no node's ink holds.
fn strays(pixels: &[[u8; 4]], nodes: &LayerNodes) -> Vec<(f32, f32)> {
    painted(pixels)
        .filter(|&(x, y)| {
            !nodes
                .0
                .iter()
                .filter_map(|node| node.ink)
                .any(|ink| ink.contains(x, y))
        })
        .collect()
}

fn painted(pixels: &[[u8; 4]]) -> impl Iterator<Item = (f32, f32)> + '_ {
    let width = usize::try_from(W).expect("BUG: a test surface fits usize");
    pixels
        .iter()
        .enumerate()
        .filter(|(_, pixel)| **pixel != [0; 4])
        .map(move |(index, _)| {
            let (y, x) = (index.div_euclid(width), index.rem_euclid(width));
            #[expect(clippy::cast_precision_loss, reason = "a test surface is small")]
            (x as f32 + 0.5, y as f32 + 0.5)
        })
}

fn assert_ink_holds_paint(tree: &Node) -> (Vec<[u8; 4]>, LayerNodes) {
    let (pixels, nodes) = paint(tree);
    assert!(painted(&pixels).next().is_some(), "BUG: the tree paints");
    let strays = strays(&pixels, &nodes);
    assert!(
        strays.is_empty(),
        "{} painted pixels lie outside every ink, first {:?}; inks {:?}",
        strays.len(),
        &strays[..strays.len().min(8)],
        nodes
            .0
            .iter()
            .filter_map(|node| node.ink)
            .collect::<Vec<_>>()
    );
    (pixels, nodes)
}

#[test]
fn text_past_its_box_stays_inside_its_ink() {
    let style = TextStyle {
        size: 40,
        line_height: 0.6,
        color: Color::from_rgb(250, 250, 250),
        ..TextStyle::default()
    };
    let narrow = Node::Column(
        PropsData {
            width: 40.0,
            ..PropsData::default()
        },
        vec![text("Wjgy", style)],
    );
    let (pixels, nodes) = assert_ink_holds_paint(&framed(narrow));
    let paragraph = nodes.0.last().expect("BUG: the tree has nodes").rect;
    assert!(
        painted(&pixels).any(|(x, y)| !paragraph.contains(x, y)),
        "the glyphs overflow the paragraph's box {paragraph:?}, or this test proves nothing"
    );
}

/// A line box much shorter than the font puts accents and descenders
/// further out than the slack a normal line height needs.
#[test]
fn tightly_set_accented_capitals_stay_inside_their_ink() {
    for family in [FontFamily::Sans, FontFamily::DeckSans] {
        for line_height in [0.3, 0.1] {
            let style = TextStyle {
                size: 40,
                line_height,
                family,
                color: Color::from_rgb(250, 250, 250),
                ..TextStyle::default()
            };
            assert_ink_holds_paint(&framed(text("ÅÝgj", style)));
        }
    }
}

#[test]
fn a_shadow_stays_inside_its_canvas() {
    let shadowed = Draw::Shadow {
        dx: 30.0,
        dy: 30.0,
        blur: 8.0,
        color: Color::from_rgba(0, 0, 0, 200),
        inner: Box::new(Draw::rect(
            10.0,
            10.0,
            40.0,
            20.0,
            Color::from_rgb(200, 30, 60),
        )),
    };
    let canvas = Node::Canvas {
        props: PropsData {
            width: 60.0,
            height: 40.0,
            ..PropsData::default()
        },
        touch_key: None,
        draws: vec![shadowed],
    };
    let _ = assert_ink_holds_paint(&framed(canvas));
}

#[test]
fn a_border_stays_inside_its_ink() {
    let bordered = Node::Column(
        PropsData {
            width: 70.5,
            height: 30.25,
            border_width: 6.0,
            border_radius: 9.0,
            border_color: Color::from_rgb(20, 220, 90),
            background: Color::from_rgba(40, 40, 200, 120),
            ..PropsData::default()
        },
        vec![],
    );
    let _ = assert_ink_holds_paint(&framed(bordered));
}

#[test]
fn a_button_and_a_tag_stay_inside_their_inks() {
    let tree = framed(Node::Row(
        PropsData {
            gap: 8.0,
            ..PropsData::default()
        },
        vec![
            make_button(
                "go",
                "Go",
                ButtonStyle::Primary,
                ButtonSize::Normal,
                None,
                false,
                None,
            ),
            tag(
                TagKind::Info,
                TagIcon::Default,
                text("Online", TextStyle::default()),
            ),
        ],
    ));
    let _ = assert_ink_holds_paint(&tree);
}

#[test]
fn an_ink_rect_holds_the_box_it_bounds() {
    let (_, nodes) = paint(&framed(text("label", TextStyle::default())));
    for node in &nodes.0 {
        if let Some(ink) = node.ink {
            let Rect { x, y, w, h } = node.rect;
            assert!(
                ink.contains(x, y) && ink.right() >= x + w && ink.bottom() >= y + h,
                "{ink:?} does not hold {:?}",
                node.rect
            );
        }
    }
}
