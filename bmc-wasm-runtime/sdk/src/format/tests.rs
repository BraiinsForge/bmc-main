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

use super::*;
use crate::wasm_test;

#[wasm_test]
#[expect(
    deprecated,
    reason = "the legacy formatters still answer older widgets"
)]
fn duration_zero_and_negative() {
    assert_eq!(format_duration(0, false), "T-0");
    assert_eq!(format_duration(-1, false), "T-0");
    assert_eq!(format_duration(-100, true), "T-0");
}

#[wasm_test]
#[expect(
    deprecated,
    reason = "the legacy formatters still answer older widgets"
)]
fn duration_seconds_only() {
    assert_eq!(format_duration(59, false), "0d 00h 00m");
    assert_eq!(format_duration(59, true), "0d 00h 00m 59s");
}

#[wasm_test]
#[expect(
    deprecated,
    reason = "the legacy formatters still answer older widgets"
)]
fn duration_minutes() {
    assert_eq!(format_duration(60, false), "0d 00h 01m");
    assert_eq!(format_duration(3_599, true), "0d 00h 59m 59s");
}

#[wasm_test]
#[expect(
    deprecated,
    reason = "the legacy formatters still answer older widgets"
)]
fn duration_hours() {
    assert_eq!(format_duration(3_600, false), "0d 01h 00m");
    assert_eq!(format_duration(3_661, false), "0d 01h 01m");
    assert_eq!(format_duration(3_661, true), "0d 01h 01m 01s");
}

#[wasm_test]
#[expect(
    deprecated,
    reason = "the legacy formatters still answer older widgets"
)]
fn duration_days() {
    assert_eq!(format_duration(86_400, false), "1d 00h 00m");
    assert_eq!(format_duration(2_598_840, false), "30d 01h 54m");
    assert_eq!(format_duration(2_598_840, true), "30d 01h 54m 00s");
}

#[wasm_test]
#[expect(
    deprecated,
    reason = "the legacy formatters still answer older widgets"
)]
fn duration_large() {
    // 365 days
    assert_eq!(format_duration(365 * 86_400, false), "365d 00h 00m");
}

fn caption(label: &TzLabel) -> String {
    let mut s = String::new();
    push_tz_caption(&mut s, label);
    s
}

#[wasm_test]
fn tz_caption_resolved_whole_and_half_hour() {
    let whole = TzLabel::Resolved {
        city: "Prague".to_owned(),
        offset_secs: 7_200,
    };
    assert_eq!(caption(&whole), "Prague (+2)");
    let half = TzLabel::Resolved {
        city: "Kolkata".to_owned(),
        offset_secs: 19_800,
    };
    assert_eq!(caption(&half), "Kolkata (+5:30)");
}

#[wasm_test]
fn tz_caption_resolved_negative_offset() {
    let label = TzLabel::Resolved {
        city: "New York".to_owned(),
        offset_secs: -18_000,
    };
    assert_eq!(caption(&label), "New York (-5)");
}

#[wasm_test]
fn tz_caption_unknown_reads_unknown() {
    let label = TzLabel::Unknown {
        city: "Prague".to_owned(),
        system_offset_secs: 3_600,
    };
    assert_eq!(caption(&label), "Prague (unknown)");
}

pub(crate) fn with_settings(
    language: &str,
    snapshot: crate::system::SnapshotBuilder,
    check: impl FnOnce(),
) {
    crate::system::set_current(snapshot.language(language).build());
    check();
    crate::system::set_current(crate::system::Snapshot::empty());
}

mod by_shape {
    use super::*;
    use crate::system::{DateFormat, SnapshotBuilder, TimeFormat};

    fn day(year: u16, month: u8, day: u8) -> CalendarDate {
        CalendarDate::new(year, month, day).expect("BUG: a calendar date")
    }

    /// Tuesday the 4th of March 2025.
    fn tuesday() -> CalendarDate {
        day(2025, 3, 4)
    }

