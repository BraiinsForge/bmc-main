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

//! Ticker Single's sparkline and candlestick views at every design size.

use bmc_gallery::prelude::*;
use bmc_wasm_sdk::{SizeVariant, WidgetSize};
use prices::candle::{CandleBar, Candles};
use prices::period::Period;
use ticker_single::model::Series;
use ticker_single::render::{candlestick, period_text, sparkline};

scene_meta! { title: "Widgets / Tickers / Ticker Single" }

#[derive(Clone, Copy)]
enum Viewport {
    Variant(SizeVariant),
    Dimensions(u32, u32),
}

const VIEWPORTS: [(Viewport, &str); 5] = [
    (Viewport::Variant(SizeVariant::Full), "Fullscreen"),
    (Viewport::Variant(SizeVariant::Large), "Large"),
    (Viewport::Variant(SizeVariant::Medium), "Medium"),
    (Viewport::Variant(SizeVariant::Small), "Small"),
    (Viewport::Dimensions(480, 320), "BMM101"),
];

/// Midnight UTC, so hourly bars open on whole hours.
const FIRST_BAR_SECS: i64 = 1_699_920_000;

/// How far the trend moves the price from the first cycle
/// to the last, below the lowest sample.
const WINDOW_DRIFT: f64 = 48.0;

/// The six sample candles, repeated and stepped once a cycle,
/// so a period's chart has bars across its whole window.
fn sample_series(market_open: bool, falling: bool, period: Period) -> Series {
    let (cycles, step_secs): (u32, i64) = match period {
        Period::H1 => (10, 60),
        Period::D1 => (4, 3_600),
        Period::D7 => (7, 4 * 3_600),
        Period::Mo1 => (5, 24 * 3_600),
    };
    let drift = if falling { -WINDOW_DRIFT } else { WINDOW_DRIFT };
    let swing = drift / f64::from(cycles - 1);
    let pattern = sample_candles(falling);
    let bars = (0..cycles)
        .flat_map(|cycle| {
            pattern
                .iter()
                .zip(0_u32..)
                .map(move |(c, slot)| (cycle, slot, *c))
        })
        .zip(0_i64..)
        .map(|((cycle, slot, (open, high, low, close)), i)| {
            let shift = swing * f64::from(cycle);
            CandleBar {
                t_secs: FIRST_BAR_SECS + i * step_secs,
                open: open + shift,
                high: high + shift,
                low: low + shift,
                close: close + shift,
                volume: Some(1_000.0 + f64::from(slot) * 100.0),
            }
        })
        .collect();
    let mut series = Series::from_candles(Candles {
        bars,
        quote_currency: Some("USD".to_owned()),
    })
    .expect("BUG: the gallery fixture contains candles");
    series.set_market_open(Some(market_open));
    series
}

fn sample_candles(falling: bool) -> [(f64, f64, f64, f64); 6] {
    if falling {
        [
            (112.0, 113.0, 108.0, 109.0),
            (109.0, 111.0, 105.0, 106.0),
            (106.0, 108.0, 103.0, 105.0),
            (105.0, 106.0, 101.0, 102.0),
            (102.0, 104.0, 98.0, 100.0),
            (100.0, 102.0, 97.0, 99.0),
        ]
    } else {
        [
            (98.0, 103.0, 97.0, 101.0),
            (101.0, 106.0, 100.0, 105.0),
            (105.0, 107.0, 102.0, 103.0),
            (103.0, 109.0, 102.0, 108.0),
            (108.0, 112.0, 106.0, 110.0),
            (110.0, 113.0, 107.0, 109.0),
        ]
    }
}

fn widget_size(viewport: Viewport) -> WidgetSize {
    match viewport {
        Viewport::Variant(variant) => WidgetSize {
            variant,
            width: variant.width(),
            height: variant.height(),
        },
        Viewport::Dimensions(width, height) => WidgetSize::from_dimensions(width, height),
    }
}

#[scene(default)]
fn ticker_single(ctx: &mut SceneCtx, ui: &mut Ui) {
    let market_open = ctx.toggle("Market open", true).get();
    let candlestick = ctx.radio("View", &["Sparkline", "Candlestick"], 0).get() == 1;
    let falling = ctx.radio("Trend", &["Rising", "Falling"], 0).get() == 1;
    let windows: Vec<&str> = Period::ALL.iter().map(|p| p.window()).collect();
    let week = Period::ALL
        .iter()
        .position(|p| *p == Period::D7)
        .expect("BUG: Period::ALL holds the week");
    let period = Period::ALL[ctx.radio("Period", &windows, week).get()];
    system_settings(ctx);
    ctx.wrapping_flow(
        ui,
        VIEWPORTS.into_iter().map(|(viewport, label)| {
            let size = widget_size(viewport);
            titled(label, (size.width, size.height), move || {
                let series = sample_series(market_open, falling, period);
                if candlestick {
                    candlestick::series_view(
                        &series,
                        "AAPL",
                        period,
                        &period_text(period),
                        None,
                        size,
                    )
                } else {
                    sparkline::series_view(&series, "AAPL", &period_text(period), None, size)
                }
            })
        }),
    );
}
