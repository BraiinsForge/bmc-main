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

//! The entity's icon in its tinted circle, sinking in while the card is pressed,
//! with a hold's progress as a ring around it.

use std::f32::consts::{FRAC_1_SQRT_2, TAU};
use std::num::NonZeroU32;

use bmc_wasm_sdk::*;

use crate::view::style::{Accent, Icon, dimmed_unless, fill_insets};

/// Tile fills the icon background at 20 % of the state colour.
const BACKGROUND: f32 = 0.2;
/// A pressed icon sinks in like a pushed button, where Tile's grows by 1.2:
/// the ring then wraps the smaller circle, and reaches little past the resting one.
const PRESSED_SCALE: f32 = 0.9;
const RING_GAP: f32 = 6.0;
/// The ring keeps one weight against its circle: 6 px around an 80 px icon.
const RING_SHARE: f32 = 6.0 / 80.0;
/// Around a smaller icon a thinner ring would read as a hairline.
const MIN_RING_WIDTH: f32 = 6.0;
/// Tile draws a 24 px icon in a 36 px circle.
const ICON_SHARE: f32 = 24.0 / 36.0;
/// The mark's radius, as a share of the circle's.
const MARK_RADIUS_SHARE: f32 = 0.375;
/// The side of the glyph in the mark, as a share of the mark's diameter.
const MARK_GLYPH_SHARE: f32 = 0.7;
/// The black rim that parts the mark from the circle it overlaps, as a share of the circle's diameter.
const MARK_RIM_SHARE: f32 = 0.03;
/// A transition id need only be unique within its canvas, and the ring is the badge's only one.
const RING_TRANSITION: &str = "hold-ring";

const HELP: Svg = include_svg!("assets/mdi/help.svg");
const EXCLAMATION_THICK: Svg = include_svg!("assets/mdi/exclamation-thick.svg");

/// Whether the icon sits on its tinted disc.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disc {
    Tinted,
    Bare,
}

/// How the badge, and the card it heads, answer a finger on the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feedback {
    /// A press of the card fires nothing now: the icon is dimmed.
    Inert,
    Resting,
    /// A finger is on a card whose press does something: the card is tinted, and the icon sinks in.
    Pressed,
}

/// What a small disc on the circle's top right corner tells of the state, where Tile has its badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// Home Assistant does not know the state: a black "?" on the icon's colour.
    Unknown,
    /// Home Assistant cannot reach the entity: Tile's white "!" on orange.
    Unavailable,
}

impl Mark {
    /// On the corner of a circle `radius` around `center`.
    fn draws(self, center: f32, radius: f32, rim: f32, icon_color: Color) -> [Draw; 3] {
        let (fill, Icon(glyph), ink) = match self {
            Self::Unknown => (icon_color, Icon(&HELP), BLACK),
            Self::Unavailable => (Accent::Warning.color(), Icon(&EXCLAMATION_THICK), WHITE),
        };
        let corner = radius * FRAC_1_SQRT_2;
        let (x, y) = (center + corner, center - corner);
        let mark = radius * MARK_RADIUS_SHARE;
        let side = 2.0 * mark * MARK_GLYPH_SHARE;
        [
            Draw::circle(x, y, mark + rim, BLACK),
            Draw::circle(x, y, mark, fill),
            Draw::svg(x - side / 2.0, y - side / 2.0, side, side, glyph, ink).with_anti_alias(),
        ]
    }
}

