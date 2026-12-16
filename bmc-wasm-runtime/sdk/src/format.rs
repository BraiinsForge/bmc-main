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

//! Formatting utilities for WASM widgets.
//!
//! These write as the language does, as methods on the value that [`crate::prelude`]
//! brings in: a quantity's or an amount's `Figure` with [`FigureExt`], a span of time
//! with [`DurationExt`], a date with [`CalendarDateExt`], and a time with [`LocalDateTimeExt`]
//! or, for a moment, [`SystemTimeExt`].
//!
//! On wasm they go through the host, and natively through
//! the same `bmc_intl`, so a native test writes what the device does.

#![expect(
    clippy::used_underscore_items,
    reason = "the module's own host-boundary `_host_format_*` helpers call each other"
)]

trait FormatTextProvider {
    fn number(value: f64, decimals: u32) -> String;
    fn speed(value: f64, decimals: u32, metric_unit: u32) -> String;
    fn distance(value: f64, decimals: u32) -> String;
    fn temperature(value: f64, decimals: u32, show_unit: u32) -> String;
    fn strftime(timestamp: i64, format: &str) -> String;
    fn date(date: CalendarDate, shape: DateShape, width: NameWidth) -> Option<String>;
    fn date_range(
        start: CalendarDate,
        end: CalendarDate,
        shape: DateShape,
        width: NameWidth,
    ) -> Option<String>;
    fn time_parts(
        hour: u8,
        minute: u8,
        second: u8,
        precision: TimePrecision,
    ) -> Option<Vec<TimePiece>>;
    fn date_time(
        at: LocalDateTime,
        shape: DateShape,
        width: NameWidth,
        precision: TimePrecision,
    ) -> Option<String>;
    fn figure(figure: &Figure) -> Option<Affixed>;
    fn unit_list(units: &UnitList) -> Option<ListText>;
}

trait FormatZoneOffsetProvider {
    fn zone_offset(tz: &Tz, unix_secs: i64) -> Option<i32>;
}

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(target_arch = "wasm32")]
mod wasm;

#[cfg(not(target_arch = "wasm32"))]
use native::Host as Platform;
#[cfg(target_arch = "wasm32")]
use wasm::Host as Platform;

/// Format a number per the device's preferences. Called by [`format_number!`].
#[doc(hidden)]
#[must_use]
pub fn _host_format_number(value: f64, decimals: u32) -> String {
    Platform::number(value, decimals)
}

/// SI value and unit split, D3 `.3s`-style: `("13.2", "kW")`.
/// The mantissa renders per the device's number format at `sig_figs` significant digits.
/// Split so value and unit can be sized apart.
#[doc(hidden)]
#[must_use]
#[deprecated(
    note = "use `FigureExt::format` of a unit type's `figure_si`, such as `Hashrate::figure_si`"
)]
pub fn _host_format_si_parts(value: f64, sig_figs: u32, base_unit: &str) -> (String, String) {
    let SiScaled {
        mantissa,
        prefix,
        decimals,
    } = si_scaled(value, sig_figs);
    let value_str = _host_format_number(mantissa, decimals);
    let mut unit = String::with_capacity(prefix.symbol().len() + base_unit.len());
    unit.push_str(prefix.symbol());
    unit.push_str(base_unit);
    (value_str, unit)
}

/// A value at the SI prefix it reads best in.
pub(crate) struct SiScaled {
    pub(crate) mantissa: f64,
    pub(crate) prefix: SiPrefix,
    pub(crate) decimals: u32,
}

/// The most significant digits it takes to write an `f64` exactly;
/// more would only pad zeros.
const F64_SIG_FIGS: u32 = 17;

/// `value` scaled to show `sig_figs` significant digits, at most [`F64_SIG_FIGS`].
pub(crate) fn si_scaled(value: f64, sig_figs: u32) -> SiScaled {
    let sig_figs = sig_figs.min(F64_SIG_FIGS);
    let (mut mantissa, mut prefix) = si_split(value);
    let mut decimals = si_decimals(mantissa, sig_figs);
    // Rounding to those decimals can carry the mantissa to a thousand,
    // which belongs to the next prefix — split again from the rounded value.
    let rounded = round_to(mantissa, decimals);
    if rounded.abs() >= 1_000.0 {
        (mantissa, prefix) = si_split(rounded * prefix.factor());
        decimals = si_decimals(mantissa, sig_figs);
    }
    SiScaled {
        mantissa,
        prefix,
        decimals,
    }
}

/// The prefixes a value scales to, one for each power of a thousand.
const THOUSANDS: [SiPrefix; 9] = [
    SiPrefix::One,
    SiPrefix::Kilo,
    SiPrefix::Mega,
    SiPrefix::Giga,
    SiPrefix::Tera,
    SiPrefix::Peta,
    SiPrefix::Exa,
    SiPrefix::Zetta,
    SiPrefix::Yotta,
];

fn si_split(value: f64) -> (f64, SiPrefix) {
    let prefix = THOUSANDS
        .into_iter()
        .rev()
        .find(|prefix| value.abs() >= prefix.factor())
        .unwrap_or(SiPrefix::One);
    (SiPrefix::convert(value, SiPrefix::One, prefix), prefix)
}