    #[wasm_test]
    fn a_fixed_layout_names_in_the_language_in_its_own_order() {
        let snapshot = SnapshotBuilder::new().date_format(DateFormat::MDYyyySlash);
        with_settings("en-GB", snapshot, || {
            assert_eq!(
                tuesday()
                    .format(DateShape::WeekdayDayMonthYear, NameWidth::Abbreviated)
                    .as_deref(),
                Some("Tue, Mar 4, 2025")
            );
            assert_eq!(
                tuesday()
                    .format_range(day(2025, 3, 6), DateShape::DayMonth, NameWidth::Abbreviated)
                    .as_deref(),
                Some("Mar 4 – Mar 6")
            );
        });
    }

    #[wasm_test]
    fn under_follow_the_device_language_writes_the_date() {
        let snapshot =
            SnapshotBuilder::new().date_layout(crate::system::DateLayout::FollowLanguage);
        with_settings("en-US", snapshot, || {
            assert_eq!(
                tuesday()
                    .format(DateShape::Numeric, NameWidth::Abbreviated)
                    .as_deref(),
                Some("3/4/2025")
            );
        });
    }

    #[wasm_test]
    fn a_time_of_day_comes_in_the_pieces_the_language_writes() {
        let evening = LocalDateTime {
            year: 2025,
            month: 3,
            day: 4,
            hour: 21,
            minute: 41,
            second: 30,
            weekday: 1,
        };
        let snapshot = SnapshotBuilder::new().time_format(TimeFormat::Hour12);
        with_settings("en-US", snapshot, || {
            let kinds = |precision| -> Vec<TimePart> {
                time_parts(evening, precision)
                    .expect("BUG: English writes 21:41:30")
                    .into_iter()
                    .map(|piece| piece.part)
                    .collect()
            };
            assert_eq!(
                kinds(TimePrecision::Hour),
                [TimePart::Hour, TimePart::Gap, TimePart::DayPeriod]
            );
            assert_eq!(
                kinds(TimePrecision::Minute),
                [
                    TimePart::Hour,
                    TimePart::Separator,
                    TimePart::Minute,
                    TimePart::Gap,
                    TimePart::DayPeriod,
                ]
            );
            assert_eq!(
                kinds(TimePrecision::Second),
                [
                    TimePart::Hour,
                    TimePart::Separator,
                    TimePart::Minute,
                    TimePart::Separator,
                    TimePart::Second,
                    TimePart::Gap,
                    TimePart::DayPeriod,
                ]
            );

            let whole = evening
                .format_time(TimePrecision::Second)
                .expect("BUG: English writes 21:41:30");
            assert!(
                whole.starts_with("9:41:30") && whole.ends_with("PM"),
                "{whole:?}"
            );
        });
    }

    #[wasm_test]
    fn a_time_the_clock_does_not_show_is_none_not_empty() {
        let midnight_past = LocalDateTime {
            year: 2025,
            month: 3,
            day: 4,
            hour: 24,
            minute: 0,
            second: 0,
            weekday: 1,
        };
        with_settings("en-US", SnapshotBuilder::new(), || {
            assert_eq!(midnight_past.format_time(TimePrecision::Minute), None);
            assert_eq!(
                midnight_past.format(
                    DateShape::Numeric,
                    NameWidth::Abbreviated,
                    TimePrecision::Minute
                ),
                None
            );
        });
    }

