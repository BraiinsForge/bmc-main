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

//! A pill the accent fills from the left up to the value, with an icon on the fill
//! and the value's label at the right end.
//!
//! Turning a drag into a value stays with the caller, which reads it off `TouchHit::frac_x`.

use bmc_ui::{
    CrossAlign, Draw, Justify, Node, PropsData, Span, SvgId, TextOverflow, TextStyle, canvas, col,
    props, row, touchable,
};

use crate::paint::{clip_right, glyph, polygon, rounded_outline, rounded_rect};
use crate::shape::pill;
use crate::state::Availability;
use crate::{Theme, TypeRole};

pub const HEIGHT: f32 = 48.0;
const ICON_SIZE: f32 = 24.0;
const ICON_CENTRE_X: f32 = 30.0;
const END_PADDING: f32 = 20.0;
const LABEL_GAP: f32 = 16.0;
/// Where the label's room starts.
const LABEL_LEFT: f32 = ICON_CENTRE_X + ICON_SIZE / 2.0 + LABEL_GAP;

/// Whether a finger is moving the slider.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Grip {
    #[default]
    Idle,
    Dragging,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slider<'a> {
    pub icon: Option<SvgId>,
    /// From 0 (empty) to 1 (full).
    pub value: f32,
    /// The value as the user reads it, already localised.
    pub label: &'a str,
    pub grip: Grip,
    pub availability: Availability,
    pub key: &'a str,
    pub width: f32,
}

impl Slider<'_> {
    #[must_use]
    pub fn view(&self, theme: &Theme) -> Node {
        let label_color = self
            .availability
            .paint(&theme.scheme, theme.scheme.on_surface);
        row(
            props!(
                width: self.width,
                height: HEIGHT,
                cross_align: CrossAlign::Center,
                justify_content: Justify::End,
            ),
            [
                canvas(over_the_whole_slider(), self.draws(theme)),
                col(
                    props!(
                        width: self.width - LABEL_LEFT - END_PADDING,
                        cross_align: CrossAlign::End,
                    ),
                    [Node::Paragraph {
                        props: PropsData::default(),
                        base_style: TextStyle {
                            text_overflow: TextOverflow::Ellipsis,
                            ..TypeRole::TITLE.style(label_color)
                        },
                        spans: vec![Span::plain(self.label)],
                    }],
                ),
                space(END_PADDING),
                touchable(self.key, over_the_whole_slider(), Vec::<Draw>::new()),
            ],
        )
    }

    fn draws(&self, theme: &Theme) -> Vec<Draw> {
        let scheme = &theme.scheme;
        let shown = |color| self.availability.paint(scheme, color);
        let radius = pill(HEIGHT);
        let outline = rounded_outline((0.0, 0.0), self.width, HEIGHT, radius);
        let fill_end = self.width * self.value.clamp(0.0, 1.0);
        let mut draws = rounded_rect(
            0.0,
            0.0,
            self.width,
            HEIGHT,
            radius,
            shown(scheme.surface_container_highest),
        );
        if fill_end > 0.0 {
            draws.push(polygon(
                clip_right(&outline, fill_end),
                shown(theme.accent.primary_container),
            ));
        }
        if self.grip == Grip::Dragging && self.availability == Availability::Enabled {
            draws.push(polygon(outline, scheme.state_layer()));
        }
        draws.push(glyph(
            self.icon,
            (ICON_CENTRE_X, HEIGHT / 2.0),
            ICON_SIZE,
            shown(theme.accent.on_primary_container),
        ));
        draws
    }
}

fn over_the_whole_slider() -> PropsData {
    props!(inset_top: 0.0, inset_right: 0.0, inset_bottom: 0.0, inset_left: 0.0)
}

fn space(width: f32) -> Node {
    col(props!(width: width), [])
}

#[cfg(test)]
mod tests {
    use bmc_ui::{Draw, Fill, Node, PathPaint, TextOverflow, interaction_keys};

    use super::{END_PADDING, Grip, HEIGHT, LABEL_LEFT, Slider};
    use crate::Theme;
    use crate::state::Availability;

    const WIDTH: f32 = 400.0;