fn round_to(value: f64, decimals: u32) -> f64 {
    let scale = 10_f64.powi(decimals.cast_signed());
    (value * scale).round() / scale
}

/// [`_host_format_si_parts`] joined into `"value unit"`, e.g. `"13.2 kW"`.
#[doc(hidden)]
#[must_use]
#[deprecated(
    note = "use `FigureExt::format_text` of a unit type's `figure_si`, such as `Hashrate::figure_si`"
)]
pub fn _host_format_si(value: f64, sig_figs: u32, base_unit: &str) -> String {
    let (mut s, unit) = _host_format_si_parts(value, sig_figs, base_unit);
    s.push(' ');
    s.push_str(&unit);
    s
}

/// Decimals to show `sig_figs` significant digits of a mantissa in `[1, 1000)`.
/// Integer digits counted by range — the no-std wasm target lacks `log10`.
fn si_decimals(mantissa: f64, sig_figs: u32) -> u32 {
    let m = mantissa.abs();
    let int_digits = if m < 10.0 {
        1
    } else if m < 100.0 {
        2
    } else {
        3
    };
    sig_figs.saturating_sub(int_digits)
}

/// Format a speed per the device's preferences. Called by [`format_speed!`].
#[doc(hidden)]
#[must_use]
pub fn _host_format_speed(value: f64, decimals: u32, metric_unit: u32) -> String {
    Platform::speed(value, decimals, metric_unit)
}

/// Format a distance per the device's preferences.
/// Called by [`format_distance!`].
#[doc(hidden)]
#[must_use]
pub fn _host_format_distance(value: f64, decimals: u32) -> String {
    Platform::distance(value, decimals)
}

/// Format a temperature per the device's preferences. Called by [`format_temperature!`].
#[doc(hidden)]
#[must_use]
pub fn _host_format_temperature(value: f64, decimals: u32, show_unit: u32) -> String {
    Platform::temperature(value, decimals, show_unit)
}

/// Format a unix timestamp in UTC using a chrono strftime pattern.
///
/// Low-level escape hatch for text no person reads, such as an API timestamp.
/// A date or time on screen goes through [`CalendarDateExt`]
/// and [`LocalDateTimeExt`], which write it as the device language does.
///
/// Formats with `chrono`; on device the host runs it.
/// See <https://docs.rs/chrono/latest/chrono/format/strftime/> for pattern syntax.
///
/// On device the result crosses a 64-byte buffer and is cut there,
/// possibly inside a multibyte character; off-device it is not.
/// Keep patterns well short of it: an RFC 3339 timestamp takes 20.
///
/// # Example
/// ```ignore
/// let ts = 1_772_597_963; // 2026-03-04T04:19:23Z
/// let s = strftime(ts, "%Y-%m-%dT%H:%M:%SZ"); // "2026-03-04T04:19:23Z"
/// ```
#[must_use]
pub fn strftime(timestamp: i64, format: &str) -> String {
    Platform::strftime(timestamp, format)
}

// ── System-bound time / date formatters (deprecated) ──────────────────
//
// Each defaults every dimension to the corresponding `system::current()` field,
// and `opts` overrides it per call.
// Their replacement, `SystemTimeExt` below, takes the zone
// and the shape or the precision as arguments.

use core::time::Duration;

use bmc_ui::{IntoSpanStyle, Span, span};
pub use bmc_wasm_protocol::date_text::{
    Clock, DateShape, DayPeriod, NameWidth, Side, TimePart, TimePiece, TimePrecision,
};
use bmc_wasm_protocol::figure::{
    Affixed, Amount, Figure, Joined, ListText, Piece, Sign, Style, UnitList, Width,
};

use crate::calendar::{CalendarDate, LocalDateTime};
use crate::system::{self, DateFormat, TimeFormat};
use crate::types::{SiPrefix, duration_figures};
use crate::tz::Tz;

/// Overrides for [`format_time`]. Any `Some`-valued field replaces the
/// corresponding `system::current()` preference for this call only.
#[derive(Clone, Debug, Default)]
#[deprecated(
    note = "use `SystemTimeExt::format_time`, which takes the timezone and the precision itself"
)]
pub struct FormatTimeOpts {
    /// Override the system's [`TimeFormat`].
    /// `None` uses `system::current().time_format()`.
    pub format: Option<TimeFormat>,
    /// Override the timezone the moment is rendered in.
    /// `None` uses the system timezone, as does a name the system does not know
    /// (see [`local_unix_secs_or_system`]).
    pub timezone: Option<Tz>,
    /// Include seconds in the output (e.g. `12:34` vs `12:34:56`).
    pub with_seconds: bool,
}