    #[wasm_test]
    fn a_date_and_a_time_are_joined_as_the_language_joins_them() {
        let evening = LocalDateTime {
            year: 2025,
            month: 3,
            day: 4,
            hour: 21,
            minute: 41,
            second: 30,
            weekday: 1,
        };
        let snapshot = SnapshotBuilder::new()
            .date_format(DateFormat::DdMmYyyyDot)
            .time_format(TimeFormat::Hour24);
        with_settings("en-GB", snapshot, || {
            let joined = |shape, width| {
                evening
                    .format(shape, width, TimePrecision::Minute)
                    .expect("BUG: English joins a day and 21:41")
            };
            assert_eq!(
                joined(DateShape::Numeric, NameWidth::Abbreviated),
                "04.03.2025, 21:41"
            );
            assert_eq!(
                joined(DateShape::DayMonthYear, NameWidth::Full),
                "4 March 2025 at 21:41"
            );
            assert_eq!(
                joined(DateShape::Weekday, NameWidth::Abbreviated),
                "Tue, 21:41"
            );
        });
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod off_device {
    use super::*;

    /// Monday the 14th of September 2026, 10:30 UTC — 12:30 in Prague.
    const SEPTEMBER_MORNING: crate::host::SystemTime = crate::host::SystemTime {
        unix_secs: 1_789_381_800,
    };

    fn with_system_tz(tz: Option<&str>, check: impl FnOnce()) {
        let mut snapshot = crate::system::SnapshotBuilder::new();
        if let Some(tz) = tz {
            snapshot = snapshot.timezone(tz);
        }
        crate::system::set_current(snapshot.build());
        check();
        crate::system::set_current(crate::system::Snapshot::empty());
    }

    #[test]
    #[expect(
        deprecated,
        reason = "the legacy formatters still answer older widgets"
    )]
    fn the_native_clock_reads_the_system_zone_the_host_would() {
        with_system_tz(Some("Europe/Prague"), || {
            let opts = FormatTimeOpts {
                with_seconds: true,
                ..FormatTimeOpts::default()
            };
            assert_eq!(format_time(SEPTEMBER_MORNING, opts), "12:30:00");
            assert_eq!(
                format_date(SEPTEMBER_MORNING, FormatDateOpts::default()),
                "14.09.2026"
            );
            assert_eq!(
                caption(&resolve_tz_for_label(None, SEPTEMBER_MORNING.unix_secs)),
                "Prague (+2)"
            );
        });
    }

    #[test]
    fn a_wall_clock_falls_back_to_the_system_zone_and_then_utc() {
        let hour_of = |tz: Option<&Tz>| {
            local_date_time_or_system(&SEPTEMBER_MORNING, tz).map(|local| local.hour)
        };
        let helsinki = Tz::from_runtime("Europe/Helsinki");
        let half_typed = Tz::from_runtime("Europe/Helsi");
        with_system_tz(Some("Europe/Prague"), || {
            assert_eq!(hour_of(Some(&helsinki)), Some(13), "the zone asked for");
            assert_eq!(
                hour_of(Some(&half_typed)),
                Some(12),
                "the system's, in place of a zone it does not ship"
            );
            assert_eq!(
                hour_of(None),
                Some(12),
                "the system's, with no zone asked for"
            );
        });
        with_system_tz(None, || {
            assert_eq!(hour_of(None), Some(10), "UTC");
        });
    }

    #[test]
    fn an_override_zone_the_system_does_not_know_reads_unknown() {
        with_system_tz(None, || {
            let helsinki = Tz::from_runtime("Europe/Helsinki");
            assert_eq!(
                caption(&resolve_tz_for_label(
                    Some(&helsinki),
                    SEPTEMBER_MORNING.unix_secs
                )),
                "Helsinki (+3)"
            );
            let half_typed = Tz::from_runtime("Europe/Helsi");
            assert_eq!(
                caption(&resolve_tz_for_label(
                    Some(&half_typed),
                    SEPTEMBER_MORNING.unix_secs
                )),
                "Helsi (unknown)"
            );
        });
    }
}

#[wasm_test]
fn f64_fixed_positive_with_decimals() {
    assert_eq!(format_f64_fixed(2.5, 2), "2.50");
    assert_eq!(format_f64_fixed(2.55, 2), "2.55");
    assert_eq!(format_f64_fixed(0.05, 2), "0.05");
    assert_eq!(format_f64_fixed(123.456, 2), "123.46");
    assert_eq!(format_f64_fixed(1.0, 3), "1.000");
}

#[wasm_test]
fn f64_fixed_zero_and_signed_zero() {
    assert_eq!(format_f64_fixed(0.0, 2), "0.00");
    assert_eq!(format_f64_fixed(-0.0, 2), "0.00");
}

#[wasm_test]
fn f64_fixed_negative() {
    assert_eq!(format_f64_fixed(-1.0, 2), "-1.00");
    assert_eq!(format_f64_fixed(-0.05, 2), "-0.05");
    assert_eq!(format_f64_fixed(-123.456, 2), "-123.46");
}

#[wasm_test]
fn f64_fixed_zero_decimals() {
    assert_eq!(format_f64_fixed(123.456, 0), "123");
    assert_eq!(format_f64_fixed(-2.5, 0), "-3");
    assert_eq!(format_f64_fixed(0.0, 0), "0");
}

