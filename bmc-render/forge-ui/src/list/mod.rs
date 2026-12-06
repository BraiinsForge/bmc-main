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

//! Grouped list rows: rows a little apart, rounded large at the group's ends
//! and small where they meet, with no separator lines.

use bmc_ui::{Color, CrossAlign, Draw, Node, Span, SvgId, canvas, col, props, row};

use crate::layout::{hit_area, icon_slot, line, over_the_whole, space};
use crate::motion::RippleSample;
use crate::shape::Radii;
use crate::shape::{RADIUS_LARGE, RADIUS_SMALL};
use crate::spacing::ROW_GAP;
use crate::state::Availability;
use crate::tile_body::TileBody;
use crate::{Switch, Theme, TypeRole};

const PADDING: f32 = 24.0;
const ICON_SIZE: f32 = 24.0;
const ICON_GAP: f32 = 16.0;
/// Between the words and whatever ends the row.
const WORDS_GAP: f32 = 16.0;
/// Between a row's value and its chevron.
const TRAILING_GAP: f32 = 8.0;

/// What a row shows at its right end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trailing<'a> {
    None,
    /// A switch with a key of its own, so the row can do something else under a tap.
    Switch(Switch<'a>),
    /// A row that opens a page: its current value, if it has one, then a chevron.
    Navigate {
        value: Option<&'a str>,
        chevron: Option<SvgId>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ListRow<'a> {
    /// `None` for a row of text alone.
    pub icon: Option<SvgId>,
    pub title: &'a str,
    /// A second line under the title.
    pub supporting: Option<&'a str>,
    pub trailing: Trailing<'a>,
    pub availability: Availability,
    /// The press under the finger. A disabled row shows none.
    pub ripple: Option<RippleSample>,
    pub key: &'a str,
    pub height: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ListGroup<'a> {
    pub rows: Vec<ListRow<'a>>,
    pub width: f32,
}

impl ListGroup<'_> {
    #[must_use]
    pub fn view(&self, theme: &Theme) -> Node {
        let last = self.rows.len().saturating_sub(1);
        col(
            props!(width: self.width, gap: ROW_GAP),
            self.rows.iter().enumerate().map(|(index, list_row)| {
                let radii = Radii {
                    top: if index == 0 {
                        RADIUS_LARGE
                    } else {
                        RADIUS_SMALL
                    },
                    bottom: if index == last {
                        RADIUS_LARGE
                    } else {
                        RADIUS_SMALL
                    },
                };
                list_row.view(theme, self.width, radii)
            }),
        )
    }
}

impl ListRow<'_> {
    fn view(&self, theme: &Theme, width: f32, radii: Radii) -> Node {
        let mut children = vec![
            canvas(over_the_whole(), self.body(theme, width, radii)),
            hit_area(self.key),
            space(PADDING),
        ];
        if let Some(icon) = self.icon {
            children.push(icon_slot(
                Some(icon),
                ICON_SIZE,
                self.color(theme, theme.scheme.on_surface),
            ));
            children.push(space(ICON_GAP));
        }
        children.push(self.words(theme));
        if self.trailing != Trailing::None {
            children.push(space(WORDS_GAP));
        }
        children.extend(self.trailing(theme));
        children.push(space(PADDING));
        row(
            props!(width: width, height: self.height, cross_align: CrossAlign::Center),
            children,
        )
    }

    fn body(&self, theme: &Theme, width: f32, radii: Radii) -> Vec<Draw> {
        TileBody {
            width,
            height: self.height,
            radii,
            fill: Some(self.color(theme, theme.scheme.surface_container_low)),
            ripple: self
                .ripple
                .filter(|_| self.availability == Availability::Enabled),
            ring: None,
        }
        .draws(theme)
    }

    fn words(&self, theme: &Theme) -> Node {
        let mut lines = vec![line(
            TypeRole::BODY.style(self.color(theme, theme.scheme.on_surface)),
            vec![Span::plain(self.title)],
        )];
        if let Some(supporting) = self.supporting {
            lines.push(line(
                TypeRole::BODY_SMALL.style(self.color(theme, theme.scheme.on_surface_variant)),
                vec![Span::plain(supporting)],
            ));
        }
        col(props!(flex: 1), lines)
    }

    fn trailing(&self, theme: &Theme) -> Vec<Node> {
        match self.trailing {
            Trailing::None => Vec::new(),
            Trailing::Switch(switch) => vec![switch.view(theme)],
            Trailing::Navigate { value, chevron } => {
                let secondary = self.color(theme, theme.scheme.on_surface_variant);
                let mut nodes = Vec::new();
                if let Some(value) = value {
                    nodes.push(line(
                        TypeRole::BODY_SMALL.style(secondary),
                        vec![Span::plain(value)],
                    ));
                    nodes.push(space(TRAILING_GAP));
                }
                nodes.push(icon_slot(chevron, ICON_SIZE, secondary));
                nodes
            }
        }
    }

    fn color(&self, theme: &Theme, color: Color) -> Color {
        self.availability.paint(&theme.scheme, color)
    }
}

#[cfg(test)]
mod tests;
