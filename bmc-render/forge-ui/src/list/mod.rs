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

use bmc_ui::{Color, CrossAlign, Draw, Node, Span, SvgId, TextAlign, canvas, col, props, row};

use crate::layout::{hit_area, icon_slot, line, over_the_whole, space};
use crate::motion::RippleSample;
use crate::paint::rounded_rect;
use crate::shape::{RADIUS_LARGE, RADIUS_SMALL, Radii};
use crate::spacing::ROW_GAP;
use crate::state::{Availability, Toggle};
use crate::switch::{HEIGHT as SWITCH_HEIGHT, WIDTH as SWITCH_WIDTH};
use crate::tile_body::TileBody;
use crate::{Switch, Theme, TypeRole};

const PADDING: f32 = 24.0;
const ICON_SIZE: f32 = 24.0;
const ICON_GAP: f32 = 16.0;
/// Between the words and whatever ends the row.
const WORDS_GAP: f32 = 16.0;
/// Between a row's value and its chevron.
const TRAILING_GAP: f32 = 8.0;
const TITLE_BAR_HEIGHT: f32 = 22.0;
const SUPPORTING_BAR_HEIGHT: f32 = 16.0;
/// Between a two-line row's bars and its middle.
const BAR_GAP: f32 = 4.0;
/// The share of the words' room a title bar takes.
const TITLE_BAR_SHARE: f32 = 0.6;
/// The share of the title bar a supporting bar takes.
const SUPPORTING_BAR_SHARE: f32 = 0.7;
const TITLE_BAR_MAX: f32 = 300.0;
/// A value's bar, as long as a short value.
const VALUE_BAR: f32 = 80.0;

/// A row of one line, its title.
pub const ONE_LINE_HEIGHT: f32 = 64.0;
/// A row of two lines, its title and a supporting line.
pub const TWO_LINE_HEIGHT: f32 = 88.0;

/// Whether a row shows its content, or bars in its place while its data has not arrived.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RowForm {
    #[default]
    Content,
    /// Static bars where the words and the trailing control would be.
    /// Nothing moves and nothing answers a touch; the caller decides when to show it.
    Skeleton,
}