/// Overrides for [`format_date`]. Any `Some`-valued field replaces the
/// corresponding `system::current()` preference for this call only.
#[derive(Clone, Debug, Default)]
#[deprecated(
    note = "use `SystemTimeExt::format_date`, which takes the timezone and the shape itself"
)]
pub struct FormatDateOpts {
    /// Override the system's [`DateFormat`].
    /// `None` uses `system::current().date_layout()`,
    /// writing the language's numeric date under Follow.
    pub format: Option<DateFormat>,
    /// Override the timezone the moment is rendered in.
    /// See [`FormatTimeOpts::timezone`].
    pub timezone: Option<Tz>,
}

/// Format the time component of a [`SystemTime`](crate::host::SystemTime)
/// per the user's preferences, with per-call overrides.
/// AM/PM is **not** included in the output — render it as a separate element
/// when `system::current().time_format()` is [`TimeFormat::Hour12`].
///
/// # Example
/// ```ignore
/// let now = SystemTime::now();
/// let s = format_time(now, FormatTimeOpts::default());                       // "13:45"
/// let s = format_time(now, FormatTimeOpts { with_seconds: true, ..default }); // "13:45:09"
/// ```
#[must_use]
#[deprecated(
    note = "use `SystemTimeExt::format_time`, which writes the time and its day period as the language does, with `TimePrecision::Second` in place of `with_seconds`"
)]
pub fn format_time(now: crate::host::SystemTime, opts: FormatTimeOpts) -> String {
    let FormatTimeOpts {
        format,
        timezone,
        with_seconds,
    } = opts;
    let format = format
        .or_else(|| system::current().time_format())
        .unwrap_or_default();
    let pattern = match (format, with_seconds) {
        (TimeFormat::Hour24, false) => "%H:%M",
        (TimeFormat::Hour24, true) => "%H:%M:%S",
        (TimeFormat::Hour12, false) => "%I:%M",
        (TimeFormat::Hour12, true) => "%I:%M:%S",
    };
    strftime(local_unix_secs_or_system(&now, timezone.as_ref()), pattern)
}

/// Format the date component of a [`SystemTime`](crate::host::SystemTime)
/// per the user's preferences, with per-call overrides.
/// Output mirrors the operator's configured locale (e.g. `12.03.2026` vs `03/12/2026`).
///
/// # Example
/// ```ignore
/// let now = SystemTime::now();
/// let s = format_date(now, FormatDateOpts::default()); // "12.03.2026"
/// ```
#[must_use]
#[deprecated(
    note = "use `SystemTimeExt::format_date` with `DateShape::Numeric`, which follows the language"
)]
pub fn format_date(now: crate::host::SystemTime, opts: FormatDateOpts) -> String {
    let FormatDateOpts { format, timezone } = opts;
    let format = match (format, system::current().date_layout()) {
        (Some(format), _) | (None, Some(system::DateLayout::Fixed(format))) => format,
        (None, Some(system::DateLayout::FollowLanguage)) => {
            return SystemTimeExt::format_date(
                now,
                timezone.as_ref(),
                DateShape::Numeric,
                NameWidth::Abbreviated,
            )
            .unwrap_or_default();
        }
        (None, None) => DateFormat::default(),
    };
    let pattern = match format {
        DateFormat::DdMmYyyyDot => "%d.%m.%Y",
        DateFormat::DdMmYyyySlash => "%d/%m/%Y",
        DateFormat::DMYyyySlash => "%-d/%-m/%Y",
        DateFormat::MDYyyySlash => "%-m/%-d/%Y",
        DateFormat::DdMmYyyyDash => "%d-%m-%Y",
        DateFormat::YyyyMDSlash => "%Y/%-m/%-d",
        DateFormat::YyyyMmDdDot => "%Y.%m.%d",
        DateFormat::YyyyMmDdDash => "%Y-%m-%d",
    };
    strftime(local_unix_secs_or_system(&now, timezone.as_ref()), pattern)
}

/// Hour-only label for dense strips: `"20"` in 24-hour mode, `"8PM"` in
/// 12-hour mode. The meridiem is baked in so a bare hour is never ambiguous
/// between morning and evening. `tz` overrides the render timezone like
/// [`FormatTimeOpts::timezone`]; `None` uses the system timezone.
///
/// # Example
/// ```ignore
/// let s = format_hour(now, None); // "20" or "8PM"
/// ```
#[must_use]
#[deprecated(note = "use `SystemTimeExt::format_time` with `TimePrecision::Hour`")]
pub fn format_hour(now: crate::host::SystemTime, tz: Option<&Tz>) -> String {
    let pattern = match system::current().time_format().unwrap_or_default() {
        TimeFormat::Hour24 => "%H",
        TimeFormat::Hour12 => "%-I%p",
    };
    strftime(local_unix_secs_or_system(&now, tz), pattern)
}

/// The AM/PM marker for `now` under the user's settings, or `None` in 24-hour
/// mode. [`format_time`] deliberately omits it; render this beside the time as
/// a separate element when a 12-hour reading would otherwise be ambiguous.
#[must_use]
#[deprecated(
    note = "use `SystemTimeExt::format_time_parts`, whose `TimePart::DayPeriod` is placed where the language puts it"
)]
pub fn meridiem(now: crate::host::SystemTime, tz: Option<&Tz>) -> Option<String> {
    match system::current().time_format().unwrap_or_default() {
        TimeFormat::Hour24 => None,
        TimeFormat::Hour12 => Some(strftime(local_unix_secs_or_system(&now, tz), "%p")),
    }
}

