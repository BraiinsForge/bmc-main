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

//! Digital clock render mode — big numerals with an optional header
//! (date + timezone) and a fixed-height footer (day period or alarm).
//! BMM101's frame instead carries the timezone alone above the numerals
//! and the numeric date alone below, with the day period beside them.

use bmc_wasm_sdk::prelude::*;
use bmc_wasm_sdk::*;
use clocks::alarm;

use crate::manifest_params::Params;
use crate::model::{Frame, SizeBucket};
use crate::screens::parts::{
    ClockPalette, TzLabel, font_weight, push_tz_caption, resolve_tz_for_label, time_font_family,
};

// ── Per-size template parameters ───────────────────────────────────────

#[derive(Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "fixed per-size tables encode several independent display toggles"
)]
pub(crate) struct DigitalSizeParams {
    time_font_size: u16,
    header_font_size: u16,
    ampm_font_size: u16,
    top_padding: f32,
    bottom_padding: f32,
    /// Gap between the date and timezone spans in the header row.
    /// Small uses a tight value so a long city name (e.g. "Bahia Banderas")
    /// fits inside the 317px viewport without spilling.
    header_gap: f32,
    /// Maximum lines the flex-wrapped header row may grow to.
    /// Small reserves 2 so a long "City (UTC±HH:MM)" tz can drop below
    /// the date instead of overflowing into the time row.
    header_max_lines: u8,
    show_year: bool,
    show_weekday: bool,
    show_alarm: bool,
    ampm_inline: bool,
}

const DIGITAL_FULL: DigitalSizeParams = DigitalSizeParams {
    time_font_size: 200,
    header_font_size: 40,
    ampm_font_size: 40,
    top_padding: 32.0,
    bottom_padding: 32.0,
    header_gap: 80.0,
    header_max_lines: 1,
    show_year: true,
    show_weekday: true,
    show_alarm: true,
    ampm_inline: true,
};

const DIGITAL_LARGE: DigitalSizeParams = DigitalSizeParams {
    time_font_size: 120,
    header_font_size: 32,
    ampm_font_size: 32,
    top_padding: 16.0,
    bottom_padding: 16.0,
    header_gap: 32.0,
    header_max_lines: 1,
    show_year: true,
    show_weekday: true,
    show_alarm: false,
    ampm_inline: false,
};

const DIGITAL_MEDIUM: DigitalSizeParams = DigitalSizeParams {
    time_font_size: 96,
    header_font_size: 24,
    ampm_font_size: 24,
    top_padding: 16.0,
    bottom_padding: 16.0,
    header_gap: 80.0,
    header_max_lines: 1,
    show_year: true,
    show_weekday: true,
    show_alarm: false,
    ampm_inline: false,
};

const DIGITAL_SMALL: DigitalSizeParams = DigitalSizeParams {
    time_font_size: 64,
    header_font_size: 24,
    ampm_font_size: 24,
    top_padding: 16.0,
    bottom_padding: 16.0,
    header_gap: 8.0,
    header_max_lines: 2,
    show_year: false,
    show_weekday: false,
    show_alarm: false,
    ampm_inline: false,
};

/// Resolve the SDK-classified `SizeVariant` to the matching per-size `const`.
fn pick_size(variant: SizeVariant) -> &'static DigitalSizeParams {
    match variant {
        SizeVariant::Full => &DIGITAL_FULL,
        SizeVariant::Large => &DIGITAL_LARGE,
        SizeVariant::Medium => &DIGITAL_MEDIUM,
        SizeVariant::Small => &DIGITAL_SMALL,
    }
}

impl DigitalSizeParams {
    /// Shrink the font sizes and paddings by `fit` so an off-canonical viewport
    /// scales down instead of overflowing. Visibility flags and the reserved header
    /// line count are layout structure, not metrics, and pass through unchanged.
    fn scaled(self, fit: f32) -> Self {
        Self {
            time_font_size: scale_font(self.time_font_size, fit),
            header_font_size: scale_font(self.header_font_size, fit),
            ampm_font_size: scale_font(self.ampm_font_size, fit),
            top_padding: self.top_padding * fit,
            bottom_padding: self.bottom_padding * fit,
            header_gap: self.header_gap * fit,
            ..self
        }
    }
}

/// Scale a font size by `fit`, never below 1px. `fit` is in `(0, 1]`, so the
/// product stays within the original `u16`.
fn scale_font(value: u16, fit: f32) -> u16 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "fit is in (0, 1], so the scaled size is a small non-negative value"
    )]
    let scaled = (f32::from(value) * fit).round() as u16;
    scaled.max(1)
}

// ── Render ─────────────────────────────────────────────────────────────

