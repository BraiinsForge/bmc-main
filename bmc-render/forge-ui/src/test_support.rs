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

//! Reading back what a view built, for the components' tests.

use bmc_ui::{Color, Draw, Fill, Node, PathPaint, PropsData, Span, TextStyle};

use crate::Theme;

/// Every canvas in the tree, in drawing order.
pub(crate) fn canvases(node: &Node) -> Vec<(PropsData, Vec<Draw>)> {
    if let Node::Canvas { props, draws, .. } = node {
        return vec![(*props, draws.clone())];
    }
    children(node).iter().flat_map(canvases).collect()
}

/// Every paragraph in the tree, in reading order.
pub(crate) fn paragraphs(node: &Node) -> Vec<(TextStyle, Vec<Span>)> {
    if let Node::Paragraph {
        base_style, spans, ..
    } = node
    {
        return vec![(*base_style, spans.clone())];
    }
    children(node).iter().flat_map(paragraphs).collect()
}

/// How many corner masks the tree draws on the screen's surface.
pub(crate) fn mask_count(node: &Node) -> usize {
    mask_count_in(node, Theme::default().scheme.surface)
}

/// How many corner masks the tree draws in `color`.
pub(crate) fn mask_count_in(node: &Node, color: Color) -> usize {
    let fill = Fill::Solid(color);
    canvases(node)
        .iter()
        .flat_map(|(_, draws)| draws)
        .filter(|draw| matches!(draw, Draw::Path { paint: PathPaint::Fill(painted), .. } if *painted == fill))
        .count()
}

/// The press ripples among `draws`: polygons in the state layer's colour, at any opacity.
pub(crate) fn ripples(draws: &[Draw]) -> Vec<(Color, Vec<(f32, f32)>)> {
    let layer = Theme::default().scheme.state_layer();
    let rgb = |color: Color| (color.red(), color.green(), color.blue());
    draws
        .iter()
        .filter_map(|draw| {
            if let Draw::Path {
                points,
                paint: PathPaint::Fill(Fill::Solid(color)),
                ..
            } = draw
                && rgb(*color) == rgb(layer)
            {
                Some((*color, points.clone()))
            } else {
                None
            }
        })
        .collect()
}

/// Every press ripple in the tree.
pub(crate) fn ripples_in(node: &Node) -> Vec<(Color, Vec<(f32, f32)>)> {
    canvases(node)
        .iter()
        .flat_map(|(_, draws)| ripples(draws))
        .collect()
}

/// The props of every row in the tree, outermost first.
pub(crate) fn row_props(node: &Node) -> Vec<PropsData> {
    let mut found = Vec::new();
    if let Node::Row(props, _) = node {
        found.push(*props);
    }
    found.extend(children(node).iter().flat_map(row_props));
    found
}

/// The draws of the canvas answering to `key`.
pub(crate) fn draws_of<'n>(node: &'n Node, key: &str) -> Option<&'n [Draw]> {
    if let Node::Canvas {
        touch_key: Some(found),
        draws,
        ..
    } = node
        && found == key
    {
        return Some(draws);
    }
    children(node).iter().find_map(|child| draws_of(child, key))
}

fn children(node: &Node) -> &[Node] {
    match node {
        Node::Row(_, children)
        | Node::Column(_, children)
        | Node::Center(_, children)
        | Node::Scroll { children, .. }
        | Node::Modal { body: children, .. } => children,
        Node::Dimmed { child, .. } | Node::Tag { content: child, .. } => {
            std::slice::from_ref(child)
        }
        Node::Paragraph { .. }
        | Node::Spacer { .. }
        | Node::Canvas { .. }
        | Node::Button { .. }
        | Node::Switcher { .. }
        | Node::ProgressBar { .. }
        | Node::Notification { .. }
        | Node::RelTime { .. }
        | Node::Skeleton(_) => &[],
    }
}