// ── Dates and times by shape ──────────────────────────────────────────

/// A day written as the device language writes it.
pub trait CalendarDateExt {
    /// The day as `shape` asks, under the owner's date layout:
    /// under "Follow the language" as the device language writes it.
    /// Under a fixed layout, a numeric date is the layout's own.
    /// One with names takes the device language's,
    /// the day before the month except under `M/D/YYYY`.
    ///
    /// For a moment rather than a day, [`SystemTimeExt::format_date`]
    /// takes the day it falls on.
    ///
    /// `None` for a day the calendar does not hold,
    /// and past the year 9999.
    ///
    /// # Example
    /// ```ignore
    /// // Some("Wed 24 Dec")
    /// let s = day.format(DateShape::WeekdayDayMonth, NameWidth::Abbreviated);
    /// ```
    #[must_use]
    fn format(self, shape: DateShape, width: NameWidth) -> Option<String>;

    /// From this day to `end` as `shape` asks, naming once what the two share: `24 – 26 Dec`.
    /// Under `M/D/YYYY`, month first, both ends name the month.
    /// Across a year both days stand whole, with neither year named: `24 Dec – 2 Jan`.
    ///
    /// `None` for a shape and width with no range written yet
    /// (today only [`DateShape::DayMonth`] at [`NameWidth::Abbreviated`] is written):
    /// compose one from two [`format`](Self::format)s then.
    /// `None` as well for a day the calendar does not hold, and past the year 9999.
    #[must_use]
    fn format_range(self, end: CalendarDate, shape: DateShape, width: NameWidth) -> Option<String>;
}

impl CalendarDateExt for CalendarDate {
    fn format(self, shape: DateShape, width: NameWidth) -> Option<String> {
        Platform::date(self, shape, width)
    }

    fn format_range(self, end: CalendarDate, shape: DateShape, width: NameWidth) -> Option<String> {
        Platform::date_range(self, end, shape, width)
    }
}

#[must_use]
pub(crate) fn time_parts(time: LocalDateTime, precision: TimePrecision) -> Option<Vec<TimePiece>> {
    Platform::time_parts(time.hour, time.minute, time.second, precision)
}

/// A figure written as the device language writes it.
/// The types to ask with are in [`crate::figure`].
pub trait FigureExt {
    /// The figure in pieces a widget can style apart:
    /// its sign, its digits, and the unit's text with its gap on each side of them.
    /// The digits follow the owner's number format, or the language's own under Follow.
    ///
    /// [`Affixed::pieces`] gives them in reading order.
    /// English under Follow reads `1,234.5 TH/s`, `-$0.05` and `21.5°C`.
    ///
    /// `None` where the language cannot write it,
    /// as for a unit CLDR does not name or an amount that is not a number,
    /// where any one of its texts would run past 255 bytes,
    /// and for a figure whose request runs past 4 KiB.
    #[must_use]
    fn format(&self) -> Option<Affixed>;

    /// [`format`](Self::format) as one text,
    /// for a widget that styles it whole: `20°C`.
    ///
    /// [`Figure::number`] asks for a number with no unit: `1,234.5`.
    #[must_use]
    fn format_text(&self) -> Option<String>;

    /// The figure with its sign either way:
    /// - `+1.82%`
    /// - `-0.77%`
    /// - `0.00%` for one that rounds to zero.
    ///
    /// `None` where [`format`](Self::format) is `None`,
    /// and for a range, which has no one direction.
    #[must_use]
    fn format_change(&self) -> Option<Change>;
}

impl FigureExt for Figure {
    fn format(&self) -> Option<Affixed> {
        Platform::figure(self)
    }

    fn format_text(&self) -> Option<String> {
        Some(self.format()?.text())
    }

    fn format_change(&self) -> Option<Change> {
        let Amount::Value(value) = self.amount else {
            return None;
        };
        let signed = Figure {
            style: Style {
                sign: Sign::Always,
                ..self.style
            },
            ..self.clone()
        };
        let written = signed.format()?;
        let trend = match written.sign {
            None => Trend::Flat,
            Some(_) if value < 0.0 => Trend::Falls,
            Some(_) => Trend::Rises,
        };
        Some(Change { written, trend })
    }
}

/// A change as the language writes it,
/// signed either way, and which way it reads.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Change {
    /// The figure as [`FigureExt::format`] writes it with [`Sign::Always`].
    pub written: Affixed,
    pub trend: Trend,
}

/// Which way a [`Change`] reads, judged by the sign its text keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trend {
    Rises,
    /// Written unsigned: zero, or a change that rounds to `0.00%`.
    Flat,
    Falls,
}

