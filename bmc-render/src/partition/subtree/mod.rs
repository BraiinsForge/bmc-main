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
//! Each node's static and dynamic bytes hash apart:
//! a static change is re-rendered in the layer,
//! a dynamic one only repainted over a kept target.

use std::hash::{BuildHasher, Hasher};
use std::ops::Range;

use bmc_ui::NodeSpan;

use super::{StaticBytesKey, hash_segment};
use crate::tree::Node;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeHash {
    /// The node's own static bytes, its children's left out.
    pub own: u64,
    /// The node's own dynamic bytes.
    pub dynamic: u64,
    /// The node's own bytes and its children's subtree hashes, in order.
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
/// its `dynamic_ranges` apart from the rest.
#[must_use]
pub fn node_hashes(data: &[u8], spans: &[NodeSpan], dynamic_ranges: &[Range<usize>]) -> NodeHashes {
    let mut hashes = vec![
        NodeHash {
            own: 0,
            dynamic: 0,
            subtree: 0,
            subtree_len: 0,
        };
        spans.len()
    ];
    // Children follow their parent, so walking backwards finds them hashed.
    for index in (0..spans.len()).rev() {
        let span = &spans[index];
        let mut own = OwnHashers {
            fixed: new_hasher(),
            dynamic: new_hasher(),
        };
        let mut subtree = new_hasher();
        let mut start = span.bytes.start;
        let mut child_count = 0_usize;
        for child in children(spans, index, |span| span.subtree_len) {
            let child_bytes = &spans[child].bytes;
            own.segment(data, start..child_bytes.start, dynamic_ranges);
            start = child_bytes.end;
            subtree.write_u64(hashes[child].subtree);
            child_count += 1;
        }
        own.segment(data, start..span.bytes.end, dynamic_ranges);
        let (own, dynamic) = (own.fixed.finish(), own.dynamic.finish());
        subtree.write_u64(own);
        subtree.write_u64(dynamic);
        subtree.write_usize(child_count);
        hashes[index] = NodeHash {
            own,
            dynamic,
            subtree: subtree.finish(),
            subtree_len: span.subtree_len,
        };
    }
    NodeHashes(hashes)
}

/// A node's own bytes, hashed into its static and its dynamic half.
struct OwnHashers<H> {
    fixed: H,
    dynamic: H,
}

impl<H: Hasher> OwnHashers<H> {
    /// Hash `data[bytes]`, the parts inside the sorted, disjoint `dynamic_ranges` apart.
    fn segment(&mut self, data: &[u8], bytes: Range<usize>, dynamic_ranges: &[Range<usize>]) {
        let first = dynamic_ranges.partition_point(|range| range.end <= bytes.start);
        let mut start = bytes.start;
        for range in dynamic_ranges[first..]
            .iter()
            .take_while(|range| range.start < bytes.end)
        {
            let (from, to) = (range.start.max(start), range.end.min(bytes.end));
            hash_segment(&data[start..from], &mut self.fixed);
            hash_segment(&data[from..to], &mut self.dynamic);
            start = to;
        }
        hash_segment(&data[start..bytes.end], &mut self.fixed);
    }
}

fn new_hasher() -> impl Hasher {
    foldhash::fast::FixedState::with_seed(0).build_hasher()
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

/// What keying a tree built on the host gives: its static half's key and every node's hashes.
#[derive(Debug, Clone)]
pub struct HostTreeKey {
    pub static_bytes: StaticBytesKey,
    pub nodes: NodeHashes,
}

/// Key a tree built on the host, as [`super::tree_static_key`] does, and hash each of its nodes.
///
/// Fails for a tree the wire format cannot carry or the decoder refuses.
pub fn host_tree_key(node: &Node) -> anyhow::Result<HostTreeKey> {
    let bytes = bmc_ui::try_encode(node)?;
    let decoded = bmc_ui::decode(&bytes)?;
    let data = &bytes[..decoded.consumed];
    Ok(HostTreeKey {
        static_bytes: super::static_bytes_key(data, &decoded.dynamic_ranges),
        nodes: node_hashes(data, &decoded.node_spans, &decoded.dynamic_ranges),
    })
}

#[cfg(test)]
mod tests;