#[wasm_test]
fn f64_fixed_clamps_excessive_decimals() {
    assert_eq!(format_f64_fixed(1.0, 10), "1.000000000");
    assert_eq!(format_f64_fixed(1.0, 9), "1.000000000");
}

#[wasm_test]
fn f64_fixed_saturates_what_i64_cannot_hold() {
    for value in [-1e19, f64::NEG_INFINITY] {
        assert_eq!(
            format_f64_fixed(value, 0),
            "-9223372036854775807",
            "{value}"
        );
    }
    assert_eq!(format_f64_fixed(1e19, 0), "9223372036854775807");
    assert_eq!(format_f64_fixed(f64::INFINITY, 2), "92233720368547758.07");
}

#[wasm_test]
fn f64_fixed_does_not_emit_negative_zero() {
    assert_eq!(format_f64_fixed(-0.001, 2), "0.00");
}

#[expect(
    deprecated,
    reason = "the legacy formatters still answer older widgets"
)]
mod si_carry {
    use super::{_host_format_number, _host_format_si_parts, si_scaled};
    use crate::types::SiPrefix;
    use crate::wasm_test;

    #[wasm_test]
    fn a_mantissa_that_rounds_to_a_thousand_takes_the_next_prefix() {
        assert_eq!(
            _host_format_si_parts(999.99e18, 4, "H/s"),
            (_host_format_number(1.0, 3), "ZH/s".to_owned())
        );
        assert_eq!(
            _host_format_si_parts(999.96, 4, "W"),
            (_host_format_number(1.0, 3), "kW".to_owned())
        );
        assert_eq!(
            _host_format_si_parts(-999.96, 4, "W"),
            (_host_format_number(-1.0, 3), "kW".to_owned())
        );
    }

    #[wasm_test]
    fn a_mantissa_that_rounds_short_of_a_thousand_keeps_its_prefix() {
        assert_eq!(
            _host_format_si_parts(999.94e18, 4, "H/s"),
            (_host_format_number(999.9, 1), "EH/s".to_owned())
        );
    }

    #[wasm_test]
    fn more_digits_than_an_f64_holds_are_held_to_its_seventeen() {
        let scaled = si_scaled(999_950.0, u32::MAX);
        assert_eq!(
            (scaled.prefix, scaled.decimals),
            (SiPrefix::Kilo, 14),
            "999.95 at 17 digits, 3 of them whole, rounds short of a thousand"
        );
    }
}

mod si_decimals {
    use super::si_decimals;
    use crate::wasm_test;

    #[wasm_test]
    fn targets_the_requested_significant_figures() {
        assert_eq!(si_decimals(13.2, 3), 1); // 13.2
        assert_eq!(si_decimals(154.0, 3), 0); // 154
        assert_eq!(si_decimals(9.11, 3), 2); // 9.11
        assert_eq!(si_decimals(312.5, 3), 0); // 313
        assert_eq!(si_decimals(0.0, 3), 2); // 0.00
    }
}

mod figures {
    use core::num::NonZeroUsize;

    use super::{FigureExt, Trend, WrittenExt, with_settings};
    use crate::figure::{
        Amount, CldrUnit, Digits, Figure, Measure, Part, Piece, Prefix, Style, Unit,
    };
    use crate::system::{NumberFormat, NumberStyle, SnapshotBuilder};
    use crate::types::Ratio;
    use crate::wasm_test;

    fn millions() -> Figure {
        Figure {
            amount: Amount::Value(1_234_567.891),
            unit: Unit::None,
            style: Style {
                digits: Digits::Decimals(2),
                ..Style::default()
            },
        }
    }

    fn hashrate() -> Figure {
        let terahash = Part::own("H", CldrUnit::DigitalBit).prefixed(Prefix::Decimal(12));
        Figure {
            amount: Amount::Value(123.44),
            unit: Unit::Measure(Measure::from(terahash).per(Part::cldr(CldrUnit::DurationSecond))),
            style: Style {
                digits: Digits::Significant(NonZeroUsize::new(4).expect("BUG: four is not zero")),
                ..Style::default()
            },
        }
    }

    fn digits_of(asked: &Figure) -> Option<String> {
        asked.format().map(|written| written.digits)
    }