/// Written figures put back together, styled apart or whole.
pub trait WrittenExt {
    /// The spans of one paragraph, in the language's order,
    /// so a unit sits on its number's baseline.
    ///
    /// The sign, the digits and the gaps take `number`, so a gap
    /// is as wide as the number's type, and the unit's text on either
    /// side takes `unit`, as do the language's words between
    /// joined figures, such as Basque `eta`.
    #[must_use]
    fn spans(
        &self,
        number: impl IntoSpanStyle + Copy,
        unit: impl IntoSpanStyle + Copy,
    ) -> Vec<Span>;

    /// One text, for a widget that styles it whole: `2d 3h`.
    #[must_use]
    fn text(&self) -> String;
}

impl WrittenExt for Affixed {
    fn spans(
        &self,
        number: impl IntoSpanStyle + Copy,
        unit: impl IntoSpanStyle + Copy,
    ) -> Vec<Span> {
        spans(self.pieces(), number, unit)
    }

    fn text(&self) -> String {
        self.pieces().map(Piece::text).collect()
    }
}

impl WrittenExt for Joined {
    fn spans(
        &self,
        number: impl IntoSpanStyle + Copy,
        unit: impl IntoSpanStyle + Copy,
    ) -> Vec<Span> {
        spans(self.pieces(), number, unit)
    }

    fn text(&self) -> String {
        self.pieces().map(Piece::text).collect()
    }
}

fn spans<'a>(
    pieces: impl Iterator<Item = Piece<'a>>,
    number: impl IntoSpanStyle + Copy,
    unit: impl IntoSpanStyle + Copy,
) -> Vec<Span> {
    pieces
        .map(|piece| match piece {
            Piece::Sign(text) | Piece::Digits(text) | Piece::Gap(text) => span(text, number),
            Piece::Unit(text) | Piece::Literal(text) => span(text, unit),
        })
        .collect()
}

/// A span of time written as the device language writes it.
pub trait DurationExt {
    /// The duration as tightly as the language writes one
    /// at `width`, in the largest of days, hours and minutes
    /// it has any of and the next one down:
    ///  - [`Width::Narrow`]: `2d 3h`, `3h 0m`, `57m`
    ///  - [`Width::Short`], for a layout with the room: `2 days 3 hr`, `1 hr 0 min`
    ///  - Chinese `2天3小时` at either
    ///
    /// Each part is a figure, so [`WrittenExt::spans`]
    /// can style its units apart.
    ///
    /// `None` where the language cannot write it.
    #[must_use]
    fn format_joined(self, width: Width) -> Option<Joined>;
}

impl DurationExt for Duration {
    fn format_joined(self, width: Width) -> Option<Joined> {
        unit_list(&duration_figures(self, width))
    }
}

/// The figures of one value joined as the language joins units.
pub(crate) fn unit_list(figures: &[Figure]) -> Option<Joined> {
    let written = figures
        .iter()
        .map(FigureExt::format)
        .collect::<Option<Vec<_>>>()?;
    let units = written.iter().map(WrittenExt::text).collect();
    Joined::new(written, Platform::unit_list(&UnitList(units))?)
}

/// A wall-clock moment written as the device language writes it.
pub trait LocalDateTimeExt {
    /// The time to `precision` on the owner's 12- or 24-hour clock,
    /// for a widget that styles the time whole: `9:41 PM`.
    /// `None` for a time the clock does not show, such as hour 24.
    #[must_use]
    fn format_time(self, precision: TimePrecision) -> Option<String>;

    /// The day as [`CalendarDateExt::format`] writes `shape`,
    /// and the time as [`format_time`](Self::format_time) writes it,
    /// joined as the device language joins the two:
    /// `12/24/2025, 9:41 PM`, Chinese `2025/12/24 下午9:41`.
    ///
    /// [`DateShape::Weekday`] takes the language's own pattern
    /// for a weekday and a time: `Wed, 9:41 PM`.
    ///
    /// Ask with a shape that names a day: CLDR joins no time
    /// to a month or a year alone, and this reads `2025 at 21:41` in full.
    ///
    /// `None` for a day the calendar does not hold, past the year 9999,
    /// and for a time the clock does not show, such as hour 24.
    #[must_use]
    fn format(self, shape: DateShape, width: NameWidth, precision: TimePrecision)
    -> Option<String>;
}

impl LocalDateTimeExt for LocalDateTime {
    fn format_time(self, precision: TimePrecision) -> Option<String> {
        let pieces = time_parts(self, precision)?;
        Some(pieces.into_iter().map(|piece| piece.text).collect())
    }

    fn format(
        self,
        shape: DateShape,
        width: NameWidth,
        precision: TimePrecision,
    ) -> Option<String> {
        Platform::date_time(self, shape, width, precision)
    }
}

/// A moment written as the wall clock of `tz` reads it,
/// falling back as [`local_date_time_or_system`] does.
pub trait SystemTimeExt {
    /// The day the moment falls on, as [`CalendarDateExt::format`] writes it.
    /// `None` as well for a year outside what a [`LocalDateTime`] holds.
    #[must_use]
    fn format_date(self, tz: Option<&Tz>, shape: DateShape, width: NameWidth) -> Option<String>;

