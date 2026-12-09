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

//! The overlay a tap shows: where the slideshow is, along the bottom edge,
//! and a back and a forward arrow at the sides.

use std::{f32::consts::FRAC_PI_2, num::NonZeroUsize};

use bmc_wasm_sdk::*;

use crate::fit::DrawRect;

/// The most photos the indicator draws as segments;
/// past it they shrink toward dots on the narrowest widget,
/// so it counts the photos in text instead.
pub const MAX_SEGMENTS: NonZeroUsize = NonZeroUsize::new(15).expect("BUG: fifteen is not zero");

/// The most photos one widget shows.
pub const MAX_PHOTOS: NonZeroUsize =
    NonZeroUsize::new(300).expect("BUG: three hundred is not zero");

// Fractions of the viewport's shorter side, with pixel floors.
const THICKNESS: f32 = 0.025;
const MIN_THICKNESS: f32 = 4.0;
const GAP: f32 = 0.012;
const MIN_GAP: f32 = 4.0;
const SIDE_INSET: f32 = 0.04;
const BOTTOM_INSET: f32 = 0.03;
const PAD: f32 = 0.02;
const MIN_PAD: f32 = 4.0;
const FONT: f32 = 0.06;
const MIN_FONT: f32 = 12.0;
const ARROW_CIRCLE: f32 = 0.14;
const MIN_ARROW_CIRCLE: f32 = 32.0;
const ARROW_INSET: f32 = 0.04;
const ARROW_STROKE: f32 = 0.012;
const MIN_ARROW_STROKE: f32 = 2.0;
/// Of the arrow circle's diameter.
const CHEVRON_HEIGHT: f32 = 0.4;

/// A character's rough advance, of the font size: the SDK cannot measure text.
const CHAR_WIDTH: f32 = 0.6;
const CORNER_STEPS: usize = 8;
/// Closer than this, two points of a path are one.
const SAME_POINT: f32 = 0.01;

const CONTAINER: Color = BLACK.with_alpha(0.45);
const CURRENT: Color = WHITE.with_alpha(0.95);
const OTHER: Color = WHITE.with_alpha(0.4);

