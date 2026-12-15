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

//! An entry of a category column: an icon, a title and a one-line summary.
//! The selected one sits on the accent's selection tint, its icon in the accent's light tone
//! and its title in bold, as Material 3's navigation indicator marks a destination.

use bmc_ui::{CrossAlign, Draw, Node, Span, SvgId, canvas, col, props, row};

use crate::layout::{hit_area, icon_slot, line, over_the_whole, space};
use crate::motion::RippleSample;
use crate::shape::Radii;
use crate::shape::pill;
use crate::tile_body::TileBody;
use crate::{Theme, TypeRole};

pub const WIDTH: f32 = 288.0;
pub const HEIGHT: f32 = 68.0;
const ICON_SIZE: f32 = 30.0;
const ICON_CENTRE_X: f32 = 44.0;
const TEXT_X: f32 = 88.0;
const END_PADDING: f32 = 20.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Selection {
    #[default]
    Unselected,
    Selected,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CategoryItem<'a> {
    pub icon: Option<SvgId>,
    pub title: &'a str,
    /// `None` leaves the title alone, centred on the item.
    pub supporting: Option<&'a str>,
    pub selection: Selection,
    /// The press under the finger.
    pub ripple: Option<RippleSample>,
    pub key: &'a str,
}

impl CategoryItem<'_> {
    #[must_use]
    pub fn view(&self, theme: &Theme) -> Node {
        let scheme = &theme.scheme;
        let (icon_color, title_color, summary_color, title_role) = match self.selection {
            Selection::Selected => (
                theme.accent.primary,
                scheme.on_surface,
                scheme.on_surface_variant,
                TypeRole::TITLE,
            ),
            Selection::Unselected => (
                scheme.on_surface_variant,
                scheme.on_surface_variant,
                scheme.outline,
                TypeRole::BODY,
            ),
        };
        let title_style = title_role.style(title_color);
        row(
            props!(width: WIDTH, height: HEIGHT, cross_align: CrossAlign::Center),
            [
                canvas(over_the_whole(), self.body(theme)),
                space(ICON_CENTRE_X - ICON_SIZE / 2.0),
                icon_slot(self.icon, ICON_SIZE, icon_color),
                space(TEXT_X - ICON_CENTRE_X - ICON_SIZE / 2.0),
                col(
                    props!(width: WIDTH - TEXT_X - END_PADDING),
                    std::iter::once(line(title_style, vec![Span::plain(self.title)])).chain(
                        self.supporting.map(|supporting| {
                            line(
                                TypeRole::CAPTION_SMALL.style(summary_color),
                                vec![Span::plain(supporting)],
                            )
                        }),
                    ),
                ),
                hit_area(self.key),
            ],
        )
    }

    fn body(&self, theme: &Theme) -> Vec<Draw> {
        TileBody {
            width: WIDTH,
            height: HEIGHT,
            radii: Radii::new(pill(HEIGHT)),
            fill: (self.selection == Selection::Selected)
                .then(|| theme.accent.selection_tint(&theme.scheme)),
            ripple: self.ripple,
            ring: None,
        }
        .draws(theme)
    }
}

#[cfg(test)]
mod tests {
    use bmc_ui::{Draw, Fill, FontWeight, interaction_keys};

    use super::{CategoryItem, Selection};
    use crate::Theme;
    use crate::test_support::{canvases, paragraphs};

    fn item(selection: Selection) -> CategoryItem<'static> {
        CategoryItem {
            icon: None,
            title: "Alarms",
            supporting: Some("2 set"),
            selection,
            ripple: None,
            key: "alarms",
        }
    }

    fn has_pill(selection: Selection) -> bool {
        item(selection)
            .body(&Theme::default())
            .iter()
            .any(|draw| matches!(draw, Draw::Rect { .. } | Draw::Circle { .. }))
    }

    fn title_weight(selection: Selection) -> FontWeight {
        let node = item(selection).view(&Theme::default());
        paragraphs(&node)
            .first()
            .expect("BUG: an item has a title")
            .0
            .weight
    }

    #[test]
    fn the_selected_item_sits_on_a_pill() {
        assert!(has_pill(Selection::Selected));
    }

    #[test]
    fn the_selected_item_carries_the_accent_on_its_pill_and_icon() {
        let theme = Theme::default();
        let node = item(Selection::Selected).view(&theme);
        let draws: Vec<Draw> = canvases(&node)
            .into_iter()
            .flat_map(|(_, draws)| draws)
            .collect();
        let tint = Fill::Solid(theme.accent.selection_tint(&theme.scheme));
        assert!(
            draws
                .iter()
                .any(|draw| matches!(draw, Draw::Rect { fill, .. } if *fill == tint)),
            "the pill is the selection tint"
        );
        assert!(
            draws.iter().any(
                |draw| matches!(draw, Draw::Svg { color, .. } if *color == theme.accent.primary)
            ),
            "the icon is the accent's light tone"
        );
    }

    #[test]
    fn an_unselected_item_has_no_pill() {
        assert!(!has_pill(Selection::Unselected));
    }

    #[test]
    fn only_the_selected_title_is_bold() {
        assert_eq!(title_weight(Selection::Selected), FontWeight::BOLD);
        assert_eq!(title_weight(Selection::Unselected), FontWeight::REGULAR);
    }

    #[test]
    fn an_item_with_nothing_to_say_draws_its_title_alone() {
        let node = CategoryItem {
            supporting: None,
            ..item(Selection::Unselected)
        }
        .view(&Theme::default());
        let lines: Vec<String> = paragraphs(&node)
            .into_iter()
            .map(|(_, spans)| spans.iter().map(|span| span.text.as_str()).collect())
            .collect();
        assert_eq!(lines, ["Alarms"], "no empty line to push the title up");
    }

    #[test]
    fn the_whole_item_answers_to_its_key() {
        let node = item(Selection::Unselected).view(&Theme::default());
        assert_eq!(interaction_keys(&node), ["alarms"]);
    }
}
