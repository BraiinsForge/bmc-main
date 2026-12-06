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

//! The body a fixed-size control draws under its content: a rounded fill, the ripple over it
//! clipped to the rounded corners, and the hold ring.

use std::f32::consts::TAU;

use bmc_ui::{ArcCap, ArcSegments, Color, Draw, Fill};

use crate::motion::RippleSample;
use crate::{Theme, paint};

const RING_GAP: f32 = 6.0;
const RING_WIDTH: f32 = 6.0;

/// The hold ring around a control's icon, as one frame draws it.
/// It hugs the icon, well clear of the corners, so unlike the ripple it is not clipped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoldRing {
    pub icon_centre: (f32, f32),
    pub icon_size: f32,
    /// How full the ring is, clockwise from the top, from 0 to 1.
    pub progress: f32,
    pub color: Color,
}

/// A control's body, `width` × `height` in its own canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileBody {
    pub width: f32,
    pub height: f32,
    pub radius: f32,
    /// `None` for a control drawn only as an outline.
    pub fill: Option<Color>,
    pub ripple: Option<RippleSample>,
    pub ring: Option<HoldRing>,
}

impl TileBody {
    /// The body's draws, under which the control draws its own content.
    #[must_use]
    pub fn draws(&self, theme: &Theme) -> Vec<Draw> {
        let mut draws = self
            .fill
            .map_or_else(Vec::new, |fill| self.rounded_fill(fill));
        if let Some(ripple) = self.ripple {
            let outline = paint::rounded_outline((0.0, 0.0), self.width, self.height, self.radius);
            draws.push(paint::clipped_ripple(ripple, theme, &outline));
        }
        draws.extend(self.ring.map(ring));
        draws
    }

    /// Two rects and four corner discs, rounder than a polygon could be.
    fn rounded_fill(&self, color: Color) -> Vec<Draw> {
        let (w, h, r) = (self.width, self.height, self.radius);
        let fill = Fill::Solid(color);
        let mut draws = vec![
            Draw::Rect {
                x: r,
                y: 0.0,
                w: w - 2.0 * r,
                h,
                fill,
            },
            Draw::Rect {
                x: 0.0,
                y: r,
                w,
                h: h - 2.0 * r,
                fill,
            },
        ];
        draws.extend(
            [(r, r), (w - r, r), (r, h - r), (w - r, h - r)].map(|(cx, cy)| Draw::Circle {
                cx,
                cy,
                r,
                fill,
            }),
        );
        draws
    }
}

fn ring(ring: HoldRing) -> Draw {
    let (cx, cy) = ring.icon_centre;
    Draw::arc(
        cx,
        cy,
        ring.icon_size / 2.0 + RING_GAP + RING_WIDTH / 2.0,
        0.0,
        TAU * ring.progress,
        RING_WIDTH,
        ring.color,
        ArcSegments::Continuous,
        ArcCap::Round,
    )
}

#[cfg(test)]
mod tests {
    use bmc_ui::{Draw, Fill, PathPaint};

    use super::{HoldRing, TileBody};
    use crate::Theme;
    use crate::motion::RippleSample;
    use crate::test_support::ripples;

    const W: f32 = 400.0;
    const H: f32 = 104.0;
    const RADIUS: f32 = 20.0;

    fn body() -> TileBody {
        TileBody {
            width: W,
            height: H,
            radius: RADIUS,
            fill: Some(Theme::default().accent.primary_container),
            ripple: None,
            ring: None,
        }
    }

    /// A press from the top-left corner, spread far enough to reach past it.
    fn pressed(opacity: f32) -> TileBody {
        TileBody {
            ripple: Some(RippleSample {
                x: 0.0,
                y: 0.0,
                radius: W / 2.0,
                opacity,
            }),
            ..body()
        }
    }

    fn in_the_surface(draws: &[Draw]) -> usize {
        let surface = Fill::Solid(Theme::default().scheme.surface);
        draws
            .iter()
            .filter(|draw| matches!(draw, Draw::Path { paint: PathPaint::Fill(fill), .. } if *fill == surface))
            .count()
    }

    /// Whether (`x`, `y`) lies on the body, its rounded corners cut away.
    fn on_the_body((x, y): (f32, f32)) -> bool {
        let nearest = (x.clamp(RADIUS, W - RADIUS), y.clamp(RADIUS, H - RADIUS));
        (x - nearest.0).hypot(y - nearest.1) <= RADIUS + 0.01
    }

    #[test]
    fn a_ripple_keeps_inside_the_rounded_corners() {
        let draws = pressed(1.0).draws(&Theme::default());
        let [(_, points)] = ripples(&draws)
            .try_into()
            .expect("BUG: one press draws one ripple");
        assert!(points.into_iter().all(on_the_body));
    }

    #[test]
    fn a_pressed_body_paints_nothing_over_what_lies_under_its_corners() {
        assert_eq!(in_the_surface(&pressed(1.0).draws(&Theme::default())), 0);
    }

    #[test]
    fn a_ring_draws_over_the_fill() {
        let theme = Theme::default();
        let body = TileBody {
            ring: Some(HoldRing {
                icon_centre: (66.0, H / 2.0),
                icon_size: 32.0,
                progress: 0.5,
                color: theme.accent.on_primary_container,
            }),
            ..body()
        };
        assert!(matches!(body.draws(&theme).last(), Some(Draw::Arc { .. })));
    }

    #[test]
    fn a_fading_ripple_thins_the_state_layer() {
        let theme = Theme::default();
        let draws = pressed(0.5).draws(&theme);
        let [(color, _)] = ripples(&draws)
            .try_into()
            .expect("BUG: one press draws one ripple");
        assert!(color.alpha() < theme.scheme.state_layer().alpha());
    }
}
