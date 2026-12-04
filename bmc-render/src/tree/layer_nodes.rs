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

//! A laid-out tree's [`LayerNodes`]: each node's hashes, box and ink,
//! and the band the static walk paints it in.

use std::collections::HashMap;
use std::hash::Hasher;

use taffy::{NodeId, TaffyTree};

use super::Node;
use super::layout::NodeContext;
use super::paint::{SCROLLBAR_KEY_SUFFIX, paints_own_box};
use crate::interaction::Rect;
use crate::partition::subtree::{LayerNode, LayerNodes, NodeHashes};
use crate::partition::{Band, HostPaintState, seeded_hasher};
use crate::renderer::Renderer;

/// Slack on every side of a node's ink for femtovg's antialiasing fringe,
/// which lands past geometry drawn on the box's edge.
const INK_FRINGE: f32 = 1.0;

/// How far past its box, in font sizes, a paragraph's glyphs may reach at a line height of 1:
/// accents rise above the font's ascent, and an italic or outlined glyph overhangs its advance.
const TEXT_INK_SLACK: f32 = 0.5;

/// A frame's [`LayerNodes`], and which node each laid-out box paints, for the walk to band.
#[derive(Debug)]
pub(crate) struct LayerWalk {
    pub(crate) nodes: LayerNodes,
    /// The preorder index of the node each taffy node paints.
    preorder_of: HashMap<NodeId, usize>,
    /// During a patch's static walk, the part of the layer it repaints:
    /// a node whose ink misses it is left unpainted.
    pub(crate) clip: Option<Rect>,
}

impl LayerWalk {
    /// The table of `node`, laid out in `taffy` from `root`, hashed as `hashes`.
    /// `None` when the hashes describe another tree.
    pub(crate) fn build(
        node: &Node,
        hashes: &NodeHashes,
        taffy: &TaffyTree<NodeContext>,
        root: NodeId,
        renderer: &mut dyn Renderer,
        host: HostPaintState<'_>,
    ) -> Option<Self> {
        let mut builder = Builder {
            hashes,
            taffy,
            renderer,
            host,
            nodes: Vec::with_capacity(hashes.as_slice().len()),
            preorder_of: HashMap::with_capacity(hashes.as_slice().len()),
        };
        builder.node(node, Some(root), (0.0, 0.0))?;
        (builder.nodes.len() == hashes.as_slice().len()).then_some(Self {
            nodes: LayerNodes(builder.nodes),
            preorder_of: builder.preorder_of,
            clip: None,
        })
    }

    fn index(&self, id: NodeId) -> Option<usize> {
        self.preorder_of.get(&id).copied()
    }

    /// Whether a patch's walk leaves taffy node `id` unpainted, its ink missing the patch.
    pub(crate) fn culls(&self, id: NodeId) -> bool {
        self.clip.is_some_and(|clip| {
            self.index(id)
                .and_then(|index| self.nodes.0[index].ink)
                .is_none_or(|ink| !ink.overlaps(clip))
        })
    }

    /// Record that the static walk painted taffy node `id` in `band`.
    pub(crate) fn record_band(&mut self, id: NodeId, band: Option<Band>) {
        if let Some(index) = self.index(id) {
            self.nodes.0[index].band = band;
        }
    }
}

struct Builder<'a, 'r> {
    hashes: &'a NodeHashes,
    taffy: &'a TaffyTree<NodeContext>,
    renderer: &'r mut dyn Renderer,
    host: HostPaintState<'a>,
    nodes: Vec<LayerNode>,
    preorder_of: HashMap<NodeId, usize>,
}

