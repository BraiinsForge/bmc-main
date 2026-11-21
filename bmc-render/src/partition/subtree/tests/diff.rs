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

use std::hash::{DefaultHasher, Hash, Hasher};

use super::super::{
    LayerNode, LayerNodes, MAX_PATCH_RECTS, Matched, PATCH_MAX_FRACTION, diff, patch_rects,
    presented_rects,
};
use crate::interaction::Rect;
use crate::partition::Band;

/// A node painting its own bytes `own` over its whole box at `rect`, over `children`.
#[derive(Clone)]
struct Spec {
    own: u64,
    rect: Rect,
    children: Vec<Spec>,
}

fn node(own: u64, (x, y, w, h): (f32, f32, f32, f32), children: Vec<Spec>) -> Spec {
    Spec {
        own,
        rect: Rect::new(x, y, w, h),
        children,
    }
}

fn hash(parts: &[u64]) -> u64 {
    let mut hasher = DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

fn rect_bits(rect: Rect) -> u64 {
    hash(&[
        rect.x.to_bits().into(),
        rect.y.to_bits().into(),
        rect.w.to_bits().into(),
        rect.h.to_bits().into(),
    ])
}

fn table(root: &Spec) -> LayerNodes {
    let mut nodes = Vec::new();
    push(root, &mut nodes);
    LayerNodes(nodes)
}

fn push(spec: &Spec, nodes: &mut Vec<LayerNode>) -> usize {
    let index = nodes.len();
    nodes.push(LayerNode {
        own: spec.own,
        subtree: 0,
        subtree_len: 0,
        rect: spec.rect,
        ink: Some(spec.rect),
        subtree_ink: Some(spec.rect),
        geometry: 0,
        atomic: false,
        band: Some(Band::Below),
    });
    let (mut subtree, mut geometry) = (vec![spec.own], vec![rect_bits(spec.rect)]);
    let mut ink = spec.rect;
    for child in &spec.children {
        let child = push(child, nodes);
        subtree.push(nodes[child].subtree);
        geometry.push(nodes[child].geometry);
        ink.union(nodes[child].subtree_ink.expect("BUG: every spec paints"));
    }
    let len = nodes.len() - index;
    let entry = &mut nodes[index];
    entry.subtree = hash(&subtree);
    entry.geometry = hash(&geometry);
    entry.subtree_len = len;
    entry.subtree_ink = Some(ink);
    index
}

/// A page: a header row holding a label and a slider thumb at `slider_x`, then a label `label`.
fn page(slider_x: f32, label: u64) -> Spec {
    node(
        1,
        (0.0, 0.0, 400.0, 300.0),
        vec![
            node(
                2,
                (0.0, 0.0, 400.0, 60.0),
                vec![
                    node(3, (10.0, 10.0, 100.0, 40.0), vec![]),
                    node(4, (slider_x, 10.0, 40.0, 40.0), vec![]),
                ],
            ),
            node(label, (0.0, 100.0, 200.0, 30.0), vec![]),
        ],
    )
}

#[test]
fn nothing_changed_damages_nothing_and_matches_everything() {
    let diff = diff(&table(&page(200.0, 5)), &table(&page(200.0, 5)));
    assert_eq!(diff.damage, []);
    assert_eq!(
        diff.matched,
        [Matched {
            old: 0,
            new: 0,
            len: 5
        }]
    );
}

#[test]
fn a_tree_against_no_nodes_damages_the_whole_tree() {
    let page = table(&page(200.0, 5));
    let whole = [Rect::new(0.0, 0.0, 400.0, 300.0)];
    assert_eq!(diff(&LayerNodes::default(), &page).damage, whole);
    assert_eq!(diff(&page, &LayerNodes::default()).damage, whole);
}

#[test]
fn a_changed_leaf_damages_only_its_own_ink_in_both_trees() {
    let diff = diff(&table(&page(200.0, 5)), &table(&page(200.0, 6)));
    assert_eq!(diff.damage, [Rect::new(0.0, 100.0, 200.0, 30.0); 2]);
}

#[test]
fn a_moved_leaf_damages_where_it_was_and_where_it_is() {
    let diff = diff(&table(&page(200.0, 5)), &table(&page(260.0, 5)));
    assert_eq!(
        diff.damage,
        [
            Rect::new(200.0, 10.0, 40.0, 40.0),
            Rect::new(260.0, 10.0, 40.0, 40.0)
        ]
    );
    assert!(
        diff.matched.contains(&Matched {
            old: 2,
            new: 2,
            len: 1
        }),
        "the label beside the slider is matched: {:?}",
        diff.matched
    );
}

#[test]
fn an_inserted_child_damages_its_parent_whole() {
    let old = page(200.0, 5);
    let mut new = old.clone();
    new.own = 7;
    new.children
        .insert(1, node(8, (0.0, 70.0, 50.0, 20.0), vec![]));
    let diff = diff(&table(&old), &table(&new));
    assert_eq!(diff.damage, [Rect::new(0.0, 0.0, 400.0, 300.0); 2]);
    assert_eq!(diff.matched, []);
}

#[test]
fn a_child_count_change_under_equal_own_bytes_damages_the_parent_whole() {
    let old = page(200.0, 5);
    let mut new = old.clone();
    new.children[0].children.pop();
    let diff = diff(&table(&old), &table(&new));
    assert_eq!(diff.damage, [Rect::new(0.0, 0.0, 400.0, 60.0); 2]);
}

#[test]
fn a_shifted_sibling_is_damaged_even_when_unchanged() {
    let old = node(
        1,
        (0.0, 0.0, 400.0, 300.0),
        vec![
            node(2, (0.0, 0.0, 100.0, 20.0), vec![]),
            node(3, (0.0, 20.0, 100.0, 20.0), vec![]),
        ],
    );
    let mut new = old.clone();
    new.children[0].rect.h = 30.0;
    new.children[1].rect.y = 30.0;
    let diff = diff(&table(&old), &table(&new));
    assert_eq!(
        diff.damage,
        [
            Rect::new(0.0, 0.0, 100.0, 20.0),
            Rect::new(0.0, 0.0, 100.0, 30.0),
            Rect::new(0.0, 20.0, 100.0, 20.0),
            Rect::new(0.0, 30.0, 100.0, 20.0)
        ]
    );
}

#[test]
fn an_atomic_node_damages_whole_for_a_change_inside() {
    let old = table(&page(200.0, 5));
    let mut new = table(&page(260.0, 5));
    new.0[1].atomic = true;
    let diff = diff(&old, &new);
    assert_eq!(diff.damage, [Rect::new(0.0, 0.0, 400.0, 60.0); 2]);
}

#[test]
fn a_band_change_outside_the_damage_is_caught() {
    let old = table(&page(200.0, 5));
    let mut new = table(&page(260.0, 5));
    let diff = diff(&old, &new);
    assert!(new.bands_match(&old, &diff));
    new.0[2].band = Some(Band::Above);
    assert!(
        !new.bands_match(&old, &diff),
        "the matched label switched bands"
    );
}

#[test]
fn copy_bands_takes_the_held_bands_for_every_matched_node() {
    let mut old = table(&page(200.0, 5));
    old.0[2].band = Some(Band::Above);
    let mut new = table(&page(200.0, 5));
    new.0.iter_mut().for_each(|node| node.band = None);
    let diff = diff(&old, &new);
    new.copy_bands(&old, &diff);
    let bands = |nodes: &LayerNodes| nodes.0.iter().map(|node| node.band).collect::<Vec<_>>();
    assert_eq!(bands(&new), bands(&old));
}

#[test]
fn a_new_page_damages_more_than_a_patch_is_worth() {
    let blank = node(9, (0.0, 0.0, 400.0, 300.0), vec![]);
    let diff = diff(&table(&page(200.0, 5)), &table(&blank));
    assert_eq!(patch_rects(&diff.damage, 400.0, 300.0), None);
}

#[test]
fn patch_rects_snap_out_to_whole_pixels_and_merge_the_two_places_of_a_moved_node() {
    let damage = [
        Rect::new(200.5, 10.2, 40.0, 40.0),
        Rect::new(230.0, 10.2, 40.0, 40.0),
    ];
    assert_eq!(
        patch_rects(&damage, 400.0, 300.0),
        Some(vec![Rect::new(200.0, 10.0, 70.0, 41.0)])
    );
}

#[test]
fn patch_rects_clip_to_the_surface() {
    assert_eq!(
        patch_rects(&[Rect::new(-5.0, 290.0, 20.0, 20.0)], 400.0, 300.0),
        Some(vec![Rect::new(0.0, 290.0, 15.0, 10.0)])
    );
}

#[test]
fn too_many_rects_or_too_much_area_is_not_worth_a_patch() {
    let scattered: Vec<Rect> = (0..=MAX_PATCH_RECTS)
        .map(|step| {
            let x = 50.0 * f32::from(u8::try_from(step).expect("BUG: a handful of rects"));
            Rect::new(x, 0.0, 10.0, 10.0)
        })
        .collect();
    assert_eq!(patch_rects(&scattered, 400.0, 300.0), None);
    let over_half = 300.0 * PATCH_MAX_FRACTION + 1.0;
    assert_eq!(
        patch_rects(&[Rect::new(0.0, 0.0, 400.0, over_half)], 400.0, 300.0),
        None
    );
}

#[test]
fn presented_rects_give_up_at_the_damage_cap_not_the_patch_limit() {
    let past_patch_limit = [Rect::new(
        0.0,
        0.0,
        400.0,
        300.0 * PATCH_MAX_FRACTION + 30.0,
    )];
    assert_eq!(patch_rects(&past_patch_limit, 400.0, 300.0), None);
    assert_eq!(
        presented_rects(&past_patch_limit, 400.0, 300.0),
        Some(past_patch_limit.to_vec())
    );
    assert_eq!(
        presented_rects(&[Rect::new(0.0, 0.0, 400.0, 300.0)], 400.0, 300.0),
        None
    );
}
