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

//! Per-node hashes of a tree, so a frame can tell which of its subtrees changed since the last.
//!
//! A node's hashes leave its dynamic bytes out:
//! a change there alone, which every frame repaints anyway, re-renders nothing in the layer.

use std::hash::Hasher;
use std::ops::Range;

use bmc_ui::NodeSpan;

use super::{Band, StaticBytesKey, hash_segment, seeded_hasher};
use crate::interaction::{Coalesce as _, Rect};
use crate::tree::Node;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeHash {
    /// The node's own static bytes, its children's left out.
    pub own: u64,
    /// The node's own static bytes and its children's subtree hashes, in order.
    pub subtree: u64,
    /// How many nodes the subtree holds, its own included.
    pub subtree_len: usize,
}

/// A tree's [`NodeHash`]es in preorder: the root first, each node before its children.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodeHashes(Vec<NodeHash>);

impl NodeHashes {
    #[must_use]
    pub fn as_slice(&self) -> &[NodeHash] {
        &self.0
    }

    pub fn children(&self, index: usize) -> impl Iterator<Item = usize> + '_ {
        children(&self.0, index, |hash| hash.subtree_len)
    }
}

/// Hash every node of the tree `data` holds, from the spans the decoder recorded,
/// leaving its `dynamic_ranges` out.
#[must_use]
pub fn node_hashes(data: &[u8], spans: &[NodeSpan], dynamic_ranges: &[Range<usize>]) -> NodeHashes {
    let mut hashes = vec![
        NodeHash {
            own: 0,
            subtree: 0,
            subtree_len: 0,
        };
        spans.len()
    ];
    // Children follow their parent, so walking backwards finds them hashed.
    for index in (0..spans.len()).rev() {
        let span = &spans[index];
        let mut own = seeded_hasher();
        let mut subtree = seeded_hasher();
        let mut start = span.bytes.start;
        let mut child_count = 0_usize;
        for child in children(spans, index, |span| span.subtree_len) {
            let child_bytes = &spans[child].bytes;
            hash_static(data, start..child_bytes.start, dynamic_ranges, &mut own);
            start = child_bytes.end;
            subtree.write_u64(hashes[child].subtree);
            child_count += 1;
        }
        hash_static(data, start..span.bytes.end, dynamic_ranges, &mut own);
        let own = own.finish();
        subtree.write_u64(own);
        subtree.write_usize(child_count);
        hashes[index] = NodeHash {
            own,
            subtree: subtree.finish(),
            subtree_len: span.subtree_len,
        };
    }
    NodeHashes(hashes)
}

/// Hash `data[bytes]` into `hasher`,
/// leaving out the parts inside the sorted, disjoint `dynamic_ranges`.
fn hash_static(
    data: &[u8],
    bytes: Range<usize>,
    dynamic_ranges: &[Range<usize>],
    hasher: &mut impl Hasher,
) {
    let first = dynamic_ranges.partition_point(|range| range.end <= bytes.start);
    let mut start = bytes.start;
    for range in dynamic_ranges[first..]
        .iter()
        .take_while(|range| range.start < bytes.end)
    {
        hash_segment(&data[start..range.start.max(start)], hasher);
        start = range.end.min(bytes.end);
    }
    hash_segment(&data[start..bytes.end], hasher);
}

/// The indices of `index`'s children among `nodes` in preorder,
/// each node's subtree as long as `subtree_len` says.
fn children<T>(
    nodes: &[T],
    index: usize,
    subtree_len: fn(&T) -> usize,
) -> impl Iterator<Item = usize> + '_ {
    let end = index + subtree_len(&nodes[index]);
    let mut next = index + 1;
    std::iter::from_fn(move || {
        (next < end).then(|| {
            let child = next;
            next += subtree_len(&nodes[child]).max(1);
            child
        })
    })
}

/// What keying a tree gives: its static half's key and every node's hashes.
#[derive(Debug, Clone)]
pub struct TreeHashes {
    pub static_bytes: StaticBytesKey,
    pub nodes: NodeHashes,
}

