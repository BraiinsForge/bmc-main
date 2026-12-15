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

//! Shapes the components share, built from the primitives every host already draws.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use bmc_ui::{
    Color, Draw, Fill, Interpolation, PathPaint, SvgId, TextAlign, TextStyle, VerticalAlign,
};

use crate::Theme;
use crate::motion::RippleSample;
use crate::shape::Radii;

/// Straight segments per quarter circle of a rounded outline.
const CORNER_SEGMENTS: u8 = 24;
/// How far a corner mask reaches past the canvas, so only its curve is anti-aliased inside it:
/// a straight edge lying on the border would darken a row of the body.
const MASK_OVERHANG: f32 = 2.0;
/// How far a clipped ripple's straight edges may fall inside its circle, in px:
/// below a quarter pixel the anti-aliasing hides the facets.
const RIPPLE_SAG: f32 = 0.25;
const MIN_RIPPLE_SEGMENTS: f32 = 48.0;
const MAX_RIPPLE_SEGMENTS: f32 = 512.0;
/// How close two outline points lie, in px on both axes, to count as one.
const SAME_POINT: f32 = 0.01;

/// The press ripple in the state layer, thinning as it fades.
pub(crate) fn ripple(ripple: RippleSample, theme: &Theme) -> Draw {
    Draw::circle(
        ripple.x,
        ripple.y,
        ripple.radius,
        theme.scheme.state_layer().scale_alpha(ripple.opacity),
    )
}

/// The press ripple cut to a control's convex `outline`:
/// a canvas clips only to its rectangle, and the corners keep showing whatever lies under them.
pub(crate) fn clipped_ripple(ripple: RippleSample, theme: &Theme, outline: &[(f32, f32)]) -> Draw {
    // A segment spanning angle θ falls r·(1 − cos(θ/2)) inside the circle.
    let widest = 2.0 * (1.0 - RIPPLE_SAG / ripple.radius.max(RIPPLE_SAG)).acos();
    let segments = (2.0 * PI / widest)
        .ceil()
        .clamp(MIN_RIPPLE_SEGMENTS, MAX_RIPPLE_SEGMENTS);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a whole count clamped to 48..=512"
    )]
    let count = segments as u16;
    let circle: Vec<(f32, f32)> = (0..count)
        .map(|i| {
            let a = 2.0 * PI * f32::from(i) / segments;
            (
                ripple.x + ripple.radius * a.cos(),
                ripple.y + ripple.radius * a.sin(),
            )
        })
        .collect();
    polygon(
        clip_to_convex(&circle, outline),
        theme.scheme.state_layer().scale_alpha(ripple.opacity),
    )
}

/// `text` centred on (`cx`, `cy`) in a canvas.
pub(crate) fn centred_text(text: &str, (cx, cy): (f32, f32), mut style: TextStyle) -> Draw {
    style.align = TextAlign::Center;
    style.vertical_align = VerticalAlign::Center;
    Draw::text(cx, cy, text, style)
}

/// The surface over the four corners outside a rounded rectangle at `origin`:
/// a canvas clips to its rectangle, so whatever lies over the body would spill past them.
pub(crate) fn corner_masks(
    origin: (f32, f32),
    width: f32,
    height: f32,
    radii: Radii,
    surface: Color,
) -> Vec<Draw> {
    corners(origin, width, height, radii)
        .into_iter()
        .map(|corner| {
            let (out_x, out_y) = corner.outward();
            let reach = corner.radius + MASK_OVERHANG;
            let tip = (
                corner.centre.0 + out_x * reach,
                corner.centre.1 + out_y * reach,
            );
            // Each end of the arc pushed straight out across the edge it lies on.
            let [first, last] = corner
                .ends()
                .map(|((x, y), (nx, ny))| (x + nx * MASK_OVERHANG, y + ny * MASK_OVERHANG));
            let mut points = vec![tip, first];
            points.extend(corner.arc());
            points.push(last);
            polygon(points, surface)
        })
        .collect()
}