pub(crate) fn render(
    now: SystemTime,
    params: &Params,
    frame: Frame,
    tz: Option<&Tz>,
    palette: &ClockPalette,
) -> Node {
    if frame.bucket == SizeBucket::Bmm101 {
        return bmm101(now, params, tz, palette);
    }
    let size = pick_size(frame.bucket.variant()).scaled(frame.size.fit());
    let size = &size;
    let time = time_at(now, params, tz);

    let label = resolve_tz_for_label(tz, now.unix_secs);

    let header_node = header(now, params, size, tz, &label, palette);
    let metrics = TimeRow {
        font_size: size.time_font_size,
        inline_ampm: size.ampm_inline.then_some(InlineAmPm {
            font_size: size.ampm_font_size,
            gap: 32.0,
        }),
    };
    let ampm_row_node = time
        .day_period
        .as_ref()
        .filter(|_| !size.ampm_inline)
        .map(|day_period| ampm_line(&day_period.text, size, palette));
    let time_node = time_row(params, metrics, time, palette);
    let alarm_node = size
        .show_alarm
        .then(|| alarm_row(size, params, palette))
        .flatten();

    // Fixed-height slots above/below the flex-spaced time row,
    // so the time row's vertical centre stays put as header /
    // ampm / alarm toggle on and off.
    //
    // Footer is always one line: ampm-inline and show-alarm are
    // mutually exclusive per size (Full has alarm + inline ampm;
    // the rest have standalone ampm and no alarm).
    //
    // Header reserves `header_max_lines` so a flex-wrapped tz row
    // (Small only, today) has room without spilling into the time row.
    let line_h = f32::from(size.header_font_size) * 1.2;
    let header_lines = f32::from(size.header_max_lines);
    let header_slot_h = line_h * header_lines + size.header_gap * (header_lines - 1.0).max(0.0);
    let header_slot = col(
        props!(height: header_slot_h),
        header_node.into_iter().collect::<Vec<_>>(),
    );
    let footer_slot = col(
        props!(height: line_h),
        [ampm_row_node, alarm_node]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>(),
    );

    col(
        props!(flex: 1.0),
        [
            spacer_px(size.top_padding),
            header_slot,
            spacer(1.0),
            time_node,
            spacer(1.0),
            footer_slot,
            spacer_px(size.bottom_padding),
        ],
    )
}

// ── BMM101 ─────────────────────────────────────────────────────────────

const BMM101_CAPTION_FONT_SIZE: u16 = 20;
/// The line box the frame draws each caption in.
pub(super) const BMM101_CAPTION_LINE_HEIGHT: f32 = 26.0;
const BMM101_TIME_FONT_SIZE: u16 = 80;
const BMM101_TIME_FONT_SIZE_NO_SECONDS: u16 = 120;
const BMM101_EDGE_PADDING: f32 = 16.0;
const BMM101_AMPM_GAP: f32 = 8.0;

fn bmm101(now: SystemTime, params: &Params, tz: Option<&Tz>, palette: &ClockPalette) -> Node {
    let label = resolve_tz_for_label(tz, now.unix_secs);

    let caption = |line: String, color: Color| {
        text(
            line,
            style!(
                size: u32::from(BMM101_CAPTION_FONT_SIZE),
                weight: FontWeight::REGULAR,
                color: color,
            ),
        )
    };
    let timezone = params.show_timezone.then(|| {
        let (line, color) = compose_timezone(&label, palette);
        caption(line, color)
    });
    let date = params.show_date.then(|| {
        let line = now
            .format_date(tz, DateShape::Numeric, NameWidth::Abbreviated)
            .unwrap_or_default();
        caption(line, palette.text)
    });
    let metrics = TimeRow {
        font_size: if params.show_seconds {
            BMM101_TIME_FONT_SIZE
        } else {
            BMM101_TIME_FONT_SIZE_NO_SECONDS
        },
        inline_ampm: Some(InlineAmPm {
            font_size: BMM101_CAPTION_FONT_SIZE,
            gap: BMM101_AMPM_GAP,
        }),
    };
    let time = time_row(params, metrics, time_at(now, params, tz), palette);

    // Fixed-height caption slots either side of the flex-spaced time row,
    // so the digits stay centred as the readouts toggle.
    let slot = |line: Option<Node>| {
        col(
            props!(height: BMM101_CAPTION_LINE_HEIGHT),
            line.map(|line| center(props!(), [line]))
                .into_iter()
                .collect::<Vec<_>>(),
        )
    };
    col(
        props!(flex: 1.0),
        [
            spacer_px(BMM101_EDGE_PADDING),
            slot(timezone),
            spacer(1.0),
            time,
            spacer(1.0),
            slot(date),
            spacer_px(BMM101_EDGE_PADDING),
        ],
    )
}

// ── Header (date + timezone) ───────────────────────────────────────────

fn header(
    now: SystemTime,
    params: &Params,
    size: &DigitalSizeParams,
    tz: Option<&Tz>,
    label: &TzLabel,
    palette: &ClockPalette,
) -> Option<Node> {
    if !params.show_date && !params.show_timezone {
        return None;
    }
    let date_str: Option<String> = params.show_date.then(|| compose_date(now, size, tz));
    let zone_caption = params
        .show_timezone
        .then(|| compose_timezone(label, palette));
    let date_style = style!(
        size: u32::from(size.header_font_size),
        weight: FontWeight::REGULAR,
        color: palette.text,
        text_transform: TextTransform::FirstLetter,
    );
    let mut row_children: Vec<Node> = Vec::with_capacity(2);
    if let Some(s) = date_str {
        row_children.push(text(s, date_style));
    }
    if let Some((s, color)) = zone_caption {
        let tz_style = style!(
            size: u32::from(size.header_font_size),
            weight: FontWeight::REGULAR,
            color: color,
        );
        row_children.push(text(s, tz_style));
    }
    Some(center(
        props!(),
        [row(props!(gap: size.header_gap, wrap: true), row_children)],
    ))
}