/// A hold's ring around the icon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ring {
    /// This share of a full turn, from 0 to 1, drawn at once.
    At(f32),
    /// Filling at a steady rate to a full turn, which it reaches in `left_ms`.
    Filling { left_ms: NonZeroU32 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Badge {
    pub icon: Icon,
    pub diameter: f32,
    pub color: Color,
    pub feedback: Feedback,
    pub ring: Option<Ring>,
    pub disc: Disc,
    pub mark: Option<Mark>,
}

impl Badge {
    /// The side of the square the badge takes, with room for its ring around the pressed icon.
    #[must_use]
    pub const fn side(diameter: f32) -> f32 {
        f32::max(
            diameter,
            diameter * PRESSED_SCALE + 2.0 * (RING_GAP + ring_width(diameter)),
        )
    }

    #[must_use]
    pub fn view(&self) -> Node {
        let side = Self::side(self.diameter);
        let center = side / 2.0;
        let scale = match self.feedback {
            Feedback::Inert | Feedback::Resting => 1.0,
            Feedback::Pressed => PRESSED_SCALE,
        };
        let radius = self.diameter / 2.0 * scale;
        let icon = 2.0 * radius * ICON_SHARE;
        let mut draws = match self.disc {
            Disc::Tinted => vec![Draw::circle(
                center,
                center,
                radius,
                self.color.with_alpha(BACKGROUND),
            )],
            Disc::Bare => Vec::new(),
        };
        draws.push(
            Draw::svg(
                center - icon / 2.0,
                center - icon / 2.0,
                icon,
                icon,
                self.icon.0,
                self.color,
            )
            .with_anti_alias(),
        );
        if let Some(ring) = self.ring {
            let width = ring_width(self.diameter);
            let (share, duration_ms) = match ring {
                Ring::At(share) => (share, 0),
                Ring::Filling { left_ms } => (1.0, left_ms.get()),
            };
            draws.push(
                Draw::arc(
                    center,
                    center,
                    self.diameter / 2.0 * PRESSED_SCALE + RING_GAP + width / 2.0,
                    0.0,
                    TAU * share,
                    width,
                    self.color,
                    ArcSegments::Continuous,
                    ArcCap::Round,
                )
                // The ring tells the time a hold has left: an eased fill would misstate it.
                .transition(RING_TRANSITION, duration_ms, Easing::Linear),
            );
        }
        let badge = dimmed_unless(
            self.feedback != Feedback::Inert,
            canvas(props!(width: side, height: side), draws),
        );
        let Some(mark) = self.mark else {
            return badge;
        };
        // Over the ring, and at full brightness on a dimmed icon, as Tile's badge.
        let rim = self.diameter * MARK_RIM_SHARE;
        col(
            props!(width: side, height: side),
            [
                badge,
                canvas(
                    PropsData {
                        width: side,
                        height: side,
                        ..fill_insets()
                    },
                    mark.draws(center, radius, rim, self.color),
                ),
            ],
        )
    }
}

const fn ring_width(diameter: f32) -> f32 {
    f32::max(MIN_RING_WIDTH, diameter * RING_SHARE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::icons::CHECK;
    use bmc_wasm_sdk::wasm_test;

    #[wasm_test]
    fn the_badge_holds_its_resting_circle_and_its_ring_around_the_pressed_one() {
        for diameter in [48.0, 80.0, 128.0, 400.0] {
            let half = Badge::side(diameter) / 2.0;
            let ring_outer = diameter / 2.0 * PRESSED_SCALE + RING_GAP + ring_width(diameter);
            assert!(diameter / 2.0 <= half, "{diameter}: resting circle");
            assert!(ring_outer <= half, "{diameter}: ring");
        }
    }

    #[wasm_test]
    fn only_a_tinted_disc_draws_a_circle_behind_the_icon() {
        let circles = |disc| {
            let badge = Badge {
                icon: Icon(&CHECK),
                diameter: 80.0,
                color: Accent::Amber.color(),
                feedback: Feedback::Resting,
                ring: None,
                disc,
                mark: None,
            };
            let Node::Canvas { draws, .. } = badge.view() else {
                panic!("a resting badge without a mark is one canvas");
            };
            draws
                .iter()
                .filter(|draw| matches!(draw, Draw::Circle { .. }))
                .count()
        };
        assert_eq!(circles(Disc::Tinted), 1);
        assert_eq!(circles(Disc::Bare), 0);
    }

    /// The ring's arc: how far round it is aimed, and how the host gets there.
    fn ring_draw(ring: Ring) -> (f32, u32, Easing) {
        let badge = Badge {
            icon: Icon(&CHECK),
            diameter: 80.0,
            color: Accent::Amber.color(),
            feedback: Feedback::Pressed,
            ring: Some(ring),
            disc: Disc::Tinted,
            mark: None,
        };
        let Node::Canvas { draws, .. } = badge.view() else {
            panic!("a badge without a mark is one canvas");
        };
        let rings: Vec<_> = draws
            .iter()
            .filter_map(|draw| {
                if let Draw::Modified {
                    transition: Some(transition),
                    inner,
                    ..
                } = draw
                    && let Draw::Arc {
                        start_angle,
                        end_angle,
                        ..
                    } = **inner
                {
                    Some((
                        end_angle - start_angle,
                        transition.duration_ms,
                        transition.easing,
                    ))
                } else {
                    None
                }
            })
            .collect();
        let [ring] = rings[..] else {
            panic!("one ring, drawn with a transition: {rings:?}");
        };
        ring
    }

    #[wasm_test]
    fn a_ring_at_a_share_is_drawn_that_far_round_at_once() {
        let at = |share| {
            let (sweep, duration_ms, _) = ring_draw(Ring::At(share));
            (sweep, duration_ms)
        };
        assert_eq!(at(0.0), (0.0, 0), "a hold that just landed");
        assert_eq!(at(0.5), (TAU / 2.0, 0));
    }

    #[wasm_test]
    fn a_filling_ring_is_aimed_at_a_full_turn_at_a_steady_rate_over_the_time_left() {
        let left_ms = NonZeroU32::new(1_400).expect("BUG: a literal above 0");
        assert_eq!(
            ring_draw(Ring::Filling { left_ms }),
            (TAU, 1_400, Easing::Linear)
        );
    }

    #[wasm_test]
    fn the_ring_thickens_with_a_larger_icon_but_never_below_its_minimum() {
        assert_eq!(ring_width(48.0), MIN_RING_WIDTH);
        assert_eq!(ring_width(80.0), MIN_RING_WIDTH);
        assert!(ring_width(128.0) > MIN_RING_WIDTH);
    }
}