    fn slider(value: f32, grip: Grip, availability: Availability) -> Slider<'static> {
        Slider {
            icon: None,
            value,
            label: "40",
            grip,
            availability,
            key: "volume",
            width: WIDTH,
        }
    }

    /// The right edge of every filled polygon in `color`.
    fn polygon_ends(slider: &Slider<'_>, color: bmc_ui::Color) -> Vec<f32> {
        slider
            .draws(&Theme::default())
            .into_iter()
            .filter_map(|draw| {
                if let Draw::Path {
                    points,
                    paint: PathPaint::Fill(Fill::Solid(fill)),
                    ..
                } = draw
                    && fill == color
                {
                    Some(points.iter().map(|&(x, _)| x).fold(0.0, f32::max))
                } else {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn the_fill_ends_at_the_value() {
        let theme = Theme::default();
        let ends = polygon_ends(
            &slider(0.4, Grip::Idle, Availability::Enabled),
            theme.accent.primary_container,
        );
        assert_eq!(ends, [0.4 * WIDTH]);
    }

    #[test]
    fn a_fill_shorter_than_the_rounding_stays_inside_the_pill() {
        let theme = Theme::default();
        let radius = HEIGHT / 2.0;
        let fill = slider(0.03, Grip::Idle, Availability::Enabled)
            .draws(&theme)
            .into_iter()
            .find_map(|draw| {
                if let Draw::Path {
                    points,
                    paint: PathPaint::Fill(Fill::Solid(color)),
                    ..
                } = draw
                    && color == theme.accent.primary_container
                {
                    Some(points)
                } else {
                    None
                }
            })
            .expect("BUG: a slider above zero draws its fill");
        for (x, y) in fill {
            let from_centre = (x - radius).hypot(y - radius);
            assert!(
                from_centre <= radius + 0.01,
                "({x}, {y}) lies {from_centre} from the rounding's centre"
            );
        }
    }

    #[test]
    fn an_empty_slider_has_no_fill() {
        let theme = Theme::default();
        let ends = polygon_ends(
            &slider(0.0, Grip::Idle, Availability::Enabled),
            theme.accent.primary_container,
        );
        assert!(ends.is_empty());
    }

    #[test]
    fn a_dragged_slider_lays_the_state_layer_over_its_track() {
        let theme = Theme::default();
        let layer = theme.scheme.state_layer();
        assert!(polygon_ends(&slider(0.4, Grip::Idle, Availability::Enabled), layer).is_empty());
        assert_eq!(
            polygon_ends(&slider(0.4, Grip::Dragging, Availability::Enabled), layer),
            [WIDTH]
        );
    }

    #[test]
    fn a_disabled_slider_never_shows_the_accent() {
        let theme = Theme::default();
        let ends = polygon_ends(
            &slider(0.4, Grip::Dragging, Availability::Disabled),
            theme.accent.primary_container,
        );
        assert!(ends.is_empty());
    }

    #[test]
    fn the_whole_slider_answers_to_its_key() {
        let node = slider(0.4, Grip::Idle, Availability::Enabled).view(&Theme::default());
        assert_eq!(interaction_keys(&node), ["volume"]);
    }

    #[test]
    fn a_long_label_ends_in_an_ellipsis_within_its_room() {
        let node = Slider {
            label: "Maximální hlasitost budíku",
            ..slider(0.5, Grip::Idle, Availability::Enabled)
        }
        .view(&Theme::default());
        let Node::Row(_, children) = node else {
            panic!("a slider is a row");
        };
        let room = children
            .iter()
            .find_map(|child| {
                if let Node::Column(props, words) = child {
                    Some((props.width, words))
                } else {
                    None
                }
            })
            .expect("BUG: the label has a room of its own");
        assert!((room.0 - (WIDTH - LABEL_LEFT - END_PADDING)).abs() < f32::EPSILON);
        let [Node::Paragraph { base_style, .. }] = room.1.as_slice() else {
            panic!("one line of label in its room");
        };
        assert_eq!(base_style.text_overflow, TextOverflow::Ellipsis);
    }

    #[test]
    fn a_disabled_slider_shows_no_drag_layer() {
        let layer = Theme::default().scheme.state_layer();
        let ends = polygon_ends(&slider(0.4, Grip::Dragging, Availability::Disabled), layer);
        assert!(
            ends.is_empty(),
            "a disabled slider does not answer the finger"
        );
    }
}