    #[wasm_test]
    fn a_fixed_format_writes_the_owners_digits() {
        let snapshot = SnapshotBuilder::new().number_format(NumberFormat::DotGroupCommaDecimal);
        with_settings("en-GB", snapshot, || {
            assert_eq!(digits_of(&millions()).as_deref(), Some("1.234.567,89"));
        });
    }

    #[wasm_test]
    fn under_follow_the_device_language_writes_the_digits() {
        let snapshot = SnapshotBuilder::new().number_style(NumberStyle::FollowLanguage);
        with_settings("en-GB", snapshot, || {
            assert_eq!(digits_of(&millions()).as_deref(), Some("1,234,567.89"));
        });
    }

    #[wasm_test]
    fn a_figure_comes_in_the_pieces_the_language_writes() {
        let snapshot = SnapshotBuilder::new().number_style(NumberStyle::FollowLanguage);
        with_settings("en-GB", snapshot, || {
            let written = hashrate().format().expect("BUG: English writes a hashrate");
            assert_eq!(written.before, None);
            let after = written
                .after
                .as_ref()
                .expect("BUG: English writes the unit after");
            assert_eq!(
                written.pieces().collect::<Vec<_>>(),
                [
                    Piece::Digits("123.4"),
                    Piece::Gap(&after.gap),
                    Piece::Unit("TH/s"),
                ]
            );
            assert!(
                !after.gap.is_empty(),
                "English parts the unit from the digits"
            );
        });
    }

    #[wasm_test]
    fn a_bare_number_takes_the_digits_it_is_asked_for() {
        let snapshot = SnapshotBuilder::new().number_style(NumberStyle::FollowLanguage);
        with_settings("en-GB", snapshot, || {
            assert_eq!(
                Figure::number(1_234.56, Digits::Decimals(1))
                    .format_text()
                    .as_deref(),
                Some("1,234.6")
            );
            let three = NonZeroUsize::new(3).expect("BUG: three is not zero");
            assert_eq!(
                Figure::number(1.234_56, Digits::Significant(three))
                    .format_text()
                    .as_deref(),
                Some("1.23")
            );
        });
    }

    #[wasm_test]
    fn what_the_language_cannot_write_is_no_figure() {
        let snapshot = SnapshotBuilder::new().number_style(NumberStyle::FollowLanguage);
        with_settings("en-GB", snapshot, || {
            let myriawatt = Part::cldr(CldrUnit::PowerWatt).prefixed(Prefix::Decimal(4));
            let unnamed = Figure {
                unit: Unit::Measure(myriawatt.into()),
                ..millions()
            };
            assert!(millions().format().is_some(), "the same number, bare");
            assert_eq!(unnamed.format(), None, "no language names a myriawatt");
        });
    }

    #[wasm_test]
    fn a_unit_too_long_to_carry_is_no_figure() {
        // One part is written whole, so only the answer's length byte refuses it.
        let own = || Part::own("x".repeat(255), CldrUnit::DigitalBit);
        let too_long = Figure {
            unit: Unit::Measure(own().prefixed(Prefix::Decimal(3)).into()),
            ..millions()
        };
        let fits = Figure {
            unit: Unit::Measure(own().into()),
            ..millions()
        };
        let snapshot = SnapshotBuilder::new().number_style(NumberStyle::FollowLanguage);
        with_settings("en-GB", snapshot, || {
            assert!(fits.format().is_some(), "the unit alone fills an answer");
            assert_eq!(too_long.format(), None, "its `k` takes it one byte past");
        });
    }

    #[wasm_test]
    fn a_figure_too_long_to_ask_for_is_no_figure() {
        let long_id = || Part::own("a", CldrUnit::ConcentrMilligramOfglucosePerDeciliter);
        let unit = |divisors: usize| {
            (0..divisors).fold(
                Measure::from(Part::own("x", CldrUnit::DigitalBit)),
                |unit, _| unit.per(long_id()),
            )
        };
        let over = |divisors| Figure {
            unit: Unit::Measure(unit(divisors)),
            ..millions()
        };
        let snapshot = SnapshotBuilder::new().number_style(NumberStyle::FollowLanguage);
        with_settings("en-GB", snapshot, || {
            assert!(over(10).format().is_some(), "ten such divisors are written");
            assert_eq!(
                over(100).format(),
                None,
                "a hundred are past what a device reads"
            );
        });
    }

