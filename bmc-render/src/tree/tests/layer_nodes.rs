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

use super::*;
use crate::partition::subtree::{self, LayerNodes, host_tree_key};
use crate::renderer::test_support::ShapingRecorder;

/// Capture `tree` keyed as the host keys it at `now_unix_secs`, and return its nodes.
fn layer_nodes_at(tree: &Node, now_unix_secs: i64) -> LayerNodes {
    let hashes = host_tree_key(tree)
        .expect("BUG: the host keys the tree")
        .nodes;
    let intl = bmc_intl::formatter(bmc_intl::Language::default());
    let mut state = WalkState::default();
    let mut ctx = ProcessContext {
        frame_counter: 1,
        static_layer: LayerUse::Capture(&TEST_OWNER),
        node_hashes: Some(&hashes),
        ..state.context(16, now_unix_secs, &intl)
    };
    let (result, _) = layout_and_render(
        tree,
        100.0,
        100.0,
        &mut ShapingRecorder::new(100.0, 100.0).with_static_layers(),
        &mut FrameTimings::default(),
        &mut ctx,
    )
    .expect("BUG: the tree lays out");
    result
        .layer_nodes
        .expect("BUG: a capture handed the hashes reports its nodes")
}

fn layer_nodes(tree: &Node) -> LayerNodes {
    layer_nodes_at(tree, 0)
}

/// A backdrop canvas filling its column, the shape of a remote image.
fn over_backdrop(props: PropsData) -> Node {
    Node::Column(
        PropsData {
            background: Color::from_rgb(0, 0, 0),
            ..props
        },
        vec![Node::Canvas {
            props: PropsData {
                flex: 1.0,
                ..PropsData::default()
            },
            touch_key: None,
            draws: vec![Draw::Rect {
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 100.0,
                fill: Fill::Solid(Color::from_rgb(9, 9, 9)),
            }],
        }],
    )
}

/// A first child with its parent's box and ink must not hide the parent's later children:
/// the stale pill's label widens with the clock alone, its bytes unchanged.
#[test]
fn a_stale_pill_over_a_backdrop_that_widens_is_damaged() {
    let tree = bmc_ui::with_stale_overlay(
        over_backdrop(PropsData::default()),
        bmc_ui::SystemTime { unix_secs: 0 },
        bmc_ui::ViewportShape::Rectangular,
    );
    let narrow = layer_nodes_at(&tree, 8);
    let wide = layer_nodes_at(&tree, 13);
    assert!(
        !subtree::diff(&narrow, &wide).damage.is_empty(),
        "the wider pill must be repainted, or the layer keeps the narrow one"
    );
}

/// A backdrop alone, `top` px down a page.
fn backdrop_at(top: f32) -> Node {
    Node::Column(
        PropsData::default(),
        vec![
            Node::Column(
                PropsData {
                    height: top,
                    ..PropsData::default()
                },
                Vec::new(),
            ),
            over_backdrop(PropsData {
                height: 50.0,
                ..PropsData::default()
            }),
        ],
    )
}

/// A node whose one child fills it must still count its own box.
#[test]
fn a_backdrop_that_moves_down_is_damaged() {
    let high = layer_nodes(&backdrop_at(0.0));
    let low = layer_nodes(&backdrop_at(20.0));
    assert!(
        !subtree::diff(&high, &low).damage.is_empty(),
        "the moved backdrop must be repainted, or the layer keeps it where it was"
    );
}
