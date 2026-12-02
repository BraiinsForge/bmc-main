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

use bmc_ui::{
    AnimProperty, Color, Draw, Easing, LoopMode, Node, PropsData, TextStyle, canvas, col, row,
    spacer, text,
};

use super::super::{NodeHash, NodeHashes, host_tree_key, node_hashes};

fn hashes(node: &Node) -> NodeHashes {
    host_tree_key(node)
        .expect("BUG: the host keys every tree the codec carries")
        .nodes
}

fn label(content: &str) -> Node {
    text(content, TextStyle::default())
}

fn spinner(speed_ms: u32) -> Node {
    canvas(
        PropsData::default(),
        [
            Draw::rect(0.0, 0.0, 10.0, 10.0, Color::from_rgb(1, 2, 3)).animate(
                AnimProperty::Rotate,
                0.0,
                360.0,
                speed_ms,
                Easing::Linear,
                LoopMode::Forever,
            ),
        ],
    )
}

/// A column holding a row of two labels, then a third label: preorder 0 to 4.
fn page(first: &str, third: &str) -> Node {
    col(
        PropsData::default(),
        [
            row(PropsData::default(), [label(first), label("second")]),
            label(third),
        ],
    )
}

fn changed(old: &NodeHashes, new: &NodeHashes) -> Vec<(usize, bool, bool)> {
    old.as_slice()
        .iter()
        .zip(new.as_slice())
        .enumerate()
        .filter(|(_, (old, new))| old != new)
        .map(|(index, (old, new))| (index, old.own != new.own, old.subtree != new.subtree))
        .collect()
}

#[test]
fn a_changed_leaf_moves_its_own_hash_and_its_ancestors_subtree_hashes_only() {
    let before = hashes(&page("first", "third"));
    let after = hashes(&page("FIRST", "third"));
    assert_eq!(
        changed(&before, &after),
        [(0, false, true), (1, false, true), (2, true, true)]
    );
}

#[test]
fn a_dynamic_change_moves_no_hash() {
    let tree = |speed_ms| col(PropsData::default(), [spinner(speed_ms), label("still")]);
    assert_eq!(changed(&hashes(&tree(1000)), &hashes(&tree(2000))), []);
}

#[test]
fn a_canvas_splits_its_static_draws_from_its_dynamic_ones() {
    let canvas_of = |static_red, speed_ms| {
        canvas(
            PropsData::default(),
            [
                Draw::rect(0.0, 0.0, 10.0, 10.0, Color::from_rgb(static_red, 0, 0)),
                Draw::rect(0.0, 0.0, 10.0, 10.0, Color::from_rgb(1, 2, 3)).animate(
                    AnimProperty::Rotate,
                    0.0,
                    360.0,
                    speed_ms,
                    Easing::Linear,
                    LoopMode::Forever,
                ),
            ],
        )
    };
    let base = hashes(&canvas_of(1, 1000)).as_slice()[0];
    let static_moved = hashes(&canvas_of(2, 1000)).as_slice()[0];
    let dynamic_moved = hashes(&canvas_of(1, 2000)).as_slice()[0];
    assert_ne!(base.own, static_moved.own);
    assert_eq!(base, dynamic_moved);
}

#[test]
fn an_unchanged_tree_hashes_alike() {
    assert_eq!(hashes(&page("a", "b")), hashes(&page("a", "b")));
}

#[test]
fn reordering_children_moves_the_parents_subtree_hash_but_not_its_own() {
    let before = hashes(&col(PropsData::default(), [label("a"), label("b")]));
    let after = hashes(&col(PropsData::default(), [label("b"), label("a")]));
    assert_eq!(before.as_slice()[0].own, after.as_slice()[0].own);
    assert_ne!(before.as_slice()[0].subtree, after.as_slice()[0].subtree);
}

#[test]
fn a_parent_hashes_how_many_children_it_has() {
    let before = hashes(&col(PropsData::default(), [spacer(1.0)]));
    let after = hashes(&col(PropsData::default(), [spacer(1.0), spacer(1.0)]));
    assert_ne!(before.as_slice()[0].subtree, after.as_slice()[0].subtree);
}

#[test]
fn children_are_found_past_each_others_subtrees() {
    let hashes = hashes(&page("first", "third"));
    assert_eq!(hashes.children(0).collect::<Vec<_>>(), [1, 4]);
    assert_eq!(hashes.children(1).collect::<Vec<_>>(), [2, 3]);
    assert_eq!(hashes.children(2).count(), 0);
}

/// A host-built tree and the same tree off the wire both key as their encoded bytes do.
#[test]
fn a_host_built_tree_hashes_as_its_wire_bytes_do() {
    let node = page("first", "third");
    let bytes = bmc_ui::encode(&node);
    let decoded = bmc_ui::decode(&bytes).expect("BUG: the codec decodes what it encodes");
    let nodes = node_hashes(&bytes, &decoded.node_spans, &decoded.dynamic_ranges);
    let static_bytes = crate::partition::static_bytes_key(&bytes, &decoded.dynamic_ranges);
    let host = host_tree_key(&node).expect("BUG: the host keys the tree");
    // Bytes past the tree are the guest's own business and key nothing.
    let mut submitted = bytes.clone();
    submitted.extend_from_slice(&[0xFF; 8]);
    let (_, guest) =
        crate::tree::deserialize_tree_keyed(&submitted).expect("BUG: the host decodes the tree");
    for keyed in [host, guest] {
        assert_eq!(keyed.nodes, nodes);
        assert_eq!(keyed.static_bytes, static_bytes);
    }
}

#[test]
fn every_node_gets_a_hash_covering_its_subtree() {
    let hashes = hashes(&page("first", "third"));
    let lens: Vec<usize> = hashes
        .as_slice()
        .iter()
        .map(|NodeHash { subtree_len, .. }| *subtree_len)
        .collect();
    assert_eq!(lens, [5, 3, 1, 1, 1]);
}