/// A rounded rectangle's outline at `origin`, counter-clockwise from the middle of its top edge.
pub(crate) fn rounded_outline(
    origin: (f32, f32),
    width: f32,
    height: f32,
    radii: Radii,
) -> Vec<(f32, f32)> {
    let [top_left, top_right, bottom_right, bottom_left] = corners(origin, width, height, radii);
    let mut points: Vec<(f32, f32)> = std::iter::once((origin.0 + width / 2.0, origin.1))
        .chain(
            [top_right, bottom_right, bottom_left, top_left]
                .into_iter()
                .flat_map(Corner::arc),
        )
        .collect();
    points.reverse();
    // A side with no length repeats its corners' shared point, and FemtoVG draws
    // that zero-length edge's antialiasing fringe as a spike (photo-frame's capsule hit it).
    let same = |a: (f32, f32), b: (f32, f32)| {
        (a.0 - b.0).abs() < SAME_POINT && (a.1 - b.1).abs() < SAME_POINT
    };
    points.dedup_by(|a, b| same(*a, *b));
    if let [first, .., last] = points[..]
        && same(first, last)
    {
        points.pop();
    }
    points
}

/// One rounded corner: a quarter arc about `centre`, turning clockwise from the angle `start`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Corner {
    pub centre: (f32, f32),
    pub radius: f32,
    pub start: f32,
}

impl Corner {
    pub fn arc(self) -> impl Iterator<Item = (f32, f32)> {
        quarter_arc(self.centre, self.radius, self.start)
    }

    /// Where the arc meets its two straight edges, each with that edge's outward normal.
    pub fn ends(self) -> [((f32, f32), (f32, f32)); 2] {
        [self.start, self.start + FRAC_PI_2].map(|angle| {
            let normal = (angle.cos(), angle.sin());
            let end = (
                self.centre.0 + self.radius * normal.0,
                self.centre.1 + self.radius * normal.1,
            );
            (end, normal)
        })
    }

    /// Which way the corner points, as a sign along each axis.
    pub fn outward(self) -> (f32, f32) {
        let diagonal = self.start + FRAC_PI_4;
        (diagonal.cos().signum(), diagonal.sin().signum())
    }
}

/// The corners of a rounded rectangle at `origin`: top left, top right, bottom right, bottom left.
pub(crate) fn corners(
    (left, top): (f32, f32),
    width: f32,
    height: f32,
    radii: Radii,
) -> [Corner; 4] {
    let (right, bottom) = (left + width, top + height);
    let (upper, lower) = radii.within(width, height);
    [
        Corner {
            centre: (left + upper, top + upper),
            radius: upper,
            start: PI,
        },
        Corner {
            centre: (right - upper, top + upper),
            radius: upper,
            start: -FRAC_PI_2,
        },
        Corner {
            centre: (right - lower, bottom - lower),
            radius: lower,
            start: 0.0,
        },
        Corner {
            centre: (left + lower, bottom - lower),
            radius: lower,
            start: FRAC_PI_2,
        },
    ]
}

/// The part of a closed polygon left of `right_edge`.
pub(crate) fn clip_right(points: &[(f32, f32)], right_edge: f32) -> Vec<(f32, f32)> {
    clip_half_plane(points, |(x, _)| right_edge - x)
}

/// The part of a closed polygon inside a convex `outline`, one edge at a time.
pub(crate) fn clip_to_convex(points: &[(f32, f32)], outline: &[(f32, f32)]) -> Vec<(f32, f32)> {
    #[expect(
        clippy::cast_precision_loss,
        reason = "an outline has a few hundred points at most"
    )]
    let count = outline.len() as f32;
    let (sum_x, sum_y) = outline
        .iter()
        .fold((0.0, 0.0), |(sx, sy), &(x, y)| (sx + x, sy + y));
    let centre = (sum_x / count, sum_y / count);
    let next = outline.iter().cycle().skip(1);
    outline
        .iter()
        .zip(next)
        .fold(points.to_vec(), |clipped, (&(ax, ay), &(bx, by))| {
            let side = |(x, y): (f32, f32)| (bx - ax) * (y - ay) - (by - ay) * (x - ax);
            let inward = side(centre).signum();
            clip_half_plane(&clipped, |point| side(point) * inward)
        })
}