    /// The time, as [`LocalDateTimeExt::format_time`] writes it.
    /// `None` as well for a year outside what a [`LocalDateTime`] holds.
    #[must_use]
    fn format_time(self, tz: Option<&Tz>, precision: TimePrecision) -> Option<String>;

    /// The time in pieces a widget can style apart: `9`, `:`, `41`, a gap and `PM`.
    ///
    /// Chinese puts its day period first: `下午`, `9`, `:`, `41`.
    /// Concatenated, the pieces read as the whole time.
    /// `None` where [`LocalDateTimeExt::format_time`] is `None`,
    /// and for a year outside what a [`LocalDateTime`] holds.
    #[must_use]
    fn format_time_parts(self, tz: Option<&Tz>, precision: TimePrecision)
    -> Option<Vec<TimePiece>>;

    /// [`format_time_parts`](Self::format_time_parts) as digits
    /// and a day period, as [`Clock::from_pieces`] splits them.
    /// `None` where [`format_time_parts`](Self::format_time_parts) is `None`.
    #[must_use]
    fn format_clock(self, tz: Option<&Tz>, precision: TimePrecision) -> Option<Clock>;
}

impl SystemTimeExt for crate::host::SystemTime {
    fn format_date(self, tz: Option<&Tz>, shape: DateShape, width: NameWidth) -> Option<String> {
        local_date_time_or_system(&self, tz)?
            .date()
            .format(shape, width)
    }

    fn format_time(self, tz: Option<&Tz>, precision: TimePrecision) -> Option<String> {
        local_date_time_or_system(&self, tz)?.format_time(precision)
    }

    fn format_time_parts(
        self,
        tz: Option<&Tz>,
        precision: TimePrecision,
    ) -> Option<Vec<TimePiece>> {
        time_parts(local_date_time_or_system(&self, tz)?, precision)
    }

    fn format_clock(self, tz: Option<&Tz>, precision: TimePrecision) -> Option<Clock> {
        Some(Clock::from_pieces(&self.format_time_parts(tz, precision)?))
    }
}

/// `local_unix_secs` with a fallback chain: requested tz → system tz → raw UTC.
/// Used by the string-returning format helpers and by widgets that need to
/// shift `now.unix_secs` into wall-clock seconds before handing to
/// [`strftime`].
#[must_use]
pub fn local_unix_secs_or_system(now: &crate::host::SystemTime, tz: Option<&Tz>) -> i64 {
    if let Some(t) = tz
        && let Some(secs) = local_unix_secs(now, t)
    {
        return secs;
    }
    if let Some(name) = system::current().timezone() {
        let system_tz = Tz::from_runtime(name);
        if let Some(secs) = local_unix_secs(now, &system_tz) {
            return secs;
        }
    }
    now.unix_secs
}

/// The wall clock `now` reads by the zone [`local_unix_secs_or_system`] picks,
/// for [`SystemTimeExt`]: `tz`, else the system's, else UTC.
/// `None` for a local year outside what a [`LocalDateTime`] holds.
#[must_use]
pub fn local_date_time_or_system(
    now: &crate::host::SystemTime,
    tz: Option<&Tz>,
) -> Option<LocalDateTime> {
    crate::calendar::tz_convert(local_unix_secs_or_system(now, tz), "UTC")
}

/// Shift `now.unix_secs` by `tz`'s UTC offset for a downstream `strftime`.
/// Returns `None` for a zone the system does not ship.
#[must_use]
pub fn local_unix_secs(now: &crate::host::SystemTime, tz: &Tz) -> Option<i64> {
    let offset_secs = resolve_tz_offset(tz, now.unix_secs)?;
    Some(now.unix_secs + i64::from(offset_secs))
}

/// Resolve the UTC offset (in seconds) for an IANA-name timezone at a
/// moment. Returns `None` for a zone the system does not ship.
#[must_use]
pub fn resolve_tz_offset(tz: &Tz, unix_secs: i64) -> Option<i32> {
    Platform::zone_offset(tz, unix_secs)
}

/// Append a UTC offset as `+H` for whole hours or `+H:MM` when it has minutes.
/// Sign is always emitted; hours are unpadded, minutes zero-padded.
pub fn push_utc_offset(s: &mut String, offset_secs: i32) {
    let sign = if offset_secs < 0 { '-' } else { '+' };
    let abs = offset_secs.unsigned_abs();
    s.push(sign);
    push_int(s, i64::from(abs.div_euclid(3_600)));
    let mins = i64::from(abs.rem_euclid(3_600).div_euclid(60));
    if mins != 0 {
        s.push(':');
        push_pad2(s, mins);
    }
}

/// Outcome of resolving a timezone for a caption.
#[derive(Debug)]
pub enum TzLabel {
    /// Resolved cleanly: `city` is the display name, `offset_secs` its UTC offset.
    Resolved { city: String, offset_secs: i32 },
    /// The requested zone didn't resolve; `system_offset_secs` carries the
    /// system-timezone fallback (`0` when that also failed) so time projection
    /// still has an offset. Callers typically flag this state visually.
    Unknown {
        city: String,
        system_offset_secs: i32,
    },
}