/// What a row shows at its right end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trailing<'a> {
    None,
    /// A switch with a key of its own, so the row can do something else under a tap.
    /// It is as available as its row.
    Switch {
        state: Toggle,
        key: &'a str,
    },
    /// A value the row only shows, such as an IP address.
    Value(&'a str),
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
    pub form: RowForm,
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
    /// One line or two, from whether the row has a supporting line.
    #[must_use]
    pub fn height(&self) -> f32 {
        if self.supporting.is_some() {
            TWO_LINE_HEIGHT
        } else {
            ONE_LINE_HEIGHT
        }
    }

    fn view(&self, theme: &Theme, width: f32, radii: Radii) -> Node {
        if self.form == RowForm::Skeleton {
            return canvas(
                props!(width: width, height: self.height()),
                self.skeleton(theme, width, radii),
            );
        }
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
            props!(width: width, height: self.height(), cross_align: CrossAlign::Center),
            children,
        )
    }

    fn body(&self, theme: &Theme, width: f32, radii: Radii) -> Vec<Draw> {
        TileBody {
            width,
            height: self.height(),
            radii,
            fill: Some(self.color(theme, theme.scheme.surface_container_low)),
            ripple: self
                .ripple
                .filter(|_| self.availability == Availability::Enabled),
            ring: None,
        }
        .draws(theme)
    }

    /// The body with bars where the icon, the words and the trailing control would be.
    fn skeleton(&self, theme: &Theme, width: f32, radii: Radii) -> Vec<Draw> {
        let scheme = &theme.scheme;
        let mut draws = rounded_rect(
            0.0,
            0.0,
            width,
            self.height(),
            radii,
            scheme.surface_container_low,
        );
        let mut bar = |left: f32, top: f32, bar_width: f32, bar_height: f32, radius: f32| {
            draws.extend(rounded_rect(
                left,
                top,
                bar_width,
                bar_height,
                Radii::all(radius),
                scheme.surface_container_highest,
            ));
        };
        let middle = self.height() / 2.0;
        let mut words_left = PADDING;
        if self.icon.is_some() {
            bar(
                words_left,
                middle - ICON_SIZE / 2.0,
                ICON_SIZE,
                ICON_SIZE,
                ICON_SIZE / 2.0,
            );
            words_left += ICON_SIZE + ICON_GAP;
        }
        let right = width - PADDING;
        let text_bar = match self.trailing {
            Trailing::Value(_) => Some(VALUE_BAR),
            Trailing::Navigate { value: Some(_), .. } => Some(VALUE_BAR + TRAILING_GAP + ICON_SIZE),
            Trailing::Navigate { value: None, .. } => Some(ICON_SIZE),
            Trailing::None | Trailing::Switch { .. } => None,
        };
        let words_right = if let Trailing::Switch { .. } = self.trailing {
            let radius = SWITCH_HEIGHT / 2.0;
            bar(
                right - SWITCH_WIDTH,
                middle - radius,
                SWITCH_WIDTH,
                SWITCH_HEIGHT,
                radius,
            );
            right - SWITCH_WIDTH - WORDS_GAP
        } else if let Some(bar_width) = text_bar {
            bar(
                right - bar_width,
                middle - TITLE_BAR_HEIGHT / 2.0,
                bar_width,
                TITLE_BAR_HEIGHT,
                RADIUS_SMALL,
            );
            right - bar_width - WORDS_GAP
        } else {
            right
        };
        let title_width = ((words_right - words_left) * TITLE_BAR_SHARE).min(TITLE_BAR_MAX);
        if self.supporting.is_some() {
            bar(
                words_left,
                middle - BAR_GAP - TITLE_BAR_HEIGHT,
                title_width,
                TITLE_BAR_HEIGHT,
                RADIUS_SMALL,
            );
            bar(
                words_left,
                middle + BAR_GAP,
                title_width * SUPPORTING_BAR_SHARE,
                SUPPORTING_BAR_HEIGHT,
                RADIUS_SMALL,
            );
        } else {
            bar(
                words_left,
                middle - TITLE_BAR_HEIGHT / 2.0,
                title_width,
                TITLE_BAR_HEIGHT,
                RADIUS_SMALL,
            );
        }
        draws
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
        // Beside a value the title keeps its whole width, and the value takes what it leaves:
        // the title is ours, the value can be any length, such as a network's name.
        let shows_value = matches!(
            self.trailing,
            Trailing::Value(_) | Trailing::Navigate { value: Some(_), .. }
        );
        let props = if shows_value {
            props!()
        } else {
            props!(flex: 1)
        };
        col(props, lines)
    }

    fn trailing(&self, theme: &Theme) -> Vec<Node> {
        match self.trailing {
            Trailing::None => Vec::new(),
            Trailing::Switch { state, key } => vec![
                Switch {
                    state,
                    availability: self.availability,
                    key,
                }
                .view(theme),
            ],
            Trailing::Value(value) => vec![self.value(theme, value)],
            Trailing::Navigate { value, chevron } => {
                let mut nodes: Vec<Node> = value
                    .map(|value| self.value(theme, value))
                    .into_iter()
                    .collect();
                if value.is_some() {
                    nodes.push(space(TRAILING_GAP));
                }
                nodes.push(icon_slot(
                    chevron,
                    ICON_SIZE,
                    self.color(theme, theme.scheme.on_surface_variant),
                ));
                nodes
            }
        }
    }

    fn value(&self, theme: &Theme, value: &str) -> Node {
        let mut style =
            TypeRole::BODY_SMALL.style(self.color(theme, theme.scheme.on_surface_variant));
        style.align = TextAlign::Right;
        col(props!(flex: 1), [line(style, vec![Span::plain(value)])])
    }

    fn color(&self, theme: &Theme, color: Color) -> Color {
        self.availability.paint(&theme.scheme, color)
    }
}

#[cfg(test)]
mod tests;