/// Sutherland–Hodgman against one half-plane: `distance` is positive inside it, negative outside,
/// and linear, so a crossing lies where it is zero.
fn clip_half_plane(points: &[(f32, f32)], distance: impl Fn((f32, f32)) -> f32) -> Vec<(f32, f32)> {
    let inside = |point| distance(point) >= 0.0;
    let crossing = |p @ (x0, y0): (f32, f32), q @ (x1, y1): (f32, f32)| {
        let t = distance(p) / (distance(p) - distance(q));
        (x0 + (x1 - x0) * t, y0 + (y1 - y0) * t)
    };
    let mut clipped = Vec::with_capacity(points.len());
    let previous_points = points.iter().cycle().skip(points.len().saturating_sub(1));
    for (&current, &previous) in points.iter().zip(previous_points) {
        match (inside(previous), inside(current)) {
            (true, true) => clipped.push(current),
            (true, false) => clipped.push(crossing(previous, current)),
            (false, true) => {
                clipped.push(crossing(previous, current));
                clipped.push(current);
            }
            (false, false) => {}
        }
    }
    clipped
}

/// A filled polygon, wound counter-clockwise on screen whichever way `points` run:
/// FemtoVG draws a clockwise fill about a pixel fat (see `include_svg!`'s "Winding").
pub(crate) fn polygon(mut points: Vec<(f32, f32)>, color: Color) -> Draw {
    if runs_clockwise(&points) {
        points.reverse();
    }
    Draw::Path {
        points,
        paint: PathPaint::Fill(Fill::Solid(color)),
        closed: true,
        interpolation: Interpolation::Linear,
    }
}

/// With y pointing down, a positive shoelace sum turns clockwise on screen.
fn runs_clockwise(points: &[(f32, f32)]) -> bool {
    let twice_area: f32 = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(&(x0, y0), &(x1, y1))| x0 * y1 - x1 * y0)
        .sum();
    twice_area > 0.0
}

fn quarter_arc((cx, cy): (f32, f32), r: f32, start: f32) -> impl Iterator<Item = (f32, f32)> {
    (0..=CORNER_SEGMENTS).map(move |i| {
        let a = start + FRAC_PI_2 * f32::from(i) / f32::from(CORNER_SEGMENTS);
        (cx + r * a.cos(), cy + r * a.sin())
    })
}

/// A filled rounded rectangle as three bands and four corner discs,
/// rounder than a polygon could be.
pub(crate) fn rounded_rect(
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    radii: Radii,
    color: Color,
) -> Vec<Draw> {
    let (upper, lower) = radii.within(width, height);
    let a_circle =
        (upper - lower).abs() < f32::EPSILON && width <= 2.0 * upper && height <= 2.0 * upper;
    if a_circle {
        return vec![Draw::circle(
            left + width / 2.0,
            top + height / 2.0,
            upper,
            color,
        )];
    }
    let (right, bottom) = (left + width, top + height);
    let mut draws = vec![
        Draw::rect(left + upper, top, width - 2.0 * upper, upper, color),
        Draw::rect(left, top + upper, width, height - upper - lower, color),
        Draw::rect(
            left + lower,
            bottom - lower,
            width - 2.0 * lower,
            lower,
            color,
        ),
    ];
    draws.extend(
        [
            (left + upper, top + upper, upper),
            (right - upper, top + upper, upper),
            (left + lower, bottom - lower, lower),
            (right - lower, bottom - lower, lower),
        ]
        .map(|(cx, cy, r)| Draw::circle(cx, cy, r, color)),
    );
    draws
}

/// A square icon `size` across, centred on (`cx`, `cy`).
pub(crate) fn glyph(icon: Option<SvgId>, (cx, cy): (f32, f32), size: f32, color: Color) -> Draw {
    Draw::svg_id(cx - size / 2.0, cy - size / 2.0, size, size, icon, color).with_anti_alias()
}

#[cfg(test)]
mod tests {
    use bmc_ui::{Color, Draw};