/// Resolve `override_tz` → system timezone → UTC into a [`TzLabel`] at
/// `now_secs` (the offset is date-dependent through DST). Pass `None` to
/// caption the system timezone directly.
#[must_use]
pub fn resolve_tz_for_label(override_tz: Option<&Tz>, now_secs: i64) -> TzLabel {
    if let Some(t) = override_tz {
        if let Some(offset_secs) = resolve_tz_offset(t, now_secs) {
            return TzLabel::Resolved {
                city: t.city(),
                offset_secs,
            };
        }
        let system_offset_secs = system::current()
            .timezone()
            .and_then(|name| resolve_tz_offset(&Tz::from_runtime(name), now_secs))
            .unwrap_or(0);
        return TzLabel::Unknown {
            city: t.city(),
            system_offset_secs,
        };
    }
    if let Some(name) = system::current().timezone() {
        let tz = Tz::from_runtime(name);
        let city = tz.city();
        return match resolve_tz_offset(&tz, now_secs) {
            Some(offset_secs) => TzLabel::Resolved { city, offset_secs },
            None => TzLabel::Unknown {
                city,
                system_offset_secs: 0,
            },
        };
    }
    TzLabel::Unknown {
        city: "UTC".to_string(),
        system_offset_secs: 0,
    }
}

/// Append a [`TzLabel`]'s caption: `City (±H)` / `City (±H:MM)` when resolved
/// (see [`push_utc_offset`]), `City (unknown)` otherwise.
pub fn push_tz_caption(s: &mut String, label: &TzLabel) {
    match label {
        TzLabel::Resolved { city, offset_secs } => {
            s.push_str(city);
            s.push_str(" (");
            push_utc_offset(s, *offset_secs);
            s.push(')');
        }
        TzLabel::Unknown { city, .. } => {
            s.push_str(city);
            s.push_str(" (unknown)");
        }
    }
}

/// Format a number with user-preferred grouping and decimal separators.
///
/// # Example
/// ```ignore
/// let s = format_number!(27_565.0, 0); // "27 565" (SpaceGroupCommaDecimal default)
/// ```
#[macro_export]
#[deprecated(
    note = "use `FigureExt::format_text` of `Figure::number`, which writes the number as the language does"
)]
macro_rules! format_number {
    ($value:expr, $decimals:expr) => {
        $crate::format::_host_format_number($value as f64, $decimals)
    };
}

/// Format a speed value with user-preferred units and number formatting.
///
/// Input is always km/h, converted to mph when the device is set to imperial (both arms).
/// Use the `ms` arm to request m/s when the system is metric.
///
/// # Example
/// ```ignore
/// let s = format_speed!(27_565.0, 0);       // "27 565 km/h" or "17 126 mph"
/// let s = format_speed!(12.6, 1, ms);       // "3,5 m/s" or "7,8 mph"
/// ```
#[macro_export]
#[deprecated(
    note = "use `FigureExt::format_text` of `Speed::figure`, or of `Speed::figure_wind` in place of the `ms` arm"
)]
macro_rules! format_speed {
    ($value:expr, $decimals:expr) => {
        $crate::format::_host_format_speed($value as f64, $decimals, 0)
    };
    ($value:expr, $decimals:expr, ms) => {
        $crate::format::_host_format_speed($value as f64, $decimals, 1)
    };
}

/// Format a distance value with user-preferred units and number formatting.
///
/// Input is always km, converted to miles when the device is set to imperial.
///
/// # Example
/// ```ignore
/// let s = format_distance!(420.0, 0); // "420 km" or "261 mi"
/// ```
#[macro_export]
#[deprecated(note = "use `FigureExt::format_text` of `Length::figure`")]
macro_rules! format_distance {
    ($value:expr, $decimals:expr) => {
        $crate::format::_host_format_distance($value as f64, $decimals)
    };
}

/// Format a temperature with user-preferred units and number formatting.
///
/// Input is always °C, converted to °F when the device prefers it. Use the `bare`
/// arm for the degree-only form ("26°", no scale letter) used in dense
/// hourly/daily strips.
///
/// # Example
/// ```ignore
/// let s = format_temperature!(20.5, 1);       // "20,5 °C" or "68,9 °F"
/// let s = format_temperature!(20.0, 0, bare); // "20°" or "68°"
/// ```
#[macro_export]
#[deprecated(
    note = "use `FigureExt::format_text` of `Temperature::figure`, or of `Temperature::figure_bare` in place of the `bare` arm"
)]
macro_rules! format_temperature {
    ($value:expr, $decimals:expr) => {
        $crate::format::_host_format_temperature($value as f64, $decimals, 1)
    };
    ($value:expr, $decimals:expr, bare) => {
        $crate::format::_host_format_temperature($value as f64, $decimals, 0)
    };
}

