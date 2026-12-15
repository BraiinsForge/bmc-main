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

//! A tile that opens a page: the toggle tile's layout, outlined rather than filled,
//! with a chevron at its right end.

use bmc_ui::{
    CrossAlign, Draw, Interpolation, Node, PathPaint, Span, SvgId, canvas, col, props, row,
};

use crate::layout::{hit_area, icon_slot, line, over_the_whole, space};
use crate::motion::RippleSample;
use crate::paint::rounded_outline;
use crate::shape::{RADIUS_LARGE, Radii};
use crate::tile_body::TileBody;
use crate::toggle_tile::{HEIGHT, ICON_CENTRE_X, ICON_SIZE, LINE_GAP, TEXT_X};
use crate::{Theme, TypeRole};

const OUTLINE: f32 = 3.0;
const CHEVRON_SIZE: f32 = 24.0;
const CHEVRON_GAP: f32 = 16.0;
const END_PADDING: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavTile<'a> {
    pub icon: Option<SvgId>,
    pub chevron: Option<SvgId>,
    pub title: &'a str,
    /// `None` leaves the title alone, centred on the tile.
    pub supporting: Option<&'a str>,
    /// The press under the finger.
    pub ripple: Option<RippleSample>,
    pub key: &'a str,
    pub width: f32,
}

impl NavTile<'_> {
    #[must_use]
    pub fn view(&self, theme: &Theme) -> Node {
        let scheme = &theme.scheme;
        let text_width = self.width - TEXT_X - CHEVRON_GAP - CHEVRON_SIZE - END_PADDING;
        row(
            props!(width: self.width, height: HEIGHT, cross_align: CrossAlign::Center),
            [
                canvas(over_the_whole(), self.body(theme)),
                space(ICON_CENTRE_X - ICON_SIZE / 2.0),
                icon_slot(self.icon, ICON_SIZE, scheme.on_surface),
                space(TEXT_X - ICON_CENTRE_X - ICON_SIZE / 2.0),
                col(
                    props!(width: text_width, gap: LINE_GAP),
                    std::iter::once(line(
                        TypeRole::TITLE.style(scheme.on_surface),
                        vec![Span::plain(self.title)],
                    ))
                    .chain(self.supporting.map(|supporting| {
                        line(
                            TypeRole::CAPTION.style(scheme.on_surface_variant),
                            vec![Span::plain(supporting)],
                        )
                    })),
                ),
                space(CHEVRON_GAP),
                icon_slot(self.chevron, CHEVRON_SIZE, scheme.on_surface),
                space(END_PADDING),
                hit_area(self.key),
            ],
        )
    }

    /// The ripple, then the outline over its edge.
    fn body(&self, theme: &Theme) -> Vec<Draw> {
        let mut draws = TileBody {
            width: self.width,
            height: HEIGHT,
            radii: Radii::new(RADIUS_LARGE),
            fill: None,
            ripple: self.ripple,
            ring: None,
        }
        .draws(theme);
        let inset = OUTLINE / 2.0;
        draws.push(Draw::Path {
            points: rounded_outline(
                (inset, inset),
                self.width - OUTLINE,
                HEIGHT - OUTLINE,
                Radii::new(RADIUS_LARGE - inset),
            ),
            paint: PathPaint::Stroke {
                color: theme.scheme.outline_variant,
                width: OUTLINE,
                dash: None,
            },
            closed: true,
            interpolation: Interpolation::Linear,
        });
        draws
    }
}

#[cfg(test)]
mod tests {
    use bmc_ui::{Draw, PathPaint, interaction_keys};

    use super::NavTile;
    use crate::Theme;
    use crate::motion::RippleSample;
    use crate::test_support::{paragraphs, ripples};

    fn tile(ripple: Option<RippleSample>) -> NavTile<'static> {
        NavTile {
            icon: None,
            chevron: None,
            title: "Alarms",
            supporting: Some("2 set"),
            ripple,
            key: "alarms",
            width: 400.0,
        }
    }

    #[test]
    fn a_nav_tile_is_outlined_not_filled() {
        let draws = tile(None).body(&Theme::default());
        assert!(
            !draws
                .iter()
                .any(|draw| matches!(draw, Draw::Rect { .. } | Draw::Circle { .. })),
            "no fill"
        );
        assert!(draws.iter().any(|draw| matches!(
            draw,
            Draw::Path {
                paint: PathPaint::Stroke { .. },
                ..
            }
        )));
    }

    #[test]
    fn a_pressed_nav_tile_draws_its_outline_over_the_ripple() {
        let ripple = RippleSample {
            x: 380.0,
            y: 10.0,
            radius: 120.0,
            opacity: 1.0,
        };
        let draws = tile(Some(ripple)).body(&Theme::default());
        assert_eq!(ripples(&draws).len(), 1);
        assert!(
            matches!(
                draws.last(),
                Some(Draw::Path {
                    paint: PathPaint::Stroke { .. },
                    ..
                })
            ),
            "the outline covers the ripple's polygon edge"
        );
    }

    #[test]
    fn the_whole_nav_tile_answers_to_its_key() {
        let node = tile(None).view(&Theme::default());
        assert_eq!(interaction_keys(&node), ["alarms"]);
    }

    #[test]
    fn a_nav_tile_with_nothing_to_say_draws_its_title_alone() {
        let node = NavTile {
            supporting: None,
            ..tile(None)
        }
        .view(&Theme::default());
        let lines: Vec<String> = paragraphs(&node)
            .into_iter()
            .map(|(_, spans)| spans.iter().map(|span| span.text.as_str()).collect())
            .collect();
        assert_eq!(lines, ["Alarms"], "no empty line to push the title up");
    }
}