/// Where the slideshow is, without its timing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub index: usize,
    pub count: NonZeroUsize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    count: NonZeroUsize,
    indicator: Indicator,
    arrows: Arrows,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Indicator {
    Segments(Segments),
    /// "6 / 30" on a pill as wide as the count's widest label,
    /// so it does not resize as the photo changes.
    Counter {
        pill: DrawRect,
        font: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Segments {
    pill: DrawRect,
    first_x: f32,
    y: f32,
    width: f32,
    thickness: f32,
    /// From one segment's left edge to the next one's.
    step: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Arrows {
    back_x: f32,
    forward_x: f32,
    y: f32,
    radius: f32,
    stroke: f32,
}

#[derive(Clone, Copy)]
enum End {
    Square,
    Round,
}

#[must_use]
#[expect(
    clippy::cast_precision_loss,
    reason = "a photo count and a label's length are at most a few hundred, exact in f32"
)]
pub fn layout(width: f32, height: f32, count: NonZeroUsize) -> Layout {
    let short = width.min(height);
    let pad = (short * PAD).max(MIN_PAD).round();
    let side = short * SIDE_INSET;
    // Whole pixel rows: an edge between two rows antialiases into a darker line.
    let bottom = (height - short * BOTTOM_INSET).round();
    let indicator = if count <= MAX_SEGMENTS {
        let thickness = (short * THICKNESS).max(MIN_THICKNESS).round();
        let gap = (short * GAP).max(MIN_GAP);
        let segments = count.get() as f32;
        let row = width - 2.0 * side;
        let segment_width = (row - (segments - 1.0) * gap) / segments;
        let y = bottom - thickness;
        Indicator::Segments(Segments {
            pill: DrawRect {
                x: side - pad,
                y: y - pad,
                width: row + 2.0 * pad,
                height: thickness + 2.0 * pad,
            },
            first_x: side,
            y,
            width: segment_width,
            thickness,
            step: segment_width + gap,
        })
    } else {
        let font = (short * FONT).max(MIN_FONT).round();
        let widest = label(count.get(), count).chars().count() as f32;
        let pill_width = widest * font * CHAR_WIDTH + 4.0 * pad;
        let pill_height = font + 2.0 * pad;
        Indicator::Counter {
            pill: DrawRect {
                x: (width - pill_width) / 2.0,
                y: bottom - pill_height,
                width: pill_width,
                height: pill_height,
            },
            font,
        }
    };
    let radius = (short * ARROW_CIRCLE).max(MIN_ARROW_CIRCLE) / 2.0;
    let inset = short * ARROW_INSET + radius;
    Layout {
        count,
        indicator,
        arrows: Arrows {
            back_x: inset,
            forward_x: width - inset,
            y: height / 2.0,
            radius,
            stroke: (short * ARROW_STROKE).max(MIN_ARROW_STROKE),
        },
    }
}

/// The overlay's draws in a canvas
/// whose left edge sits at `origin_x` in widget coordinates.
#[must_use]
pub fn draws(layout: &Layout, index: usize, origin_x: f32) -> Vec<Draw> {
    let mut draws = match &layout.indicator {
        Indicator::Segments(segments) => segment_draws(segments, layout.count, index, origin_x),
        Indicator::Counter { pill, font } => {
            counter_draws(*pill, *font, label(index + 1, layout.count), origin_x)
        }
    };
    draws.extend(arrow_draws(&layout.arrows, origin_x));
    draws
}

fn label(number: usize, count: NonZeroUsize) -> String {
    fmt!("{} / {}", number, count.get())
}

fn shifted(rect: DrawRect, origin_x: f32) -> DrawRect {
    DrawRect {
        x: rect.x - origin_x,
        ..rect
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a segment index is below MAX_SEGMENTS, exact in f32"
)]
fn segment_draws(
    segments: &Segments,
    count: NonZeroUsize,
    index: usize,
    origin_x: f32,
) -> Vec<Draw> {
    let last = count.get() - 1;
    let end = |outer: bool| if outer { End::Round } else { End::Square };
    let pill = capsule(
        shifted(segments.pill, origin_x),
        CONTAINER,
        End::Round,
        End::Round,
    );
    std::iter::once(pill)
        .chain((0..count.get()).map(|at| {
            let rect = DrawRect {
                x: segments.first_x + at as f32 * segments.step - origin_x,
                y: segments.y,
                width: segments.width,
                height: segments.thickness,
            };
            let fill = if at == index { CURRENT } else { OTHER };
            capsule(rect, fill, end(at == 0), end(at == last))
        }))
        .collect()
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the font size is a whole number of a few dozen px"
)]
fn counter_draws(pill: DrawRect, font: f32, label: String, origin_x: f32) -> Vec<Draw> {
    let pill = shifted(pill, origin_x);
    vec![
        capsule(pill, CONTAINER, End::Round, End::Round),
        Draw::text(
            pill.x + pill.width / 2.0,
            pill.y + pill.height / 2.0,
            label,
            style!(
                size: font as u32,
                weight: FontWeight::SEMIBOLD,
                color: CURRENT,
                align: TextAlign::Center,
                valign: VerticalAlign::Center,
                line_height: 1.0,
            ),
        ),
    ]
}

