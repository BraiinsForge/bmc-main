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

//! The sparkline view: header row on top, a canvas below drawing the
//! bottom-anchored sparkline with the tile-centered price over it.

use super::*;
use prices::chart;

const CHART_STROKE: f32 = 2.0;
const CHART_INSET: f32 = 2.0;
/// The sparkline band fills the bottom fraction of the tile, the price number
/// floating over it — matching the legacy bitcoin ticker's `0.6 × height` graph.
const CHART_HEIGHT_FRACTION: f32 = 0.6;

/// The loaded view: header on top, sparkline + price on a canvas below.
/// `decimals` fixes the price's fraction digits; `None` keeps the shared rule.
#[must_use]
pub fn series_view(
    series: &Series,
    symbol: &str,
    period_label: &str,
    decimals: Option<usize>,
    ws: WidgetSize,
) -> Node {
    let band = band_for(ws.variant).scaled(ws.fit());
    #[expect(
        clippy::cast_precision_loss,
        reason = "viewport dimensions are <= 1280, exact in f32"
    )]
    let (w, h) = (ws.width as f32, ws.height as f32);
    let Some(change) = prices::format::change(series.change_pct) else {
        return unavailable_view(symbol, ws);
    };
    let trend = trend(&change);
    let closed = series.is_closed_marked(symbol);
    let alpha = if closed { CLOSED_CHART_ALPHA } else { 1.0 };

    let header_h = header_height(&band);
    let canvas_h = (h - header_h).max(0.0);
    let header = super::header_row(
        series,
        symbol,
        period_label,
        &band,
        &change,
        closed,
        header_h,
    );

    // ── chart + price canvas ────────────────────────────────────────────
    let mut draws = Vec::new();
    let chart_height = (h * CHART_HEIGHT_FRACTION).min(canvas_h);
    let raw_line = chart::series_points(&series.sparkline_series(), w, chart_height, CHART_INSET);
    if raw_line.len() >= 2 {
        let y0 = canvas_h - chart_height;
        let line: Vec<(f32, f32)> = raw_line.iter().map(|&(x, y)| (x, y + y0)).collect();
        let mut area = line.clone();
        area.push((w, canvas_h));
        area.push((0.0, canvas_h));
        draws.push(fill!(
            area,
            linear: (
                trend.with_alpha(CHART_FILL_TOP_ALPHA * alpha),
                trend.with_alpha(CHART_FILL_BOTTOM_ALPHA * alpha)
            )
        ));
        draws.push(path!(line, stroke: CHART_STROKE, color: trend.with_alpha(alpha)));
    }
    // Above 1000 a price loses its decimals but its digits grow without bound
    // (BTC-KRW reaches nine), so tile width runs out before font size does.
    let price_center_y = h / 2.0 - header_h;
    #[expect(
        clippy::cast_precision_loss,
        reason = "font sizes are small integers, exact in f32"
    )]
    let price_box_h = band.price_font as f32 * PRICE_BOX_LINES;
    draws.push(Draw::autofit_text(
        band.edge_padding,
        price_center_y - price_box_h / 2.0,
        (w - band.edge_padding * 2.0).max(1.0),
        price_box_h,
        super::price_text(symbol, series.current, decimals),
        style!(
            size: band.price_font,
            weight: FontWeight::BOLD,
            color: PRICE_COLOR,
            align: TextAlign::Center,
            valign: VerticalAlign::Center,
        ),
    ));

    col(
        props!(background: BACKGROUND, width: w, height: h),
        [header, canvas(props!(width: w, height: canvas_h), draws)],
    )
}

#[cfg(test)]
mod tests {
    use bmc_wasm_sdk::wasm_test;

    use super::*;
    use prices::candle::CandleBar;

    fn series() -> Series {
        Series {
            bars: vec![CandleBar {
                t_secs: 0,
                open: 90.0,
                high: 105.0,
                low: 85.0,
                close: 100.0,
                volume: None,
            }],
            current: 120.0,
            change_pct: 100.0 / 3.0,
            quote_currency: Some("USD".to_owned()),
            market_open: true,
        }
    }

    fn canvas_draws(node: Node) -> Vec<Draw> {
        let Node::Column(_, children) = node else {
            panic!("BUG: sparkline root must be a column");
        };
        let Some(Node::Canvas { draws, .. }) = children.into_iter().nth(1) else {
            panic!("BUG: sparkline chart must follow the header");
        };
        draws
    }

    fn icon_draws(node: Node) -> Vec<Draw> {
        let Node::Column(_, children) = node else {
            panic!("BUG: sparkline root must be a column");
        };
        let Some(Node::Row(_, header)) = children.into_iter().next() else {
            panic!("BUG: the header row must lead the sparkline");
        };
        let Some(Node::Canvas { draws, .. }) = header.into_iter().nth(1) else {
            panic!("BUG: the icon canvas must follow the header's edge padding");
        };
        draws
    }

    /// A draw reduced to what the marker pins down: shape, geometry and color.
    #[derive(Debug, PartialEq)]
    enum Shape {
        Circle(f32, f32, f32, Fill),
        Rect(f32, f32, f32, f32, Fill),
        Glyph(Color),
        Other,
    }

    fn shapes(draws: &[Draw]) -> Vec<Shape> {
        draws
            .iter()
            .map(|draw| {
                if let Draw::Circle { cx, cy, r, fill } = draw {
                    return Shape::Circle(*cx, *cy, *r, *fill);
                }
                if let Draw::Rect { x, y, w, h, fill } = draw {
                    return Shape::Rect(*x, *y, *w, *h, *fill);
                }
                if let Draw::Text { style, .. } = draw {
                    return Shape::Glyph(style.color);
                }
                Shape::Other
            })
            .collect()
    }

