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

use bmc_wasm_sdk::figure::Figure;
use bmc_wasm_sdk::prelude::*;
use bmc_wasm_sdk::types::{Speed, Temperature};
use bmc_wasm_sdk::{SystemTime, Tz, format};

use crate::manifest_params::TimeZone;

pub const NOT_AVAILABLE: &str = "--";
pub const ENTER_LOCATION: &str = "Enter location";
pub const CANNOT_LOAD: &str = "Cannot load data";

#[must_use]
pub fn wind_line(direction: &str, speed: &str) -> String {
    let mut s = String::with_capacity("Wind From The ".len() + direction.len() + 1 + speed.len());
    s.push_str("Wind From The ");
    s.push_str(direction);
    s.push(' ');
    s.push_str(speed);
    s
}

#[must_use]
pub fn temperature_or_placeholder(
    value: Option<Temperature>,
    fmt: impl Fn(Temperature) -> String,
) -> String {
    value.map_or_else(|| NOT_AVAILABLE.to_string(), fmt)
}

fn text(figure: &Figure) -> String {
    figure
        .format_text()
        .unwrap_or_else(|| NOT_AVAILABLE.to_owned())
}

#[must_use]
pub fn temperature(value: Temperature) -> String {
    text(&value.figure(0))
}

/// Degree-only temperature ("26°") for the dense hourly and daily strips,
/// where the scale letter would crowd the layout.
#[must_use]
pub fn temperature_bare(value: Temperature) -> String {
    text(&value.figure_bare(0))
}

#[must_use]
pub fn wind_speed(value: Speed) -> String {
    text(&value.figure_wind(1))
}

#[must_use]
pub fn select_tz(mode: TimeZone, location_tz: &str) -> Option<Tz> {
    match mode {
        TimeZone::Location => Some(Tz::from_runtime(location_tz)),
        TimeZone::System => None,
    }
}

/// A piece of a clock reading, which the layouts draw at two sizes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClockPiece {
    Time(String),
    /// `PM`, Chinese `下午`, on a 12-hour clock only.
    DayPeriod(String),
}

/// A time as the language writes it, in the language's order:
/// Chinese puts the day period first.
/// The space the language sets beside the day period is left to the layout's own gap.
/// No time, or none the language can write, reads as one [`NOT_AVAILABLE`] piece.
#[must_use]
pub fn clock_pieces(
    at: Option<SystemTime>,
    tz: Option<&Tz>,
    precision: TimePrecision,
) -> Vec<ClockPiece> {
    pieces_of(
        at.and_then(|at| at.format_clock(tz, precision))
            .unwrap_or_else(|| format::Clock::from_pieces(&[])),
    )
}

fn pieces_of(clock: format::Clock) -> Vec<ClockPiece> {
    let mut pieces: Vec<ClockPiece> = Vec::new();
    if !clock.digits.is_empty() {
        pieces.push(ClockPiece::Time(clock.digits));
    }
    if let Some(day_period) = clock.day_period {
        let piece = ClockPiece::DayPeriod(day_period.text);
        match day_period.side {
            format::Side::Before => pieces.insert(0, piece),
            format::Side::After => pieces.push(piece),
        }
    }
    if pieces.is_empty() {
        pieces.push(ClockPiece::Time(NOT_AVAILABLE.to_owned()));
    }
    pieces
}

#[cfg(test)]
mod tests {
    use bmc_wasm_sdk::wasm_test;

    use super::*;

    use bmc_wasm_sdk::system;
    use bmc_wasm_sdk::system::{SnapshotBuilder, TimeFormat};

    /// 1970-01-01 06:12 UTC.
    const SUNRISE: SystemTime = SystemTime { unix_secs: 22_320 };
    /// 1970-01-01 20:00 UTC.
    const EVENING: SystemTime = SystemTime { unix_secs: 72_000 };

    fn utc_clock(time_format: TimeFormat, language: &str) {
        system::set_current(
            SnapshotBuilder::new()
                .timezone("UTC")
                .time_format(time_format)
                .language(language)
                .build(),
        );
    }

    #[wasm_test]
    fn a_twelve_hour_reading_splits_off_its_day_period() {
        utc_clock(TimeFormat::Hour12, "en-US");

        assert_eq!(
            clock_pieces(Some(SUNRISE), None, TimePrecision::Minute),
            [
                ClockPiece::Time("6:12".to_owned()),
                ClockPiece::DayPeriod("AM".to_owned()),
            ]
        );
    }

    #[wasm_test]
    fn a_twenty_four_hour_reading_is_the_time_alone() {
        utc_clock(TimeFormat::Hour24, "en-GB");

        assert_eq!(
            clock_pieces(Some(SUNRISE), None, TimePrecision::Minute),
            [ClockPiece::Time("06:12".to_owned())]
        );
    }

    fn clock(digits: &str, day_period: Option<(&str, format::Side)>) -> format::Clock {
        format::Clock {
            digits: digits.to_owned(),
            day_period: day_period.map(|(text, side)| format::DayPeriod {
                text: text.to_owned(),
                side,
            }),
        }
    }

    #[wasm_test]
    fn a_day_period_written_first_stays_first() {
        assert_eq!(
            pieces_of(clock("2时", Some(("下午", format::Side::Before)))),
            [
                ClockPiece::DayPeriod("下午".to_owned()),
                ClockPiece::Time("2时".to_owned()),
            ]
        );
    }

    #[wasm_test]
    fn a_day_period_without_digits_is_drawn_alone() {
        assert_eq!(
            pieces_of(clock("", Some(("PM", format::Side::After)))),
            [ClockPiece::DayPeriod("PM".to_owned())]
        );
    }

    #[wasm_test]
    fn a_reading_without_a_time_is_a_placeholder() {
        assert_eq!(
            clock_pieces(None, None, TimePrecision::Minute),
            [ClockPiece::Time(NOT_AVAILABLE.to_owned())]
        );
    }

    #[wasm_test]
    fn an_hourly_reading_drops_the_minutes() {
        utc_clock(TimeFormat::Hour24, "en-GB");
        assert_eq!(
            clock_pieces(Some(EVENING), None, TimePrecision::Hour),
            [ClockPiece::Time("20".to_owned())]
        );

        utc_clock(TimeFormat::Hour12, "en-US");
        assert_eq!(
            clock_pieces(Some(EVENING), None, TimePrecision::Hour),
            [
                ClockPiece::Time("8".to_owned()),
                ClockPiece::DayPeriod("PM".to_owned()),
            ]
        );
    }

    #[wasm_test]
    fn wind_line_reads_direction_then_speed() {
        assert_eq!(wind_line("South", "3 m/s"), "Wind From The South 3 m/s");
    }

    #[wasm_test]
    fn a_figure_the_language_cannot_write_is_a_placeholder() {
        let unwritable = Temperature::from_celsius(f64::NAN);
        assert_eq!(temperature(unwritable), NOT_AVAILABLE);
        assert_eq!(temperature_bare(unwritable), NOT_AVAILABLE);
        assert_eq!(
            wind_speed(Speed::from_kilometers_per_hour(f64::NAN)),
            NOT_AVAILABLE
        );
    }

    #[wasm_test]
    fn placeholder_used_when_value_absent() {
        assert_eq!(temperature_or_placeholder(None, |_| unreachable!()), "--");
    }

    #[wasm_test]
    fn value_present_runs_the_formatter() {
        assert_eq!(
            temperature_or_placeholder(Some(Temperature::from_celsius(20.0)), |_| "20".to_string()),
            "20"
        );
    }
}