/// Key the tree `decoded` from `data`, which ends where the tree does.
pub(crate) fn decoded_tree_hashes(data: &[u8], decoded: &bmc_ui::Decoded) -> TreeHashes {
    TreeHashes {
        static_bytes: super::static_bytes_key(data, &decoded.dynamic_ranges),
        nodes: node_hashes(data, &decoded.node_spans, &decoded.dynamic_ranges),
    }
}

/// Key a tree built on the host as a guest's is keyed from its wire bytes.
///
/// Fails for a tree the wire format cannot carry or the decoder refuses.
pub fn host_tree_key(node: &Node) -> anyhow::Result<TreeHashes> {
    let bytes = bmc_ui::try_encode(node)?;
    let decoded = bmc_ui::decode(&bytes)?;
    Ok(decoded_tree_hashes(&bytes[..decoded.consumed], &decoded))
}

/// One node of a tree as a frame laid it out and painted it into the static layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerNode {
    /// [`NodeHash::own`], mixed with the host state the node paints under.
    pub own: u64,
    /// [`NodeHash::subtree`], mixed with the host state its nodes paint under.
    pub subtree: u64,
    pub subtree_len: usize,
    /// The laid-out box, in surface coordinates.
    pub rect: Rect,
    /// Where the node's own paint can land, its children's left out; `None` when it paints nothing.
    pub ink: Option<Rect>,
    /// Where the node's subtree can paint.
    pub subtree_ink: Option<Rect>,
    /// A hash of the boxes and inks of the node's subtree.
    pub geometry: u64,
    /// Repaints whole for any change inside it, as a scroll container,
    /// whose children all move together when its offset does.
    pub atomic: bool,
    /// The band the static walk painted the node in; `None` for a node it never reached.
    pub band: Option<Band>,
}

/// A tree's [`LayerNode`]s in preorder, as [`NodeHashes`] holds its hashes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayerNodes(pub Vec<LayerNode>);

impl LayerNodes {
    fn children(&self, index: usize) -> impl Iterator<Item = usize> + '_ {
        children(&self.0, index, |node| node.subtree_len)
    }

    /// Whether every node `diff` matched paints in the band it did in `old`.
    /// A node that changed bands keeps its old pixels in the layer, or is missing from it,
    /// wherever it lies outside the damage.
    #[must_use]
    pub fn bands_match(&self, old: &Self, diff: &SubtreeDiff) -> bool {
        diff.matched.iter().all(|run| {
            let old = &old.0[run.old..run.old + run.len];
            let new = &self.0[run.new..run.new + run.len];
            old.iter().zip(new).all(|(old, new)| old.band == new.band)
        })
    }

    /// Take the bands of the nodes `diff` matched from `old`,
    /// for a frame that walked no static pass to band them.
    pub fn copy_bands(&mut self, old: &Self, diff: &SubtreeDiff) {
        for run in &diff.matched {
            let old = &old.0[run.old..run.old + run.len];
            let new = &mut self.0[run.new..run.new + run.len];
            for (new, old) in new.iter_mut().zip(old) {
                new.band = old.band;
            }
        }
    }
}

/// Nodes of two trees that sit at the same place in each and paint alike,
/// `len` of them from `old` and `new` in preorder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Matched {
    pub old: usize,
    pub new: usize,
    pub len: usize,
}

/// What changed between two frames' trees.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SubtreeDiff {
    /// Where the static layers of the two frames can differ.
    pub damage: Vec<Rect>,
    /// The nodes whose paint the damage leaves out.
    pub matched: Vec<Matched>,
}

/// Compare two frames' trees node by node, by position among their siblings.
///
/// A subtree whose hashes and geometry both held is skipped.
/// A node whose own bytes changed damages its whole subtree in both trees,
/// and one that only moved damages its own ink in both and is descended into.
/// A parent's own bytes carry its child count,
/// so an inserted or removed child damages the parent's whole subtree:
/// more damage than the change needs, never a wrong frame.
/// A tree with no nodes against one with some damages all of the other.
#[must_use]
pub fn diff(old: &LayerNodes, new: &LayerNodes) -> SubtreeDiff {
    let mut diff = SubtreeDiff::default();
    match (old.0.first(), new.0.first()) {
        (Some(_), Some(_)) => diff_node(old, new, 0, 0, &mut diff),
        (old_root, new_root) => diff.damage.extend(
            old_root
                .and_then(|root| root.subtree_ink)
                .into_iter()
                .chain(new_root.and_then(|root| root.subtree_ink)),
        ),
    }
    diff
}

