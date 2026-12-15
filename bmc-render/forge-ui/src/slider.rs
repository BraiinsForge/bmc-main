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

//! A pill the accent fills from the left up to the value, with an icon at the left end
//! and, if the caller shows one, a number at the right end.
//!
//! The fill and the track take different inks, and the renderer cannot split a glyph between them,
//! so neither the icon nor the number ever lies across the fill's edge:
//! the icon rides the track ahead of a fill too short to hold it,
//! and the number rides inside a fill that has reached it.
//! Only a number is shown, because a widget cannot measure text
//! and every digit of Deck Sans is as wide as the next.
//!
//! Turning a drag into a value stays with the caller, which reads it off `TouchHit::frac_x`.

use bmc_ui::{CrossAlign, Draw, Justify, Node, Span, SvgId, canvas, col, props, row};

use crate::layout::{hit_area, line, over_the_whole, space};
use crate::paint::{clip_right, glyph, polygon, rounded_outline, rounded_rect};
use crate::shape::{Radii, pill};
use crate::state::Availability;
use crate::{Theme, TypeRole};

pub const HEIGHT: f32 = 48.0;
const ICON_SIZE: f32 = 24.0;
const ICON_CENTRE_X: f32 = 30.0;
/// The shortest fill that holds the icon, with as much room after it as before.
const ICON_ROOM: f32 = 2.0 * ICON_CENTRE_X;
const END_PADDING: f32 = 20.0;
/// Every Deck Sans digit is 0.6 em wide, in each weight.
#[expect(clippy::cast_precision_loss, reason = "a type size is exact in an f32")]
const DIGIT_WIDTH: f32 = 0.6 * TypeRole::TITLE.size as f32;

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
    /// The number shown at the right end, such as the percentage the value stands for.
    pub readout: Option<u16>,
    pub grip: Grip,
    pub availability: Availability,
    pub key: &'a str,
    pub width: f32,
}

