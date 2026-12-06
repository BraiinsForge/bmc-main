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

//! Layout pieces the components share: the host lays out their words,
//! and canvases laid over a control draw what only a canvas can.

use bmc_ui::{
    Color, Draw, Node, PropsData, Span, SvgId, TextOverflow, TextStyle, canvas, props, touchable,
};

use crate::paint::glyph;

/// Props that lay a node over the whole of its parent, out of the flow.
pub(crate) fn over_the_whole() -> PropsData {
    props!(inset_top: 0.0, inset_right: 0.0, inset_bottom: 0.0, inset_left: 0.0)
}

/// Empty space `width` across in a row:
/// a sized canvas, which the host never shrinks as it would a column.
pub(crate) fn space(width: f32) -> Node {
    canvas(props!(width: width), [])
}

/// One line of text that ends in "…" rather than wrapping.
pub(crate) fn line(mut style: TextStyle, spans: Vec<Span>) -> Node {
    style.text_overflow = TextOverflow::Ellipsis;
    Node::Paragraph {
        props: PropsData::default(),
        base_style: style,
        spans,
    }
}

/// `icon` in a square canvas `size` across, drawn in `color`.
pub(crate) fn icon_slot(icon: Option<SvgId>, size: f32, color: Color) -> Node {
    canvas(
        props!(width: size, height: size),
        [glyph(icon, (size / 2.0, size / 2.0), size, color)],
    )
}

/// The whole of a control, answering to `key`.
pub(crate) fn hit_area(key: &str) -> Node {
    touchable(key, over_the_whole(), Vec::<Draw>::new())
}
