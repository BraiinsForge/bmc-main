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

//! Up and down arrows hugging the page number, in a column beside a paged list,
//! centred on it so they read as one control.

use bmc_ui::{CrossAlign, Justify, Node, SvgId, col, props, text};

use crate::motion::RippleSample;
use crate::state::Availability;
use crate::{IconButton, Theme, TypeRole};

pub const WIDTH: f32 = 64.0;
const BUTTON_SIZE: f32 = 56.0;
/// Between an arrow and the page number, so each arrow's centre sits 54 px from the number's.
const GAP: f32 = 10.0;

/// One of the pager's arrows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PagerArrow<'a> {
    pub icon: Option<SvgId>,
    /// The press under the finger. An arrow with nowhere to go shows none.
    pub ripple: Option<RippleSample>,
    pub key: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pager<'a> {
    /// The page shown, counted from 0.
    pub page: usize,
    pub count: usize,
    /// The page's number as the user reads it, already localised, such as "2/3".
    pub label: &'a str,
    pub up: PagerArrow<'a>,
    pub down: PagerArrow<'a>,
    /// The paged list's height, which the pager centres itself on.
    pub height: f32,
}

impl Pager<'_> {
    /// The pager, or `None` while everything fits on one page, so the list can take its column.
    #[must_use]
    pub fn view(&self, theme: &Theme) -> Option<Node> {
        if self.count <= 1 {
            return None;
        }
        let page = self.page.min(self.count - 1);
        let arrow = |arrow: PagerArrow<'_>, can_go: bool| {
            IconButton {
                icon: arrow.icon,
                availability: if can_go {
                    Availability::Enabled
                } else {
                    Availability::Disabled
                },
                ripple: arrow.ripple,
                key: arrow.key,
            }
            .view_at(theme, BUTTON_SIZE)
        };
        Some(col(
            props!(
                width: WIDTH,
                height: self.height,
                gap: GAP,
                cross_align: CrossAlign::Center,
                justify_content: Justify::Center,
            ),
            [
                arrow(self.up, page > 0),
                text(
                    self.label,
                    TypeRole::BODY_SMALL.style(theme.scheme.on_surface_variant),
                ),
                arrow(self.down, page + 1 < self.count),
            ],
        ))
    }
}

#[cfg(test)]
mod tests {
    use bmc_ui::{Draw, Fill, Node};

    use super::{Pager, PagerArrow};
    use crate::Theme;
    use crate::test_support::{canvases, paragraphs};

    fn pager(page: usize, count: usize) -> Pager<'static> {
        let arrow = |key| PagerArrow {
            icon: None,
            ripple: None,
            key,
        };
        Pager {
            page,
            count,
            label: "",
            up: arrow("up"),
            down: arrow("down"),
            height: 368.0,
        }
    }

    /// Whether each arrow, up then down, is drawn in the enabled button's fill.
    fn arrows_enabled(node: &Node) -> Vec<bool> {
        let enabled_fill = Theme::default().scheme.surface_container_highest;
        canvases(node)
            .into_iter()
            .map(|(_, draws)| {
                draws.iter().any(|draw| {
                    matches!(draw, Draw::Circle { fill: Fill::Solid(color), .. } if *color == enabled_fill)
                })
            })
            .collect()
    }

    fn view(pager: Pager<'_>) -> Node {
        pager
            .view(&Theme::default())
            .expect("BUG: more than one page shows a pager")
    }

    #[test]
    fn a_single_page_hides_the_pager() {
        assert!(pager(0, 1).view(&Theme::default()).is_none());
    }

    #[test]
    fn the_first_page_cannot_go_up() {
        assert_eq!(arrows_enabled(&view(pager(0, 3))), [false, true]);
    }

    #[test]
    fn a_middle_page_goes_both_ways() {
        assert_eq!(arrows_enabled(&view(pager(1, 3))), [true, true]);
    }

    #[test]
    fn the_last_page_cannot_go_down() {
        assert_eq!(arrows_enabled(&view(pager(2, 3))), [true, false]);
    }

    #[test]
    fn the_pager_shows_the_callers_label() {
        let labelled = Pager {
            label: "2/3",
            ..pager(1, 3)
        };
        let texts: Vec<String> = paragraphs(&view(labelled))
            .into_iter()
            .flat_map(|(_, spans)| spans.into_iter().map(|span| span.text))
            .collect();
        assert_eq!(texts, ["2/3"]);
    }
}