impl Builder<'_, '_> {
    /// Add `node`, laid out as taffy node `id` under a parent at `origin`, and its subtree.
    fn node(&mut self, node: &Node, id: Option<NodeId>, origin: (f32, f32)) -> Option<usize> {
        let index = self.nodes.len();
        let hash = *self.hashes.as_slice().get(index)?;
        self.nodes.push(LayerNode {
            own: hash.own,
            subtree: hash.subtree,
            subtree_len: hash.subtree_len,
            rect: Rect::default(),
            ink: None,
            subtree_ink: None,
            geometry: 0,
            atomic: false,
            band: None,
        });
        match node {
            // Dimming takes no box of its own: its child's taffy node carries the factor.
            Node::Dimmed { child, .. } => {
                let child = self.node(child, id, origin)?;
                let child = self.nodes[child];
                let entry = &mut self.nodes[index];
                entry.rect = child.rect;
                entry.subtree_ink = child.subtree_ink;
                entry.subtree = mix(&[hash.subtree, child.subtree]);
                entry.geometry = mix(&[child.geometry]);
            }
            // Laid out as nothing, painted over everything by a later pass,
            // its body never laid out at all.
            Node::Modal { .. } => {
                for _ in 1..hash.subtree_len {
                    self.nodes.push(LayerNode {
                        subtree_len: 1,
                        ..self.nodes[index]
                    });
                }
                // Never in the layer, so no ink: a change inside it damages nothing there,
                // and the modal pass repaints it whole every frame.
                self.nodes[index].atomic = true;
            }
            Node::Column(..)
            | Node::Row(..)
            | Node::Center(..)
            | Node::Scroll { .. }
            | Node::Tag { .. }
            | Node::Paragraph { .. }
            | Node::Button { .. }
            | Node::Spacer { .. }
            | Node::Canvas { .. }
            | Node::Switcher { .. }
            | Node::Skeleton(_)
            | Node::Notification { .. }
            | Node::RelTime { .. }
            | Node::ProgressBar { .. } => self.laid_out(node, id?, index, origin)?,
        }
        Some(index)
    }

    fn laid_out(
        &mut self,
        node: &Node,
        id: NodeId,
        index: usize,
        (parent_x, parent_y): (f32, f32),
    ) -> Option<()> {
        let layout = self.taffy.layout(id).ok()?;
        let rect = Rect::new(
            parent_x + layout.location.x,
            parent_y + layout.location.y,
            layout.size.width,
            layout.size.height,
        );
        self.preorder_of.insert(id, index);
        let ink = self.own_ink(node, self.taffy.get_node_context(id), rect);

        let children: &[Node] = match node {
            Node::Column(_, children)
            | Node::Row(_, children)
            | Node::Center(_, children)
            | Node::Scroll { children, .. } => children,
            Node::Tag { content, .. } => std::slice::from_ref(&**content),
            Node::Paragraph { .. }
            | Node::Button { .. }
            | Node::Spacer { .. }
            | Node::Canvas { .. }
            | Node::Switcher { .. }
            | Node::Skeleton(_)
            | Node::Notification { .. }
            | Node::RelTime { .. }
            | Node::ProgressBar { .. }
            | Node::Modal { .. }
            | Node::Dimmed { .. } => &[],
        };
        let child_ids = self.taffy.children(id).ok()?;
        if child_ids.len() != children.len() {
            return None;
        }
        let salt = self.host_salt(node);
        let subtree_len = self.hashes.as_slice()[index].subtree_len;
        let mut subtree = node_hasher(subtree_len);
        subtree.write_u64(self.hashes.as_slice()[index].subtree);
        subtree.write_u64(salt);
        let mut geometry = node_hasher(subtree_len);
        geometry.write_u64(rect_bits(rect));
        geometry.write_u64(ink.map_or(0, rect_bits));
        let mut subtree_ink = ink;
        // Taffy places the children unscrolled; the walk paints them shifted by the offset.
        let children_origin = (rect.x, rect.y - self.scroll_offset(node));
        for (child, child_id) in children.iter().zip(child_ids) {
            let child = self.node(child, Some(child_id), children_origin)?;
            let child = &self.nodes[child];
            subtree.write_u64(child.subtree);
            geometry.write_u64(child.geometry);
            if let Some(child_ink) = child.subtree_ink {
                Rect::union_bounds(&mut subtree_ink, child_ink);
            }
        }
        let scroll = matches!(node, Node::Scroll { .. });
        let entry = &mut self.nodes[index];
        entry.own = mix(&[entry.own, salt]);
        entry.subtree = subtree.finish();
        entry.rect = rect;
        entry.ink = ink;
        // A scroll container clips its children to its box.
        entry.subtree_ink = if scroll { ink } else { subtree_ink };
        entry.geometry = geometry.finish();
        entry.atomic = scroll;
        Some(())
    }

