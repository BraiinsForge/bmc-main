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

//! Portable view layer: every screen and fragment is a pub fn over plain
//! view data, so the storybook renders them natively on fixture data
//! and the wasm `render` export only assembles live state into the same structs.

pub mod big_chart;
pub mod fixtures;
pub mod icons;
pub mod overview;
pub mod parts;
pub mod plot;

#[cfg(test)]
mod tree {
    use bmc_wasm_sdk::{Draw, Node};

    /// The texts the tree's last canvas draws, the chart in every frame.
    pub fn chart_texts(node: &Node) -> Option<Vec<String>> {
        match node {
            Node::Column(_, children) | Node::Row(_, children) | Node::Center(_, children) => {
                children.iter().rev().find_map(chart_texts)
            }
            Node::Canvas { draws, .. } => Some(
                draws
                    .iter()
                    .filter_map(|draw| match draw {
                        Draw::Text { text, .. } => Some(text.clone()),
                        _ => None,
                    })
                    .collect(),
            ),
            _ => None,
        }
    }

    /// Every paragraph the tree would draw, in tree order;
    /// the chart's tick labels are canvas draws, not paragraphs.
    pub fn texts(node: &Node) -> Vec<String> {
        let mut out = Vec::new();
        collect_texts(node, &mut out);
        out
    }

    fn collect_texts(node: &Node, out: &mut Vec<String>) {
        match node {
            Node::Column(_, children) | Node::Row(_, children) | Node::Center(_, children) => {
                for child in children {
                    collect_texts(child, out);
                }
            }
            Node::Paragraph { spans, .. } => {
                out.push(spans.iter().map(|span| span.text.as_str()).collect());
            }
            _ => {}
        }
    }
}