    #[wasm_test]
    fn a_change_reads_the_way_its_written_sign_does() {
        let snapshot = SnapshotBuilder::new().number_style(NumberStyle::FollowLanguage);
        with_settings("en-GB", snapshot, || {
            for (percent, text, trend) in [
                (1.82, "+1.82%", Trend::Rises),
                (0.003, "0.00%", Trend::Flat),
                (0.0, "0.00%", Trend::Flat),
                (-0.003, "0.00%", Trend::Flat),
                (-0.77, "-0.77%", Trend::Falls),
            ] {
                let change = Ratio::from_percent(percent)
                    .figure(2)
                    .format_change()
                    .expect("BUG: English writes a percent");
                assert_eq!(change.written.text(), text, "{percent}");
                assert_eq!(change.trend, trend, "{percent}");
            }
        });
    }

    #[wasm_test]
    fn a_range_has_no_direction() {
        let range = Figure {
            amount: Amount::Range {
                start: -5.0,
                end: -3.0,
            },
            ..millions()
        };
        let snapshot = SnapshotBuilder::new().number_style(NumberStyle::FollowLanguage);
        with_settings("en-GB", snapshot, || {
            assert!(range.format().is_some(), "the range itself is written");
            assert_eq!(range.format_change(), None);
        });
    }
}

mod spans {
    use super::WrittenExt;
    use crate::figure::{Affix, Affixed, Joined, ListText, NonEmptyText, SignAt, Signed};
    use crate::{FontWeight, Span, style, wasm_test};

    const NUMBER_WEIGHT: FontWeight = FontWeight::BOLD;
    const UNIT_SIZE: u32 = 12;

    fn shown(text: &str) -> NonEmptyText {
        NonEmptyText::new(text).expect("BUG: a sample's text is never empty")
    }

    /// Each span's text, and whether it took the unit's style.
    fn styled(written: &Affixed) -> Vec<(String, bool)> {
        split(written.spans(style!(weight: NUMBER_WEIGHT), style!(size: UNIT_SIZE)))
    }

    fn split(spans: Vec<Span>) -> Vec<(String, bool)> {
        spans
            .into_iter()
            .map(|span| {
                let unit = span.size == Some(UNIT_SIZE);
                assert_eq!(
                    span.weight == Some(NUMBER_WEIGHT),
                    !unit,
                    "{:?} takes one style or the other",
                    span.text
                );
                (span.text, unit)
            })
            .collect()
    }

    #[wasm_test]
    fn each_gap_is_the_numbers_and_the_units_text_on_either_side_its_own() {
        let beaufort = Affixed {
            sign: Some(Signed {
                text: shown("-"),
                at: SignAt::Figure,
            }),
            digits: "5".to_owned(),
            before: Some(Affix {
                text: shown("蒲福風級"),
                gap: " ".to_owned(),
            }),
            after: Some(Affix {
                text: shown("級"),
                gap: " ".to_owned(),
            }),
        };
        assert_eq!(
            styled(&beaufort),
            [
                ("-".to_owned(), false),
                ("蒲福風級".to_owned(), true),
                (" ".to_owned(), false),
                ("5".to_owned(), false),
                (" ".to_owned(), false),
                ("級".to_owned(), true),
            ]
        );
    }

    #[wasm_test]
    fn the_words_between_joined_figures_are_styled_as_their_units() {
        let part = |digits: &str, unit: &str| Affixed {
            sign: None,
            digits: digits.to_owned(),
            before: None,
            after: Some(Affix {
                text: shown(unit),
                gap: String::new(),
            }),
        };
        let text = ListText {
            before: String::new(),
            after: vec![" eta ".to_owned(), String::new()],
        };
        let joined = Joined::new(vec![part("2", "e."), part("3", "h")], text)
            .expect("BUG: text after each figure");
        assert_eq!(
            split(joined.spans(style!(weight: NUMBER_WEIGHT), style!(size: UNIT_SIZE))),
            [
                ("2".to_owned(), false),
                ("e.".to_owned(), true),
                (" eta ".to_owned(), true),
                ("3".to_owned(), false),
                ("h".to_owned(), true),
            ]
        );
    }
}
