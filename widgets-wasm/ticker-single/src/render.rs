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

//! The wasm render path shared by both chart views: the palette, the
//! header row, the price formatting rule, and the status-message view.

pub mod candlestick;
pub mod sparkline;

use bmc_wasm_sdk::figure::{CldrUnit, Figure, Part};
use bmc_wasm_sdk::format::{Change, Trend};
use bmc_wasm_sdk::prelude::*;
use bmc_wasm_sdk::*;
use prices::closed_market::{CLOSED_CHART_ALPHA, pause_marker};
use prices::period::Period;

use crate::display::{SizeBand, band_for};
use crate::model::{IconStyle, Series, change_text, display_precision, icon_for};

const BACKGROUND: Color = BLACK;
const SYMBOL_COLOR: Color = Color::from_rgb(0xc6, 0xc6, 0xc6);
const QUOTE_CURRENCY_COLOR: Color = Color::from_rgb(0x8d, 0x8d, 0x8d);
const PRICE_COLOR: Color = Color::from_rgb(0xf4, 0xf4, 0xf4);
const TREND_UP: Color = Color::from_rgb(0x42, 0xbe, 0x65);
const TREND_DOWN: Color = Color::from_rgb(0xfa, 0x4d, 0x56);
const BADGE_BG_ALPHA: f32 = 0.15;
/// The fill under the sparkline is a faint wash of the trend color, fading
/// from 15% at the line's peak to a 2% tint at the bottom edge — matching the
/// reference design previews.
const CHART_FILL_TOP_ALPHA: f32 = 0.15;
const CHART_FILL_BOTTOM_ALPHA: f32 = 0.02;
/// At 1.6 lines the box clears the 1.4 line-height;
/// wrapping needs 2.8 lines and cannot start before the font shrinks below 4/7.
const PRICE_BOX_LINES: f32 = 1.6;
#[expect(
    clippy::cast_precision_loss,
    reason = "viewport and font sizes are small integers, exact in f32"
)]
fn header_height(band: &SizeBand) -> f32 {
    let header_line = band.header_font as f32 * 1.3;
    band.top_padding * 2.0 + band.icon_diameter.max(header_line)
}

fn fixed_width(width: f32) -> Node {
    col(props!(width: width), Vec::<Node>::new())
}

fn icon_node(icon: &IconStyle, diameter: f32, glyph_font: u32, closed: bool) -> Node {
    let mut draws = vec![
        Draw::circle(
            diameter / 2.0,
            diameter / 2.0,
            diameter / 2.0,
            Color::from_rgb(icon.rgb.0, icon.rgb.1, icon.rgb.2),
        ),
        Draw::text(
            diameter / 2.0,
            diameter / 2.0,
            icon.glyph.clone(),
            style!(
                size: glyph_font,
                weight: FontWeight::BOLD,
                color: WHITE,
                align: TextAlign::Center,
                valign: VerticalAlign::Center,
            ),
        ),
    ];
    if closed {
        draws.extend(pause_marker(diameter, SYMBOL_COLOR, BACKGROUND));
    }
    canvas(props!(width: diameter, height: diameter), draws)
}

fn badge_node(text_str: String, trend: Color, band: &SizeBand) -> Node {
    row(
        props!(background: trend.with_alpha(BADGE_BG_ALPHA), padding: band.badge_padding),
        [text(
            text_str,
            style!(size: band.header_font, weight: FontWeight::BOLD, color: trend),
        )],
    )
}

/// The shared header row: icon + symbol, then period label and change
/// badge right-aligned.
fn header_row(
    series: &Series,
    symbol: &str,
    period_label: &str,
    band: &SizeBand,
    change: &Change,
    closed: bool,
    header_h: f32,
) -> Node {
    let mut header_children = vec![fixed_width(band.edge_padding)];
    if let Some(icon) = icon_for(symbol) {
        header_children.push(icon_node(
            &icon,
            band.icon_diameter,
            band.glyph_font,
            closed,
        ));
        header_children.push(fixed_width(band.header_left_gap));
    }
    let (base, quote) = series.header_symbol(symbol);
    header_children.push(text(
        base.to_uppercase(),
        style!(size: band.header_font, weight: FontWeight::BOLD, color: SYMBOL_COLOR),
    ));
    if let Some(currency) = quote {
        header_children.push(fixed_width(band.header_left_gap));
        header_children.push(text(
            currency.to_uppercase(),
            style!(size: band.header_font, color: QUOTE_CURRENCY_COLOR),
        ));
    }
    header_children.push(spacer(1.0));
    if band.show_period {
        header_children.push(text(
            period_label,
            style!(size: band.header_font, color: SYMBOL_COLOR),
        ));
        header_children.push(fixed_width(band.header_right_gap));
    }
    header_children.push(badge_node(change_text(change), trend(change), band));
    header_children.push(fixed_width(band.edge_padding));
    row(
        props!(height: header_h, cross_align: CrossAlign::Center),
        header_children,
    )
}

/// The span a period charts, as the device language writes a duration: `7 days`.
#[must_use]
pub fn period_text(period: Period) -> String {
    let (count, unit) = match period {
        Period::H1 => (1.0, CldrUnit::DurationHour),
        Period::D1 => (1.0, CldrUnit::DurationDay),
        Period::D7 => (7.0, CldrUnit::DurationDay),
        Period::Mo1 => (1.0, CldrUnit::DurationMonth),
    };
    Figure::new(count, Part::cldr(unit), 0)
        .format_text()
        .unwrap_or_default()
}

/// The price per [`display_precision`].
fn price_text(symbol: &str, value: f64, decimals: Option<usize>) -> String {
    prices::format::price_text(value, display_precision(symbol, value, decimals))
}

fn trend(change: &Change) -> Color {
    match change.trend {
        Trend::Rises | Trend::Flat => TREND_UP,
        Trend::Falls => TREND_DOWN,
    }
}

/// What a symbol shows when its data cannot be drawn.
#[must_use]
pub fn unavailable_view(symbol: &str, ws: WidgetSize) -> Node {
    message_view(&fmt!("{symbol} unavailable"), ws)
}

#[must_use]
pub fn message_view(message: &str, ws: WidgetSize) -> Node {
    let band = band_for(ws.variant).scaled(ws.fit());
    #[expect(
        clippy::cast_precision_loss,
        reason = "viewport dimensions are <= 1280, exact in f32"
    )]
    let (w, h) = (ws.width as f32, ws.height as f32);
    col(
        props!(background: BACKGROUND, width: w, height: h, cross_align: CrossAlign::Center),
        [
            spacer(1.0),
            text(
                message,
                style!(size: band.header_font, color: SYMBOL_COLOR, align: TextAlign::Center),
            ),
            spacer(1.0),
        ],
    )
}

#[cfg(test)]
mod tests {
    use bmc_wasm_sdk::wasm_test;

    use super::*;

    #[wasm_test]
    fn a_period_reads_as_the_span_it_charts() {
        assert_eq!(
            Period::ALL.map(period_text),
            ["1 hr", "1 day", "7 days", "1 mth"].map(|text| text.replace(' ', typography::NBSP))
        );
    }
}