/// Format a duration in seconds as a compact countdown string.
///
/// Zero-pads hours, minutes, and seconds to 2 digits.
/// Days are not padded.
///
/// # Examples
///
/// ```
/// # #![expect(deprecated)]
/// # use bmc_wasm_sdk::format::format_duration;
/// assert_eq!(format_duration(2_598_840, false), "30d 01h 54m");
/// assert_eq!(format_duration(2_598_845, true), "30d 01h 54m 05s");
/// assert_eq!(format_duration(3_661, false), "0d 01h 01m");
/// assert_eq!(format_duration(0, false), "T-0");
/// assert_eq!(format_duration(-100, true), "T-0");
/// ```
#[must_use]
#[deprecated(
    note = "use `WrittenExt::text` of `DurationExt::format_joined`, which writes the largest of a span's days, hours and minutes and the next one down as the language does. Build a countdown clock with `format::push_pad2`"
)]
pub fn format_duration(remaining_secs: i64, show_seconds: bool) -> String {
    if remaining_secs <= 0 {
        return String::from("T-0");
    }

    let d = remaining_secs.div_euclid(86_400);
    let h = remaining_secs.rem_euclid(86_400).div_euclid(3_600);
    let m = remaining_secs.rem_euclid(3_600).div_euclid(60);
    let s = remaining_secs.rem_euclid(60);

    let mut out = String::with_capacity(20);
    push_int(&mut out, d);
    out.push_str("d ");
    push_pad2(&mut out, h);
    out.push_str("h ");
    push_pad2(&mut out, m);
    if show_seconds {
        out.push_str("m ");
        push_pad2(&mut out, s);
        out.push('s');
    } else {
        out.push('m');
    }
    out
}

/// Append `n`'s decimal digits to `s` (smallest representation, no padding).
pub fn push_int(s: &mut String, n: i64) {
    if n >= 10 {
        push_int(s, n.div_euclid(10));
    }
    let digit = u8::try_from(n.rem_euclid(10)).expect("BUG: rem_euclid(10) is 0..=9");
    s.push((b'0' + digit) as char);
}

/// Append `n`'s decimal digits to `s`, zero-padded to two characters.
pub fn push_pad2(s: &mut String, n: i64) {
    if n < 10 {
        s.push('0');
    }
    push_int(s, n);
}

/// Push a non-negative integer left-padded with `0` to `width` digits.
fn push_padded(s: &mut String, n: i64, width: usize) {
    let digits = digit_count(n);
    for _ in digits..width {
        s.push('0');
    }
    push_int(s, n);
}

/// Decimal digit count of a non-negative `i64`, with `0` counted as one digit.
fn digit_count(n: i64) -> usize {
    if n < 10 {
        return 1;
    }
    let mut count = 0;
    let mut v = n;
    while v > 0 {
        count += 1;
        v /= 10;
    }
    count
}

/// Format an `f64` with a fixed number of decimal places, without pulling in `core::fmt::Display for f64`.
/// Provides float formatting in widgets without the binary-size cost of `format!()`,
/// and without the orphan-rule pain of implementing `uDisplay` on `f64` directly.
///
/// For text no person reads, such as a log line or a query parameter.
/// A figure on screen goes through [`FigureExt`],
/// which writes it as the device language does.
///
/// `decimals` is clamped to `0..=9`.
/// Where `value × 10^decimals` overflows `i64`, ±infinity included, that product
/// saturates to `±i64::MAX`, so `(f64::INFINITY, 2)` reads `92233720368547758.07`.
/// NaN reads as zero.
///
/// # Examples
///
/// ```
/// # use bmc_wasm_sdk::format::format_f64_fixed;
/// assert_eq!(format_f64_fixed(2.5, 2), "2.50");
/// assert_eq!(format_f64_fixed(0.0, 2), "0.00");
/// assert_eq!(format_f64_fixed(-0.05, 2), "-0.05");
/// assert_eq!(format_f64_fixed(123.456, 0), "123");
/// assert_eq!(format_f64_fixed(-1.0, 3), "-1.000");
/// ```
#[must_use]
pub fn format_f64_fixed(value: f64, decimals: u32) -> String {
    let decimals = decimals.min(9) as usize;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "decimals clamped to 0..=9 above, so the pow(u32) result fits trivially"
    )]
    let factor: i64 = 10_i64.pow(decimals as u32);
    // Stops at `-i64::MAX`, as `i64::MIN.abs()` overflows.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "factor is at most 10^9, exact as f64, and a product past i64 saturates by design"
    )]
    let scaled = ((value * factor as f64).round() as i64).max(-i64::MAX);
    let int_part = scaled.abs().div_euclid(factor);
    let frac_part = scaled.abs().rem_euclid(factor);

    let mut out = String::with_capacity(20);
    // Preserve a leading "-" for negative values that don't round to zero.
    // `value.is_sign_negative()` is true for `-0.0`, so the `scaled != 0` guard prevents "-0.00"
    // output from a stray sign bit on a true zero.
    if value.is_sign_negative() && scaled != 0 {
        out.push('-');
    }
    push_int(&mut out, int_part);
    if decimals > 0 {
        out.push('.');
        push_padded(&mut out, frac_part, decimals);
    }
    out
}

#[cfg(test)]
pub(crate) mod tests;