impl Slider<'_> {
    #[must_use]
    pub fn view(&self, theme: &Theme) -> Node {
        let mut children = vec![canvas(over_the_whole(), self.draws(theme))];
        if let Some(readout) = self.readout {
            children.extend(self.readout_view(readout, theme));
        }
        children.push(hit_area(self.key));
        row(
            props!(
                width: self.width,
                height: HEIGHT,
                cross_align: CrossAlign::Center,
                justify_content: Justify::End,
            ),
            children,
        )
    }

    /// The number, and the space after it that sets where the number ends.
    fn readout_view(&self, readout: u16, theme: &Theme) -> [Node; 2] {
        let digits = readout.to_string();
        #[expect(clippy::cast_precision_loss, reason = "a u16 has at most five digits")]
        let width = digits.len() as f32 * DIGIT_WIDTH;
        let fill_end = self.fill_end();
        let home = self.width - END_PADDING;
        let (ink, end) = if fill_end + END_PADDING > home - width {
            (theme.accent.on_primary_container, fill_end - END_PADDING)
        } else {
            (theme.scheme.on_surface, home)
        };
        [
            col(
                props!(width: width, cross_align: CrossAlign::End),
                [line(
                    TypeRole::TITLE.style(self.availability.paint(&theme.scheme, ink)),
                    vec![Span::plain(digits)],
                )],
            ),
            space(self.width - end),
        ]
    }

    fn draws(&self, theme: &Theme) -> Vec<Draw> {
        let scheme = &theme.scheme;
        let shown = |color| self.availability.paint(scheme, color);
        let radius = pill(HEIGHT);
        let outline = rounded_outline((0.0, 0.0), self.width, HEIGHT, Radii::new(radius));
        let fill_end = self.fill_end();
        let mut draws = rounded_rect(
            0.0,
            0.0,
            self.width,
            HEIGHT,
            Radii::new(radius),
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
        let (icon_centre_x, icon_ink) = if fill_end >= ICON_ROOM {
            (ICON_CENTRE_X, theme.accent.on_primary_container)
        } else {
            (fill_end + ICON_CENTRE_X, scheme.on_surface)
        };
        draws.push(glyph(
            self.icon,
            (icon_centre_x, HEIGHT / 2.0),
            ICON_SIZE,
            shown(icon_ink),
        ));
        draws
    }

    fn fill_end(&self) -> f32 {
        self.width * self.value.clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use bmc_ui::{Color, Draw, Fill, Node, PathPaint, interaction_keys};

    use super::{END_PADDING, Grip, HEIGHT, Slider};
    use crate::Theme;
    use crate::state::Availability;

    const WIDTH: f32 = 400.0;

    fn slider(value: f32, grip: Grip, availability: Availability) -> Slider<'static> {
        Slider {
            icon: None,
            value,
            readout: Some(40),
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

    /// Where the icon's centre lies along the slider, and its ink.
    fn icon(slider: &Slider<'_>) -> (f32, Color) {
        slider
            .draws(&Theme::default())
            .into_iter()
            .find_map(|draw| {
                if let Draw::Svg { x, w, color, .. } = draw {
                    Some((x + w / 2.0, color))
                } else {
                    None
                }
            })
            .expect("BUG: a slider draws its icon")
    }

    /// The number's ink, and how far its end lies from the slider's right end.
    fn number(slider: &Slider<'_>) -> Option<(Color, f32)> {
        let Node::Row(_, children) = slider.view(&Theme::default()) else {
            panic!("a slider is a row");
        };
        let ink = children.iter().find_map(|child| {
            if let Node::Column(_, words) = child
                && let [Node::Paragraph { base_style, .. }] = words.as_slice()
            {
                Some(base_style.color)
            } else {
                None
            }
        })?;
        let after = children
            .iter()
            .find_map(|child| {
                if let Node::Canvas {
                    props,
                    touch_key: None,
                    draws,
                } = child
                    && draws.is_empty()
                {
                    Some(props.width)
                } else {
                    None
                }
            })
            .expect("BUG: space follows the number");
        Some((ink, after))
    }

    #[test]
    fn a_fill_too_short_for_the_icon_pushes_it_along_the_track_in_warm_white() {
        let theme = Theme::default();
        assert_eq!(
            icon(&slider(0.125, Grip::Idle, Availability::Enabled)),
            (0.125 * WIDTH + 30.0, theme.scheme.on_surface)
        );
    }

    #[test]
    fn a_fill_long_enough_holds_the_icon_at_its_place_in_warm_black() {
        let theme = Theme::default();
        assert_eq!(
            icon(&slider(0.25, Grip::Idle, Availability::Enabled)),
            (30.0, theme.accent.on_primary_container)
        );
    }

    #[test]
    fn the_number_stays_at_the_end_in_warm_white_until_the_fill_nears_it() {
        let theme = Theme::default();
        assert_eq!(
            number(&slider(0.75, Grip::Idle, Availability::Enabled)),
            Some((theme.scheme.on_surface, END_PADDING))
        );
    }

    #[test]
    fn a_fill_near_the_number_carries_it_inside_in_warm_black() {
        let theme = Theme::default();
        let fill_end = 0.875 * WIDTH;
        assert_eq!(
            number(&slider(0.875, Grip::Idle, Availability::Enabled)),
            Some((
                theme.accent.on_primary_container,
                WIDTH - (fill_end - END_PADDING)
            ))
        );
    }

    #[test]
    fn a_short_number_waits_for_the_fill_to_near_its_own_digits() {
        let theme = Theme::default();
        let one_digit = Slider {
            readout: Some(8),
            ..slider(0.825, Grip::Idle, Availability::Enabled)
        };
        assert_eq!(
            number(&one_digit),
            Some((theme.scheme.on_surface, END_PADDING)),
            "the fill ends 35.6 px before the digit"
        );
    }

    #[test]
    fn a_full_slider_brings_the_number_back_to_the_end() {
        let (_, after) = number(&slider(1.0, Grip::Idle, Availability::Enabled))
            .expect("BUG: the slider shows a number");
        assert!((after - END_PADDING).abs() < f32::EPSILON);
    }

    #[test]
    fn a_slider_without_a_readout_shows_no_number() {
        let bare = Slider {
            readout: None,
            ..slider(0.5, Grip::Idle, Availability::Enabled)
        };
        assert_eq!(number(&bare), None);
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
    fn a_disabled_slider_shows_no_drag_layer() {
        let layer = Theme::default().scheme.state_layer();
        let ends = polygon_ends(&slider(0.4, Grip::Dragging, Availability::Disabled), layer);
        assert!(
            ends.is_empty(),
            "a disabled slider does not answer the finger"
        );
    }
}