    use super::{
        RIPPLE_SAG, SAME_POINT, clipped_ripple, polygon, rounded_outline, rounded_rect,
        runs_clockwise,
    };
    use crate::Theme;
    use crate::motion::RippleSample;
    use crate::shape::Radii;
    use crate::test_support::ripples;

    #[test]
    fn a_wide_ripple_stays_round() {
        let ripple = RippleSample {
            x: 1_000.0,
            y: 1_000.0,
            radius: 800.0,
            opacity: 1.0,
        };
        let room = rounded_outline((0.0, 0.0), 2_000.0, 2_000.0, Radii::new(20.0));
        let draws = [clipped_ripple(ripple, &Theme::default(), &room)];
        let [(_, points)] = ripples(&draws)
            .try_into()
            .expect("BUG: one ripple was drawn");
        let next = points.iter().cycle().skip(1);
        for (&(ax, ay), &(bx, by)) in points.iter().zip(next) {
            let middle = (ax.midpoint(bx), ay.midpoint(by));
            let sag = ripple.radius - (middle.0 - ripple.x).hypot(middle.1 - ripple.y);
            assert!(
                sag <= RIPPLE_SAG + 0.01,
                "an edge falls {sag} px inside the circle"
            );
        }
    }

    #[test]
    fn a_rounded_rect_narrower_than_its_rounding_stays_in_its_box() {
        let (width, height) = (30.0, 40.0);
        for draw in rounded_rect(
            0.0,
            0.0,
            width,
            height,
            Radii::new(20.0),
            Color::from_hex(0),
        ) {
            let (left, top, right, bottom) = if let Draw::Rect { x, y, w, h, .. } = draw {
                (x, y, x + w, y + h)
            } else if let Draw::Circle { cx, cy, r, .. } = draw {
                (cx - r, cy - r, cx + r, cy + r)
            } else {
                panic!("a rounded rect is rects and discs, not {draw:?}");
            };
            assert!(
                left >= 0.0 && top >= 0.0 && right <= width && bottom <= height,
                "({left}, {top})–({right}, {bottom}) spills out of {width} × {height}"
            );
        }
    }

    #[test]
    fn an_outline_narrower_than_its_rounding_stays_convex() {
        let outline = rounded_outline((0.0, 0.0), 48.0, 30.0, Radii::new(20.0));
        let turn = |(ax, ay): (f32, f32), (bx, by): (f32, f32), (cx, cy): (f32, f32)| {
            (bx - ax) * (cy - by) - (by - ay) * (cx - bx)
        };
        let count = outline.len();
        for (i, &here) in outline.iter().enumerate() {
            let next = outline[(i + 1) % count];
            let after = outline[(i + 2) % count];
            assert!(
                turn(here, next, after) <= 0.01,
                "the outline turns back at {next:?}, so clipping to it would go wrong"
            );
        }
    }

    #[test]
    fn a_rounded_outline_never_repeats_a_point() {
        for (width, height) in [(120.0, 48.0), (48.0, 48.0)] {
            let outline = rounded_outline((0.0, 0.0), width, height, Radii::new(24.0));
            let next = outline.iter().cycle().skip(1);
            for (&(ax, ay), &(bx, by)) in outline.iter().zip(next) {
                assert!(
                    (ax - bx).abs() >= SAME_POINT || (ay - by).abs() >= SAME_POINT,
                    "{width} × {height} repeats ({ax}, {ay})"
                );
            }
        }
    }

    #[test]
    fn a_rounded_outline_runs_counter_clockwise() {
        let outline = rounded_outline((0.0, 0.0), 120.0, 48.0, Radii::new(24.0));
        assert!(!runs_clockwise(&outline));
    }

    #[test]
    fn a_polygon_fills_counter_clockwise_whichever_way_its_points_run() {
        let clockwise = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let counter_clockwise: Vec<_> = clockwise.iter().rev().copied().collect();
        for points in [clockwise, counter_clockwise] {
            let Draw::Path { points, .. } = polygon(points, Color::from_hex(0xFFFFFF)) else {
                panic!("a polygon is a path");
            };
            assert!(!runs_clockwise(&points), "{points:?} runs clockwise");
        }
    }
}