fn arrow_draws(arrows: &Arrows, origin_x: f32) -> Vec<Draw> {
    let half_height = arrows.radius * CHEVRON_HEIGHT;
    let half_width = half_height / 2.0;
    let cy = arrows.y;
    // `toward` is -1 for a chevron pointing left, 1 for one pointing right.
    let arrow = |cx: f32, toward: f32| {
        [
            Draw::circle(cx, cy, arrows.radius, CONTAINER),
            Draw::path(
                vec![
                    (cx - toward * half_width, cy - half_height),
                    (cx + toward * half_width, cy),
                    (cx - toward * half_width, cy + half_height),
                ],
                arrows.stroke,
                CURRENT,
                false,
                Interpolation::Linear,
            ),
        ]
    };
    arrow(arrows.back_x - origin_x, -1.0)
        .into_iter()
        .chain(arrow(arrows.forward_x - origin_x, 1.0))
        .collect()
}

/// A rectangle whose left and right ends are each square or a half circle,
/// as one polygon: a rect and two circles would double a translucent fill
/// where they overlap.
#[expect(
    clippy::cast_precision_loss,
    reason = "corner steps are a handful, exact in f32"
)]
fn capsule(rect: DrawRect, fill: Color, left: End, right: End) -> Draw {
    let DrawRect {
        x,
        y,
        width,
        height,
    } = rect;
    let radius = width.min(height) / 2.0;
    // Clockwise from the top right: each corner's arc centre,
    // the angle its arc starts at, its square point, and the end it belongs to.
    let corners = [
        (
            x + width - radius,
            y + radius,
            -FRAC_PI_2,
            (x + width, y),
            right,
        ),
        (
            x + width - radius,
            y + height - radius,
            0.0,
            (x + width, y + height),
            right,
        ),
        (
            x + radius,
            y + height - radius,
            FRAC_PI_2,
            (x, y + height),
            left,
        ),
        (x + radius, y + radius, 2.0 * FRAC_PI_2, (x, y), left),
    ];
    let mut points: Vec<(f32, f32)> = corners
        .iter()
        .flat_map(|&(cx, cy, start, square, end)| match end {
            End::Square => vec![square],
            End::Round => (0..=CORNER_STEPS)
                .map(|step| {
                    let angle = start + FRAC_PI_2 * step as f32 / CORNER_STEPS as f32;
                    (cx + radius * angle.cos(), cy + radius * angle.sin())
                })
                .collect(),
        })
        .collect();
    // Where a straight side has no length, two corners meet on one point,
    // and that zero-length edge spikes femtovg's antialiasing fringe.
    let same = |a: (f32, f32), b: (f32, f32)| {
        (a.0 - b.0).abs() < SAME_POINT && (a.1 - b.1).abs() < SAME_POINT
    };
    points.dedup_by(|a, b| same(*a, *b));
    if points.len() > 1 && same(points[0], points[points.len() - 1]) {
        points.pop();
    }
    Draw::fill_path(points, fill, false)
}

#[cfg(test)]
mod tests {
    use std::{num::NonZeroUsize, ops::RangeInclusive};

    use bmc_wasm_sdk::{Draw, Fill, PathPaint, wasm_test};

    use super::{Indicator, Layout, MAX_PHOTOS, MAX_SEGMENTS, MIN_GAP, Segments, draws, layout};
    use crate::fit::DrawRect;
    use crate::testing::anchors;

    /// A segment shorter than this many thicknesses reads as a dot.
    const MIN_SEGMENT_ASPECT: f32 = 1.5;
    /// Absorbs float rounding where a part is exactly as wide as its room.
    const TOLERANCE: f32 = 0.01;
    const MEDIUM: (f32, f32) = (638.0, 238.0);
    const SIX: NonZeroUsize = NonZeroUsize::new(6).expect("BUG: six is not zero");