fn diff_node(old: &LayerNodes, new: &LayerNodes, o: usize, n: usize, diff: &mut SubtreeDiff) {
    let (a, b) = (&old.0[o], &new.0[n]);
    if a.subtree == b.subtree && a.geometry == b.geometry && a.subtree_len == b.subtree_len {
        diff.matched.push(Matched {
            old: o,
            new: n,
            len: a.subtree_len,
        });
        return;
    }
    let (old_children, new_children) = (old.children(o), new.children(n));
    if a.own != b.own || a.atomic || b.atomic || old_children.count() != new_children.count() {
        diff.damage
            .extend(a.subtree_ink.into_iter().chain(b.subtree_ink));
        return;
    }
    if a.rect == b.rect && a.ink == b.ink {
        diff.matched.push(Matched {
            old: o,
            new: n,
            len: 1,
        });
    } else {
        diff.damage.extend(a.ink.into_iter().chain(b.ink));
    }
    for (o, n) in old.children(o).zip(new.children(n)) {
        diff_node(old, new, o, n, diff);
    }
}

/// The share of the surface past which the layer is captured whole rather than patched.
///
/// A chosen limit, not a measured break-even:
/// past it, a patch re-records most of what a capture would.
pub const PATCH_MAX_FRACTION: f32 = 0.5;

/// How many rects a patch walks the tree for before the layer is captured whole instead.
///
/// A chosen limit, not a measured break-even: each rect is a walk of the tree of its own.
pub const MAX_PATCH_RECTS: usize = 4;

/// How much larger than two patch rects apart their merged rect may be.
///
/// Each rect costs a walk of the tree, so merging is allowed to add a little area.
const PATCH_MERGE_TOLERANCE: f32 = 1.5;

/// The rects a frame re-records in the layer for `damage` on a `width`×`height` surface,
/// snapped out to whole pixels and merged, or `None` when re-recording all of it is cheaper.
#[must_use]
pub fn patch_rects(damage: &[Rect], width: f32, height: f32) -> Option<Vec<Rect>> {
    bounded_rects(
        damage,
        (width, height),
        PATCH_MERGE_TOLERANCE,
        MAX_PATCH_RECTS,
        PATCH_MAX_FRACTION,
    )
}

/// The rects a frame over a kept target repaints for `changed`, snapped out to whole pixels
/// and merged at a blit's tolerance, or `None` when they cover so much
/// that repainting the whole target is cheaper.
/// Each costs a scissored blit rather than a walk, so there is no limit on how many,
/// and they give up where a replay's damage does.
#[must_use]
pub fn presented_rects(changed: &[Rect], width: f32, height: f32) -> Option<Vec<Rect>> {
    bounded_rects(
        changed,
        (width, height),
        crate::repaint::DAMAGE_MERGE_TOLERANCE,
        usize::MAX,
        crate::repaint::damage_max_fraction(),
    )
}

/// `damage` snapped to whole pixels and merged at `tolerance`,
/// or `None` past `max_rects` of them or `max_fraction` of the surface.
fn bounded_rects(
    damage: &[Rect],
    (width, height): (f32, f32),
    tolerance: f32,
    max_rects: usize,
    max_fraction: f32,
) -> Option<Vec<Rect>> {
    let surface = Rect::new(0.0, 0.0, width, height);
    let rects = damage
        .iter()
        .filter_map(|rect| surface.intersection(snap_out(*rect)))
        .collect::<Vec<_>>()
        .coalesce_near(tolerance, 1.0);
    let area: f32 = rects.iter().map(Rect::area).sum();
    (rects.len() <= max_rects && area <= max_fraction * surface.area()).then_some(rects)
}

/// `rect` grown out to the whole-pixel grid, so a scissor and a clear cover the same pixels.
fn snap_out(rect: Rect) -> Rect {
    let (x, y) = (rect.x.floor(), rect.y.floor());
    Rect::new(x, y, rect.right().ceil() - x, rect.bottom().ceil() - y)
}

#[cfg(test)]
mod tests;
