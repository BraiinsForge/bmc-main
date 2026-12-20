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

use crate::{
    display,
    screens::{bar, icons},
    weather_code,
};

use bmc_wasm_sdk::types::Temperature;
use bmc_wasm_sdk::*;

// Dark-theme design tokens, mirrored from the deckfeeder weather widget:
// `--text-primary` #f4f4f4, `--text-secondary` #c6c6c6, `--border-subtle` #525252.
pub(super) const TEXT_PRIMARY: Color = GRAY_10;
pub(super) const TEXT_SECONDARY: Color = GRAY_30;
pub(super) const BORDER: Color = GRAY_70;

fn weekday(rfc3339: &str) -> String {
    crate::model::weekday_name(rfc3339).unwrap_or_else(|| display::NOT_AVAILABLE.to_owned())
}

/// A multi-color weather condition icon. `TRANSPARENT` keeps the SVG's
/// authored fills (cloud gray, sun yellow, rain blue) intact.
#[must_use]
pub(super) fn weather_icon(id: weather_code::IconId, size: f32) -> Node {
    canvas(
        props!(width: size, height: size),
        vec![Draw::svg_contain(icons::icon_svg(id), size, TRANSPARENT)],
    )
}

/// A single-path glyph tinted with `color` (sun-times, temp arrows).
#[must_use]
pub(super) fn glyph(svg: &'static Svg, size: f32, color: Color) -> Node {
    canvas(
        props!(width: size, height: size),
        vec![Draw::svg_contain(svg, size, color)],
    )
}

/// Weather-widget text: like `text()` but with deckfeeder's container-wide
/// `line-height: 1`, so large glyphs don't carry the SDK's default 1.4
/// leading (which otherwise bloats vertical spacing and overflows layouts).
#[must_use]
pub(super) fn txt(content: impl Into<String>, size: u32, weight: FontWeight, color: Color) -> Node {
    text(
        content,
        style!(size: size, weight: weight, color: color, line_height: 1.0),
    )
}

/// The location's display name, a server string of any length,
/// ended in `…` where its box, or `max_width` when given, runs out.
#[must_use]
pub(super) fn location(name: &str, size: u32, max_width: Option<u32>) -> Node {
    text(
        name.to_owned(),
        style!(
            size: size,
            weight: FontWeight::REGULAR,
            color: TEXT_SECONDARY,
            line_height: 1.0,
            max_width: max_width.unwrap_or(0),
            text_overflow: TextOverflow::Ellipsis,
        ),
    )
}

/// A fixed-width forecast temperature cell (deckfeeder's
/// `.forecast-temp { width: 4ch }`). The constant width keeps the day icons
/// and sliders aligned across rows regardless of digit count — a bare text
/// node sizes to its content, so the box has to come from a container.
/// `align_right` hugs the value to the slider (low temp); otherwise it is
/// left-aligned (high temp).
fn temp_box(value: String, align_right: bool, style: ForecastRowStyle) -> Node {
    let label = txt(
        value,
        style.temperature_size,
        FontWeight::SEMIBOLD,
        TEXT_PRIMARY,
    );
    let children = if align_right {
        vec![spacer(1.0), label]
    } else {
        vec![label, spacer(1.0)]
    };
    row(
        props!(width: style.temperature_cell_width, cross_align: CrossAlign::Center),
        children,
    )
}

/// The closest a strip lets two hours sit, however wide their figures run.
const HOUR_STRIP_MIN_GAP: f32 = 8.0;

/// The hour cells spread across the strip, or `--` when the forecast has none.
#[must_use]
pub(super) fn hour_strip(cells: Vec<Node>) -> Node {
    if cells.is_empty() {
        return row(
            props!(cross_align: CrossAlign::Center),
            [txt(
                display::NOT_AVAILABLE.to_string(),
                24,
                FontWeight::REGULAR,
                TEXT_SECONDARY,
            )],
        );
    }
    row(
        props!(
            cross_align: CrossAlign::Center,
            justify_content: Justify::SpaceBetween,
            gap: HOUR_STRIP_MIN_GAP
        ),
        cells,
    )
}

#[derive(Clone, Copy)]
pub struct HourStyle {
    pub label_size: u32,
    pub icon: f32,
    pub gap: f32,
    /// `u16`, the type autofit takes its range in.
    pub temperature_size: u16,
    /// Room for English's widest temperature at the size the unit gives it.
    /// A language that writes it wider draws it smaller, down to `HOUR_TEMPERATURE_FLOOR`.
    pub temperature_width: f32,
    pub temp_weight: FontWeight,
}

/// The smallest share of its size an hour's temperature shrinks to.
const HOUR_TEMPERATURE_FLOOR: f32 = 0.75;

/// Three-digit Fahrenheit hours would crowd a strip at full size.
const FAHRENHEIT_TEMPERATURE_SCALE: f32 = 0.875;

/// `size` scaled by `share`, never below 1 px.
fn scale_size(size: u16, share: f32) -> u16 {
    debug_assert!(
        share > 0.0 && share <= 1.0,
        "a share keeps the size within a u16"
    );
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "share is in (0, 1], so the scaled size is a small non-negative value"
    )]
    let scaled = (f32::from(size) * share).round() as u16;
    scaled.max(1)
}