    /// How far `node` is scrolled, zero for anything but a scroll container.
    fn scroll_offset(&self, node: &Node) -> f32 {
        let Node::Scroll { scroll_key, .. } = node else {
            return 0.0;
        };
        self.host
            .scroll_offsets
            .get(scroll_key)
            .map_or(0.0, |state| state.scroll_offset)
    }

    /// What `node` paints under that its bytes leave out:
    /// whether it is held down, or how far it is scrolled and whether its scrollbar is held.
    fn host_salt(&self, node: &Node) -> u64 {
        match node {
            Node::Button { id, .. } => u64::from(self.host.pressed_key == Some(id.as_str())),
            Node::Scroll { scroll_key, .. } => {
                let scrollbar_held = self
                    .host
                    .pressed_key
                    .and_then(|pressed| pressed.strip_suffix(SCROLLBAR_KEY_SUFFIX))
                    == Some(scroll_key.as_str());
                mix(&[
                    u64::from(self.scroll_offset(node).to_bits()),
                    u64::from(scrollbar_held),
                ])
            }
            Node::Column(..)
            | Node::Row(..)
            | Node::Center(..)
            | Node::Tag { .. }
            | Node::Paragraph { .. }
            | Node::Spacer { .. }
            | Node::Canvas { .. }
            | Node::Switcher { .. }
            | Node::Skeleton(_)
            | Node::Notification { .. }
            | Node::RelTime { .. }
            | Node::ProgressBar { .. }
            | Node::Modal { .. }
            | Node::Dimmed { .. } => 0,
        }
    }

    /// Where `node`'s own paint can land, laid out at `rect`.
    ///
    /// Everything but text stays inside its box:
    /// canvases, progress bars, scroll containers, tags, switchers and notifications clip to it,
    /// and borders stroke inside it.
    fn own_ink(&mut self, node: &Node, ctx: Option<&NodeContext>, rect: Rect) -> Option<Rect> {
        let ctx = ctx?;
        let boxed =
            paints_own_box(ctx) || !ctx.draws.is_empty() || matches!(node, Node::Scroll { .. });
        let text = ctx.paragraph.as_ref().map(|paragraph| {
            let style = &paragraph.base_style;
            #[expect(clippy::cast_precision_loss, reason = "font sizes are small")]
            let largest = paragraph
                .spans
                .iter()
                .filter_map(|span| span.size)
                .fold(style.size, u32::max) as f32;
            let slack = largest * TEXT_INK_SLACK + style.outline_width;
            let (width, height) =
                self.renderer
                    .measure_paragraph(style, &paragraph.spans, Some(rect.w));
            // Each line is centred in its box, so a line height under 1
            // pushes the glyphs out by half of what it takes from the font on either side.
            let tight = largest * (1.0 - style.line_height).max(0.0) / 2.0;
            // Overflow can run either way, as alignment places the lines.
            let reach_x = (width - rect.w).max(0.0) + slack;
            let reach_y = (height - rect.h).max(0.0) + slack + tight;
            rect.grow(reach_x, reach_y)
        });
        let ink = match (boxed, text) {
            (_, Some(text)) => Some(text),
            (true, None) => Some(rect),
            (false, None) => None,
        }?;
        Some(ink.grow(INK_FRINGE, INK_FRINGE))
    }
}

/// A hasher for a node's stream, which then takes its children's finished hashes.
///
/// foldhash's `finish` is the fold its sponge applies when full,
/// so a child whose stream matched the start of its parent's would cancel out of it.
/// Every descendant's `subtree_len` is smaller, so leading with it keeps them apart.
fn node_hasher(subtree_len: usize) -> impl Hasher {
    let mut hasher = seeded_hasher();
    // Not `write_usize`: its 32 bits on the Deck would change which words share a fold.
    hasher.write_u64(u64::try_from(subtree_len).expect("BUG: a node count fits u64"));
    hasher
}

fn rect_bits(rect: Rect) -> u64 {
    mix(&[
        rect.x.to_bits().into(),
        rect.y.to_bits().into(),
        rect.w.to_bits().into(),
        rect.h.to_bits().into(),
    ])
}

fn mix(parts: &[u64]) -> u64 {
    let mut hasher = seeded_hasher();
    for part in parts {
        hasher.write_u64(*part);
    }
    hasher.finish()
}