/// The date row with the weekday and the year the size has room for.
fn compose_date(now: SystemTime, size: &DigitalSizeParams, tz: Option<&Tz>) -> String {
    use DateShape as S;
    let shape = match (size.show_weekday, size.show_year) {
        (true, true) => S::WeekdayDayMonthYear,
        (true, false) => S::WeekdayDayMonth,
        (false, true) => S::DayMonthYear,
        (false, false) => S::DayMonth,
    };
    now.format_date(tz, shape, NameWidth::Abbreviated)
        .unwrap_or_default()
}

/// `City (±H)`, or a red `City (unknown)` so an operator typo shows at a glance.
fn compose_timezone(label: &TzLabel, palette: &ClockPalette) -> (String, Color) {
    let mut line = String::new();
    push_tz_caption(&mut line, label);
    let color = match label {
        TzLabel::Resolved { .. } => palette.text,
        TzLabel::Unknown { .. } => RED_50,
    };
    (line, color)
}

// ── Time row (digits + optional inline day period) ─────────────────────

/// The day period beside the digits: its font size and its gap from them.
#[derive(Clone, Copy)]
struct InlineAmPm {
    font_size: u16,
    gap: f32,
}

/// The digits' size, and how the size draws a 12-hour
/// clock's day period beside them, where it draws it inline.
#[derive(Clone, Copy)]
struct TimeRow {
    font_size: u16,
    inline_ampm: Option<InlineAmPm>,
}

fn time_at(now: SystemTime, params: &Params, tz: Option<&Tz>) -> format::Clock {
    let precision = if params.show_seconds {
        TimePrecision::Second
    } else {
        TimePrecision::Minute
    };
    now.format_clock(tz, precision)
        .unwrap_or_else(|| format::Clock::from_pieces(&[]))
}

fn day_period_style(font_size: u16, palette: &ClockPalette) -> StyleResult {
    style!(
        size: u32::from(font_size),
        weight: FontWeight::REGULAR,
        color: palette.text,
    )
}

fn time_row(
    params: &Params,
    metrics: TimeRow,
    time: format::Clock,
    palette: &ClockPalette,
) -> Node {
    let weight = font_weight(params.numbers_font_style);
    let time_node = text(
        time.digits,
        style!(
            size: u32::from(metrics.font_size),
            weight: weight,
            color: palette.primary,
            family: time_font_family(),
        ),
    );

    let (Some(ampm), Some(day_period)) = (metrics.inline_ampm, time.day_period) else {
        return center(props!(), [time_node]);
    };
    // Keep the digits at the horizontal centre when the day period appears:
    // the row spans the face, and the two sides share what the digits leave,
    // the day period in the side its language writes it on, against the digits.
    // So switching 24h ↔ 12h doesn't shift them, whatever the day period's length.
    //
    // The row centres each side's box on the digits' mid-line.
    // A filler of the font size under the day period raises its centre by half
    // the font size, the design's placement level with the digits' upper half.
    let lift = f32::from(ampm.font_size);
    let side = |align: CrossAlign, children: Vec<Node>| {
        col(props!(flex: 1.0, cross_align: align), children)
    };
    let day_period_node = vec![
        text(day_period.text, day_period_style(ampm.font_size, palette)),
        spacer_px(lift),
    ];
    let (before, after) = match day_period.side {
        format::Side::Before => (day_period_node, Vec::new()),
        format::Side::After => (Vec::new(), day_period_node),
    };
    row(
        props!(gap: ampm.gap, cross_align: CrossAlign::Center),
        [
            side(CrossAlign::End, before),
            time_node,
            side(CrossAlign::Start, after),
        ],
    )
}

fn ampm_line(day_period: &str, size: &DigitalSizeParams, palette: &ClockPalette) -> Node {
    center(
        props!(),
        [text(
            day_period.to_owned(),
            day_period_style(size.ampm_font_size, palette),
        )],
    )
}

// ── Alarm row ──────────────────────────────────────────────────────────

/// The alarm row centred in the footer. `None` when no alarm is set.
fn alarm_row(size: &DigitalSizeParams, params: &Params, palette: &ClockPalette) -> Option<Node> {
    let row = alarm::alarm_row(
        f32::from(size.header_font_size),
        font_weight(params.numbers_font_style),
        palette.alarm_bell,
    )?;
    Some(center(props!(), [row]))
}

// ── Spacer ─────────────────────────────────────────────────────────────

fn spacer_px(h: f32) -> Node {
    // Fixed-height spacer — empty col with explicit height.
    // The SDK's `spacer(flex)` primitive is flex-based;
    // for px-exact padding we emit a node with a literal
    // `height` prop instead.
    col(props!(height: h), Vec::<Node>::new())
}