impl HourStyle {
    /// This style with its temperatures sized
    /// for the unit the owner chose.
    #[must_use]
    pub fn for_temperature_unit(self) -> Self {
        if system::current().temperature_unit() == Some(system::TemperatureUnit::Fahrenheit) {
            Self {
                temperature_size: scale_size(self.temperature_size, FAHRENHEIT_TEMPERATURE_SCALE),
                ..self
            }
        } else {
            self
        }
    }
}

#[must_use]
pub fn hour_cell(entry: &crate::model::HourEntry, tz: Option<&Tz>, style: HourStyle) -> Node {
    let icon_id = weather_code::icon_id(entry.weather_code, entry.is_day);
    col(
        props!(cross_align: CrossAlign::Center, gap: style.gap),
        [
            hour_mark(entry.at, tz, style.label_size),
            weather_icon(icon_id, style.icon),
            hour_temperature(entry.temperature, style),
        ],
    )
}

/// One line, so a wide figure shrinks
/// rather than wrapping the strip taller.
fn hour_temperature(temperature: Temperature, style: HourStyle) -> Node {
    let height = f32::from(style.temperature_size);
    let floor = scale_size(style.temperature_size, HOUR_TEMPERATURE_FLOOR);
    canvas(
        props!(width: style.temperature_width, height: height),
        [Draw::autofit_text_ranged(
            0.0,
            0.0,
            style.temperature_width,
            height,
            display::temperature_bare(temperature),
            style!(
                size: u32::from(style.temperature_size),
                weight: style.temp_weight,
                color: TEXT_PRIMARY,
                line_height: 1.0,
                align: TextAlign::Center,
            ),
            AutoFit::Shrink,
            floor,
            0,
        )],
    )
}

/// A sunrise or sunset time: the time at `time_size`,
/// and on a 12-hour clock its day period, smaller and secondary, where the language puts it.
#[must_use]
pub(super) fn clock_reading(
    at: Option<SystemTime>,
    tz: Option<&Tz>,
    time_size: u32,
    day_period_size: u32,
    weight: FontWeight,
) -> Node {
    let children = display::clock_pieces(at, tz, format::TimePrecision::Minute)
        .into_iter()
        .map(|piece| match piece {
            display::ClockPiece::Time(time) => txt(time, time_size, weight, TEXT_PRIMARY),
            display::ClockPiece::DayPeriod(period) => {
                txt(period, day_period_size, FontWeight::REGULAR, TEXT_SECONDARY)
            }
        });
    row(props!(cross_align: CrossAlign::Center, gap: 4.0), children)
}

/// The hourly strip's mark, which always falls on the hour,
/// its day period smaller so a dense strip of them still fits.
fn hour_mark(at: Option<SystemTime>, tz: Option<&Tz>, size: u32) -> Node {
    let children = display::clock_pieces(at, tz, format::TimePrecision::Hour)
        .into_iter()
        .map(|piece| match piece {
            display::ClockPiece::Time(hour) => txt(hour, size, FontWeight::REGULAR, TEXT_SECONDARY),
            display::ClockPiece::DayPeriod(period) => txt(
                period,
                hour_mark_day_period_size(size),
                FontWeight::REGULAR,
                TEXT_SECONDARY,
            ),
        });
    row(props!(cross_align: CrossAlign::Center, gap: 2.0), children)
}

/// An hour mark's day period, two thirds its hour's size.
fn hour_mark_day_period_size(hour_size: u32) -> u32 {
    hour_size * 2 / 3
}

#[derive(Clone, Copy)]
pub struct ForecastRowStyle {
    pub row_gap: f32,
    pub label_size: u32,
    pub icon_size: f32,
    pub temperature_size: u32,
    pub temperature_cell_width: f32,
    pub bar_width: f32,
    pub bar_height: f32,
}

impl ForecastRowStyle {
    pub const LARGE: Self = Self {
        row_gap: 12.0,
        label_size: 24,
        icon_size: 40.0,
        temperature_size: 32,
        temperature_cell_width: 80.0,
        bar_width: 140.0,
        bar_height: 16.0,
    };
}

#[must_use]
pub fn forecast_row(
    day: &crate::model::DayForecast,
    is_today: bool,
    range: &crate::model::ForecastRange,
    today_marker: Option<Temperature>,
    style: ForecastRowStyle,
) -> Node {
    let label = if is_today {
        "Today".to_string()
    } else {
        weekday(&day.time_rfc3339)
    };
    let icon = weather_code::icon_id(day.weather_code, true);
    // Day name on the left; the flexible spacer pins the icon to the right
    // edge of the label area, just before the temperatures (deckfeeder's
    // `.day-label { justify-content: space-between }`). The icon + temps +
    // bar form a fixed-width group, so the icons also line up in one column.
    row(
        props!(cross_align: CrossAlign::Center, gap: style.row_gap),
        [
            text(
                label,
                style!(
                    size: style.label_size,
                    weight: FontWeight::SEMIBOLD,
                    color: TEXT_PRIMARY,
                    line_height: 1.0,
                    text_transform: TextTransform::FirstLetter,
                ),
            ),
            spacer(1.0),
            weather_icon(icon, style.icon_size),
            temp_box(display::temperature_bare(day.min), true, style),
            bar::forecast_bar(
                style.bar_width,
                style.bar_height,
                range,
                day.min,
                day.max,
                today_marker,
            ),
            temp_box(display::temperature_bare(day.max), false, style),
        ],
    )
}