    /// Every whole-pixel size the manifest admits.
    #[expect(
        clippy::cast_precision_loss,
        reason = "viewport sides are below 2^24 and exact in f32"
    )]
    fn admitted_sizes() -> impl Iterator<Item = (f32, f32)> {
        let manifest: serde_json::Value = serde_json::from_str(include_str!("../manifest.json"))
            .expect("BUG: the manifest is JSON");
        let bounds: Vec<(RangeInclusive<u64>, RangeInclusive<u64>)> =
            manifest["supported_viewports"]
                .as_array()
                .expect("BUG: the manifest lists its viewports")
                .iter()
                .map(|viewport| {
                    let side = |key: &str| {
                        viewport[key]
                            .as_u64()
                            .expect("BUG: a viewport bound is a whole pixel count")
                    };
                    (
                        side("min_width")..=side("max_width"),
                        side("min_height")..=side("max_height"),
                    )
                })
                .collect();
        bounds.into_iter().flat_map(|(widths, heights)| {
            widths.flat_map(move |width| {
                heights
                    .clone()
                    .map(move |height| (width as f32, height as f32))
            })
        })
    }

    fn segments(layout: &Layout) -> Segments {
        let Indicator::Segments(segments) = layout.indicator else {
            panic!("{layout:?} is not segments");
        };
        segments
    }

    fn indicator_pill(layout: &Layout) -> DrawRect {
        match layout.indicator {
            Indicator::Segments(segments) => segments.pill,
            Indicator::Counter { pill, .. } => pill,
        }
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "a segment index is below MAX_SEGMENTS, exact in f32"
    )]
    fn segment(segments: &Segments, at: usize) -> DrawRect {
        DrawRect {
            x: segments.first_x + at as f32 * segments.step,
            y: segments.y,
            width: segments.width,
            height: segments.thickness,
        }
    }

    fn inside(inner: DrawRect, outer: DrawRect) -> bool {
        inner.x >= outer.x - TOLERANCE
            && inner.y >= outer.y - TOLERANCE
            && inner.x + inner.width <= outer.x + outer.width + TOLERANCE
            && inner.y + inner.height <= outer.y + outer.height + TOLERANCE
    }

    fn widget(width: f32, height: f32) -> DrawRect {
        DrawRect {
            x: 0.0,
            y: 0.0,
            width,
            height,
        }
    }

    fn arrow_circle(layout: &Layout, cx: f32) -> DrawRect {
        let arrows = layout.arrows;
        DrawRect {
            x: cx - arrows.radius,
            y: arrows.y - arrows.radius,
            width: 2.0 * arrows.radius,
            height: 2.0 * arrows.radius,
        }
    }

    fn path_points(draw: &Draw) -> &[(f32, f32)] {
        let Draw::Path { points, .. } = draw else {
            panic!("{draw:?} is not a path");
        };
        points
    }

    fn path_fill(draw: &Draw) -> Fill {
        let Draw::Path {
            paint: PathPaint::Fill(fill),
            ..
        } = draw
        else {
            panic!("{draw:?} is not a filled path");
        };
        *fill
    }

    fn segment_paths(drawn: &[Draw], count: NonZeroUsize) -> &[Draw] {
        let after_the_pill = 1;
        &drawn[after_the_pill..after_the_pill + count.get()]
    }

    // Up to MAX_SEGMENTS the row must read as separate segments on the narrowest widget.
    #[wasm_test(
        fuel = 400e6,
        reason = "lays out the overlay at 234,252 viewport sizes"
    )]
    fn segments_stay_readable_inside_their_pill_at_every_size() {
        for (width, height) in admitted_sizes() {
            let overlay = layout(width, height, MAX_SEGMENTS);
            let row = segments(&overlay);
            let first = segment(&row, 0);
            let last = segment(&row, MAX_SEGMENTS.get() - 1);
            assert!(
                inside(row.pill, widget(width, height))
                    && inside(first, row.pill)
                    && inside(last, row.pill)
                    && row.width >= MIN_SEGMENT_ASPECT * row.thickness
                    && row.step - row.width >= MIN_GAP - TOLERANCE,
                "{overlay:?} at {width}x{height}: a segment is outside its pill, too short or too close"
            );
        }
    }

    #[wasm_test(
        fuel = 1600e6,
        reason = "lays out the counter at 234,252 viewport sizes"
    )]
    fn counter_stays_inside_the_widget_at_every_size() {
        for (width, height) in admitted_sizes() {
            let overlay = layout(width, height, MAX_PHOTOS);
            assert!(
                inside(indicator_pill(&overlay), widget(width, height)),
                "{overlay:?} leaves {width}x{height}"
            );
        }
    }

    #[wasm_test(
        fuel = 2400e6,
        reason = "lays out the overlay twice at 234,252 viewport sizes"
    )]
    fn arrows_stay_inside_the_widget_and_clear_of_the_indicator_at_every_size() {
        for (width, height) in admitted_sizes() {
            for count in [MAX_SEGMENTS, MAX_PHOTOS] {
                let overlay = layout(width, height, count);
                let pill_top = indicator_pill(&overlay).y;
                for cx in [overlay.arrows.back_x, overlay.arrows.forward_x] {
                    let circle = arrow_circle(&overlay, cx);
                    assert!(
                        inside(circle, widget(width, height))
                            && circle.y + circle.height < pill_top,
                        "{overlay:?} at {width}x{height}: an arrow leaves the widget or meets the indicator"
                    );
                }
            }
        }
    }

    #[wasm_test]
    fn indicator_turns_into_the_counter_past_max_segments() {
        let past = MAX_SEGMENTS
            .checked_add(1)
            .expect("BUG: fifteen plus one fits");

        assert_eq!(
            [MAX_SEGMENTS, past].map(|count| matches!(
                layout(MEDIUM.0, MEDIUM.1, count).indicator,
                Indicator::Segments(_)
            )),
            [true, false]
        );
    }

    // A fractional edge between two pixel rows antialiases into a darker line.
    #[wasm_test]
    fn segments_and_their_pill_sit_on_whole_pixel_rows() {
        let row = segments(&layout(317.0, 238.0, SIX));
        let edges = [
            row.y,
            row.y + row.thickness,
            row.pill.y,
            row.pill.y + row.pill.height,
        ];

        assert!(edges.iter().all(|edge| edge.fract() == 0.0), "{edges:?}");
    }

    #[wasm_test]
    fn segment_row_is_centred_on_the_widget() {
        let pill = segments(&layout(MEDIUM.0, MEDIUM.1, SIX)).pill;

        assert!(
            (pill.x + pill.width / 2.0 - MEDIUM.0 / 2.0).abs() < TOLERANCE,
            "{pill:?}"
        );
    }

    #[wasm_test]
    fn only_the_current_photos_segment_is_bright() {
        let drawn = draws(&layout(MEDIUM.0, MEDIUM.1, SIX), 2, 0.0);
        let alphas: Vec<u8> = segment_paths(&drawn, SIX)
            .iter()
            .map(|draw| {
                let Fill::Solid(color) = path_fill(draw) else {
                    panic!("{draw:?} is not a solid fill");
                };
                color.alpha()
            })
            .collect();
        let other = alphas[0];

        assert!(
            alphas[2] > other
                && alphas
                    .iter()
                    .enumerate()
                    .all(|(at, alpha)| at == 2 || *alpha == other),
            "{alphas:?}: the third segment is not the one bright one"
        );
    }

    // The row reads as one bar cut by gaps:
    // a square end keeps both its corner points, a round one neither.
    #[wasm_test]
    fn only_the_rows_outer_ends_are_round() {
        let overlay = layout(MEDIUM.0, MEDIUM.1, SIX);
        let row = segments(&overlay);
        let drawn = draws(&overlay, 0, 0.0);
        let has = |points: &[(f32, f32)], (x, y): (f32, f32)| {
            points
                .iter()
                .any(|(px, py)| (px - x).abs() < TOLERANCE && (py - y).abs() < TOLERANCE)
        };

        let corners: Vec<[bool; 4]> = segment_paths(&drawn, SIX)
            .iter()
            .enumerate()
            .map(|(at, draw)| {
                let DrawRect {
                    x,
                    y,
                    width,
                    height,
                } = segment(&row, at);
                let points = path_points(draw);
                [
                    (x, y),
                    (x, y + height),
                    (x + width, y),
                    (x + width, y + height),
                ]
                .map(|corner| has(points, corner))
            })
            .collect();
        let round_left = [false, false, true, true];
        let square = [true; 4];
        let round_right = [true, true, false, false];
        assert_eq!(
            corners,
            [round_left, square, square, square, square, round_right]
        );
    }

    // A repeated point is a zero-length edge,
    // which femtovg's antialiasing fringe draws as a thin spike.
    #[wasm_test]
    fn no_rounded_path_repeats_a_point() {
        for count in [NonZeroUsize::MIN, SIX, MAX_PHOTOS] {
            for draw in draws(&layout(MEDIUM.0, MEDIUM.1, count), 0, 0.0) {
                let Draw::Path {
                    points,
                    closed: true,
                    ..
                } = &draw
                else {
                    continue;
                };
                let repeats = points
                    .iter()
                    .zip(points.iter().cycle().skip(1))
                    .any(|(a, b)| (a.0 - b.0).abs() < TOLERANCE && (a.1 - b.1).abs() < TOLERANCE);
                assert!(!repeats, "{count} photos: {points:?} repeats a point");
            }
        }
    }

    #[wasm_test]
    fn counter_reads_the_photo_out_of_the_count() {
        let twenty = NonZeroUsize::new(20).expect("BUG: twenty is not zero");
        let drawn = draws(&layout(MEDIUM.0, MEDIUM.1, twenty), 5, 0.0);

        let texts: Vec<&str> = drawn
            .iter()
            .filter_map(|draw| match draw {
                Draw::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["6 / 20"]);
    }

    #[wasm_test]
    fn back_arrow_points_left_and_forward_arrow_right() {
        let drawn = draws(&layout(MEDIUM.0, MEDIUM.1, SIX), 0, 0.0);
        let chevrons: Vec<&[(f32, f32)]> = drawn
            .iter()
            .filter_map(|draw| match draw {
                Draw::Path {
                    points,
                    closed: false,
                    ..
                } => Some(points.as_slice()),
                _ => None,
            })
            .collect();
        let [back, forward] = chevrons.as_slice() else {
            panic!("expected two chevrons, got {chevrons:?}");
        };

        assert!(
            back[1].0 < back[0].0 && forward[1].0 > forward[0].0,
            "tips {back:?} and {forward:?}"
        );
    }

    #[wasm_test]
    fn overlay_shifts_left_by_the_canvas_origin() {
        for count in [SIX, MAX_PHOTOS] {
            let overlay = layout(1_280.0, 480.0, count);
            let in_widget: Vec<(f32, f32)> =
                draws(&overlay, 0, 0.0).iter().flat_map(anchors).collect();
            let in_right_half: Vec<(f32, f32)> =
                draws(&overlay, 0, 640.0).iter().flat_map(anchors).collect();

            assert_eq!(in_widget.len(), in_right_half.len());
            for ((widget_x, _), (canvas_x, _)) in in_widget.iter().zip(&in_right_half) {
                assert!(
                    (widget_x - canvas_x - 640.0).abs() < TOLERANCE,
                    "{count} photos: {widget_x} in the widget lands at {canvas_x} in the right half's canvas"
                );
            }
        }
    }

    // The overlay is laid out for at most MAX_PHOTOS;
    // a longer list would overflow it.
    #[wasm_test]
    fn settings_accept_at_most_the_photos_the_overlay_holds() {
        let manifest: serde_json::Value = serde_json::from_str(include_str!("../manifest.json"))
            .expect("BUG: the manifest is JSON");
        let max_items = manifest["params"]["photos"]["max_items"]
            .as_u64()
            .expect("BUG: the photos param caps its list");

        assert_eq!(
            usize::try_from(max_items).expect("BUG: a manifest cap fits usize"),
            MAX_PHOTOS.get()
        );
    }
}