    fn header_text_colors(node: &Node) -> Vec<Color> {
        fn collect(node: &Node, colors: &mut Vec<Color>) {
            match node {
                Node::Column(_, children) | Node::Row(_, children) | Node::Center(_, children) => {
                    for child in children {
                        collect(child, colors);
                    }
                }
                Node::Paragraph { base_style, .. } => colors.push(base_style.color),
                Node::Canvas { draws, .. } => {
                    colors.extend(draws.iter().filter_map(|draw| {
                        let Draw::Text { style, .. } = draw else {
                            return None;
                        };
                        Some(style.color)
                    }));
                }
                _ => {}
            }
        }

        let Node::Column(_, children) = node else {
            panic!("BUG: sparkline root must be a column");
        };
        let Some(header) = children.first() else {
            panic!("BUG: the header row must lead the sparkline");
        };
        let mut colors = Vec::new();
        collect(header, &mut colors);
        colors
    }

    fn chart_stroke_color(draws: &[Draw]) -> Color {
        draws
            .iter()
            .find_map(|draw| {
                let Draw::Path {
                    paint: PathPaint::Stroke { color, .. },
                    ..
                } = draw
                else {
                    return None;
                };
                Some(*color)
            })
            .expect("BUG: the sparkline must contain a stroked path")
    }

    #[wasm_test]
    fn a_closed_instrument_wears_a_pause_marker_instead_of_dimming() {
        let ws = WidgetSize::from_dimensions(1_280, 480);
        let d = band_for(ws.variant).scaled(ws.fit()).icon_diameter;
        let mut closed = series();
        closed.market_open = false;

        let open_icon = shapes(&icon_draws(series_view(
            &series(),
            "BTC-USD",
            "1D",
            None,
            ws,
        )));
        let closed_icon = shapes(&icon_draws(series_view(&closed, "BTC-USD", "1D", None, ws)));

        assert_eq!(
            closed_icon[..open_icon.len()],
            open_icon[..],
            "the marker covers the instrument icon instead of dimming it"
        );

        let expected_marker = shapes(&pause_marker(d, SYMBOL_COLOR, BACKGROUND));
        assert_eq!(
            closed_icon[open_icon.len()..],
            expected_marker,
            "the disc paints under a two-bar pause glyph"
        );
    }

    #[wasm_test]
    fn a_change_the_language_cannot_write_shows_the_symbol_unavailable() {
        let ws = WidgetSize::from_dimensions(1_280, 480);
        let mut broken = series();
        broken.change_pct = f64::NAN;
        assert_eq!(
            format!("{:?}", series_view(&broken, "BTC-USD", "1D", None, ws)),
            format!("{:?}", unavailable_view("BTC-USD", ws))
        );
    }

    #[wasm_test]
    fn a_change_is_coloured_as_its_text_reads() {
        let ws = WidgetSize::from_dimensions(1_280, 480);
        let stroke = |change_pct| {
            let mut s = series();
            s.change_pct = change_pct;
            chart_stroke_color(&canvas_draws(series_view(&s, "BTC-USD", "1D", None, ws)))
        };
        assert_eq!(stroke(-0.04), TREND_UP, "rounds to an unsigned zero");
        assert_eq!(stroke(-2.81), TREND_DOWN);
    }

    #[wasm_test]
    fn a_closed_instrument_dims_only_the_chart() {
        let ws = WidgetSize::from_dimensions(1_280, 480);
        let open = series();
        let mut closed = series();
        closed.market_open = false;
        let open_node = series_view(&open, "BTC-USD", "1D", None, ws);
        let closed_node = series_view(&closed, "BTC-USD", "1D", None, ws);

        assert_eq!(
            chart_stroke_color(&canvas_draws(open_node.clone())),
            TREND_UP
        );
        assert_eq!(
            chart_stroke_color(&canvas_draws(closed_node.clone())),
            TREND_UP.with_alpha(CLOSED_CHART_ALPHA)
        );
        assert_eq!(
            header_text_colors(&open_node),
            header_text_colors(&closed_node),
            "closed-market alpha must not dim the header"
        );
    }

    #[wasm_test]
    #[expect(
        clippy::cast_precision_loss,
        reason = "viewport and font sizes are small integers, exact in f32"
    )]
    fn the_price_shrinks_to_the_tile_rather_than_being_sliced() {
        let ws = WidgetSize::from_dimensions(1_280, 480);
        let draws = canvas_draws(series_view(&series(), "BTC-USD", "1D", None, ws));
        let band = band_for(ws.variant).scaled(ws.fit());
        let boxes: Vec<_> = draws
            .iter()
            .filter_map(|draw| {
                let Draw::AutofitText {
                    box_width,
                    box_height,
                    style,
                    ..
                } = draw
                else {
                    return None;
                };
                Some((*box_width, *box_height, style.size))
            })
            .collect();

        let [(box_width, box_height, size)] = boxes[..] else {
            panic!("BUG: the sparkline must autofit exactly one price");
        };
        assert_eq!(size, band.price_font);
        assert!(
            (box_width - (ws.width as f32 - band.edge_padding * 2.0)).abs() < f32::EPSILON,
            "the price spans the tile between its edge paddings before it shrinks"
        );
        let one_line = band.price_font as f32 * 1.4;
        assert!(
            box_height >= one_line && box_height < one_line * 2.0,
            "a second authored-size line must not fit in the autofit box"
        );
    }
}
