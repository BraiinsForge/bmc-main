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

//! Dates and times written by shape, as the owner's layout and the device language ask.
//!
//! A peer built before a new shape, width, precision or time part refuses
//! each request or answer that carries it: an older widget reads such a time as none.
//!
//! With the `host` feature, the writing too,
//! the same for the host's imports and native SDK builds.

pub use bmc_intl_date::{
    Clock, DateShape, DayPeriod, NameWidth, Side, TimePart, TimePiece, TimePrecision,
};
use bmc_ui::wire::{Reader, Writer};

use crate::wire::{Text, Wire, decode, encode_with};

/// A time of day's pieces as they cross the boundary:
/// a count byte, then per piece its part and its text.
///
/// `None` for more pieces than a count byte
/// or a text longer than a length byte.
#[must_use]
pub fn encode_time_parts(pieces: &[TimePiece]) -> Option<Vec<u8>> {
    encode_with(|out| put_pieces(pieces, out))
}

/// Read what [`encode_time_parts`] wrote, or `None` for a part
/// this side does not know, bytes cut short or bytes left over.
#[must_use]
pub fn decode_time_parts(bytes: &[u8]) -> Option<Vec<TimePiece>> {
    decode(bytes)
}

impl Wire for TimePart {
    fn put(&self, out: &mut Writer<'_>) {
        out.u8(*self as u8);
    }

    fn take(bytes: &mut Reader<'_>) -> Option<Self> {
        Self::try_from(bytes.u8().ok()?).ok()
    }
}

impl Wire for TimePiece {
    fn put(&self, out: &mut Writer<'_>) {
        self.part.put(out);
        Text::from(&self.text).put(out);
    }

    fn take(bytes: &mut Reader<'_>) -> Option<Self> {
        Some(Self {
            part: TimePart::take(bytes)?,
            text: Text::take(bytes)?.into(),
        })
    }
}

impl Wire for Vec<TimePiece> {
    fn put(&self, out: &mut Writer<'_>) {
        put_pieces(self, out);
    }

    fn take(bytes: &mut Reader<'_>) -> Option<Self> {
        (0..bytes.u8().ok()?)
            .map(|_| TimePiece::take(bytes))
            .collect()
    }
}

fn put_pieces(pieces: &[TimePiece], out: &mut Writer<'_>) {
    out.count_u8(
        pieces.len(),
        "a time of day has more pieces than a byte counts",
    );
    for piece in pieces {
        piece.put(out);
    }
}

#[cfg(feature = "host")]
pub use bmc_shared_time::time::DateLayout;
#[cfg(feature = "host")]
pub use writing::{write_date, write_date_range, write_date_time, write_time_parts};

#[cfg(feature = "host")]
mod writing {
    use bmc_intl::{Intl, NamesOrder};
    use bmc_shared_time::time::{DateFormat, DateLayout};
    use chrono::{NaiveDate, NaiveTime};

    use super::{DateShape, NameWidth, TimePiece, TimePrecision};
    use crate::system;
    use crate::time::{CalendarDate, LocalDateTime};

    /// `date` as `shape` asks: under Follow as `intl`'s language writes it.
    /// Under a fixed layout, a numeric date is the layout's own.
    /// One with names takes the language's, the day before the month
    /// unless the layout [names the month first](system::DateFormat::names_month_first).
    /// `None` for a day the calendar does not hold, and past the year 9999.
    #[must_use]
    pub fn write_date(
        intl: &Intl,
        layout: DateLayout,
        date: CalendarDate,
        shape: DateShape,
        width: NameWidth,
    ) -> Option<String> {
        let date = naive(date)?;
        let DateLayout::Fixed(format) = layout else {
            return intl.date(date, shape, width);
        };
        let pattern = match shape {
            DateShape::Numeric => format.format_string(),
            DateShape::NumericDayMonth => day_month_pattern(format),
            DateShape::Year => "%Y",
            named @ (DateShape::DayMonth
            | DateShape::DayMonthYear
            | DateShape::WeekdayDayMonth
            | DateShape::WeekdayDayMonthYear
            | DateShape::MonthYear
            | DateShape::Weekday
            | DateShape::Month) => {
                return intl.fixed_date(date, named, width, names_order(format));
            }
        };
        Some(date.format(pattern).to_string())
    }

    fn names_order(format: DateFormat) -> NamesOrder {
        if system::DateFormat::from(format).names_month_first() {
            NamesOrder::MonthFirst
        } else {
            NamesOrder::DayFirst
        }
    }

    /// From `start` to `end` as `shape` asks: under Follow as `intl`'s language writes
    /// a range, under a fixed layout with the language's names in [`write_date`]'s order.
    ///
    /// `None` where `bmc-intl` writes no range for that shape and width,
    /// and for a day the calendar does not hold or past the year 9999.
    #[must_use]
    pub fn write_date_range(
        intl: &Intl,
        layout: DateLayout,
        start: CalendarDate,
        end: CalendarDate,
        shape: DateShape,
        width: NameWidth,
    ) -> Option<String> {
        let (start, end) = (naive(start)?, naive(end)?);
        match layout {
            DateLayout::FollowLanguage => intl.date_range(start, end, shape, width),
            DateLayout::Fixed(format) => {
                intl.fixed_date_range(start, end, shape, width, names_order(format))
            }
        }
    }

    /// The time of day to `precision` as `intl`'s language writes it on the owner's clock,
    /// whatever the date layout: a time of day has no fixed layout.
    /// `None` for a time the clock does not show.
    #[must_use]
    pub fn write_time_parts(
        intl: &Intl,
        hour: u8,
        minute: u8,
        second: u8,
        clock: system::TimeFormat,
        precision: TimePrecision,
    ) -> Option<Vec<TimePiece>> {
        let time = NaiveTime::from_hms_opt(u32::from(hour), u32::from(minute), u32::from(second))?;
        Some(intl.time_parts(time, clock.into(), precision))
    }

    /// The day `at` falls on as `shape` asks and its time of day to `precision`,
    /// joined as `intl`'s language joins the two: `12/24/2025, 9:41 PM`.
    ///
    /// [`DateShape::Weekday`] takes the language's own pattern
    /// for a weekday and a time instead: `Wed, 9:41 PM`.
    ///
    /// `None` where [`write_date`] or [`write_time_parts`] is.
    #[must_use]
    pub fn write_date_time(
        intl: &Intl,
        layout: DateLayout,
        at: LocalDateTime,
        clock: system::TimeFormat,
        shape: DateShape,
        width: NameWidth,
        precision: TimePrecision,
    ) -> Option<String> {
        if shape == DateShape::Weekday {
            let time = NaiveTime::from_hms_opt(
                u32::from(at.hour),
                u32::from(at.minute),
                u32::from(at.second),
            )?;
            return intl.weekday_time(naive(at.date())?, time, width, clock.into(), precision);
        }
        let date = write_date(intl, layout, at.date(), shape, width)?;
        let time: String = write_time_parts(intl, at.hour, at.minute, at.second, clock, precision)?
            .into_iter()
            .map(|piece| piece.text)
            .collect();
        Some(intl.join_date_time(&date, &time, shape, width))
    }

    /// The last year ICU4X's calendar holds,
    /// so a fixed layout stops where Follow does.
    const LAST_YEAR: u16 = 9_999;

    fn naive(date: CalendarDate) -> Option<NaiveDate> {
        if date.year > LAST_YEAR {
            return None;
        }
        NaiveDate::from_ymd_opt(
            i32::from(date.year),
            u32::from(date.month),
            u32::from(date.day),
        )
    }

    /// A fixed layout's numeric date without its year.
    fn day_month_pattern(format: DateFormat) -> &'static str {
        match format {
            DateFormat::DdMmYyyyDot => "%d.%m",
            DateFormat::DdMmYyyySlash => "%d/%m",
            DateFormat::DMYyyySlash => "%-d/%-m",
            DateFormat::MDYyyySlash | DateFormat::YyyyMDSlash => "%-m/%-d",
            DateFormat::DdMmYyyyDash => "%d-%m",
            DateFormat::YyyyMmDdDot => "%m.%d",
            DateFormat::YyyyMmDdDash => "%m-%d",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{TimePart, TimePiece, decode_time_parts, encode_time_parts};

    fn piece(part: TimePart, text: &str) -> TimePiece {
        TimePiece {
            part,
            text: text.to_owned(),
        }
    }

    #[test]
    fn a_time_of_day_survives_the_trip_it_encodes_itself_for() {
        let pieces = vec![
            piece(TimePart::DayPeriod, "下午"),
            piece(TimePart::Hour, "9"),
            piece(TimePart::Separator, ":"),
            piece(TimePart::Minute, "41"),
            piece(TimePart::Separator, ":"),
            piece(TimePart::Second, "30"),
        ];
        let bytes = encode_time_parts(&pieces).expect("BUG: every piece fits its bytes");
        assert_eq!(decode_time_parts(&bytes), Some(pieces));
    }

    #[test]
    fn a_time_of_day_cut_short_reads_as_nothing() {
        let bytes = encode_time_parts(&[piece(TimePart::Hour, "21")])
            .expect("BUG: every piece fits its bytes");
        assert_eq!(decode_time_parts(&bytes[..bytes.len() - 1]), None);
    }

    #[test]
    fn a_time_of_day_followed_by_more_reads_as_nothing() {
        let mut bytes = encode_time_parts(&[piece(TimePart::Hour, "21")])
            .expect("BUG: every piece fits its bytes");
        bytes.push(0);
        assert_eq!(decode_time_parts(&bytes), None);
    }

    #[test]
    fn more_pieces_than_a_count_byte_are_not_encoded() {
        let pieces = vec![piece(TimePart::Gap, " "); 256];
        assert_eq!(encode_time_parts(&pieces), None);
    }

    #[test]
    fn a_text_longer_than_its_length_byte_is_not_encoded() {
        let long = "1".repeat(256);
        assert_eq!(encode_time_parts(&[piece(TimePart::Hour, &long)]), None);
    }

    #[test]
    fn a_part_this_side_does_not_know_reads_as_nothing() {
        assert_eq!(decode_time_parts(&[1, 0xff, 1, b'x']), None);
    }

    #[test]
    fn a_time_of_day_keeps_its_bytes() {
        let pieces = [
            piece(TimePart::Hour, "9"),
            piece(TimePart::Gap, " "),
            piece(TimePart::DayPeriod, "PM"),
        ];
        assert_eq!(
            encode_time_parts(&pieces).expect("BUG: every piece fits its bytes"),
            [3, 0, 1, b'9', 4, 1, b' ', 3, 2, b'P', b'M']
        );
    }

    #[cfg(feature = "host")]
    mod writing {
        use bmc_intl::Language;
        use bmc_shared_time::time::{DateFormat, DateLayout};
        use bmc_shared_utils::typography::NARROW_NBSP;

        use crate::date_text::{
            DateShape, NameWidth, TimePrecision, write_date, write_date_range, write_date_time,
        };
        use crate::system::TimeFormat;
        use crate::time::{CalendarDate, LocalDateTime};

        /// Tuesday the 4th of March 2025: a day and a month below ten and unlike each other,
        /// so that the padding and the order both show.
        const TUESDAY: CalendarDate = CalendarDate {
            year: 2025,
            month: 3,
            day: 4,
            weekday: 1,
        };

        fn written(layout: DateLayout, shape: DateShape, width: NameWidth) -> Option<String> {
            let intl = bmc_intl::shared_formatter(Language::EN_US);
            write_date(&intl, layout, TUESDAY, shape, width)
        }

        /// What the widgets wrote for each layout before they asked by shape.
        #[test]
        fn a_fixed_layout_writes_day_and_month_as_the_widgets_did() {
            for (format, expected) in [
                (DateFormat::DdMmYyyyDot, "04.03"),
                (DateFormat::DdMmYyyySlash, "04/03"),
                (DateFormat::DMYyyySlash, "4/3"),
                (DateFormat::MDYyyySlash, "3/4"),
                (DateFormat::DdMmYyyyDash, "04-03"),
                (DateFormat::YyyyMDSlash, "3/4"),
                (DateFormat::YyyyMmDdDot, "03.04"),
                (DateFormat::YyyyMmDdDash, "03-04"),
            ] {
                assert_eq!(
                    written(
                        DateLayout::Fixed(format),
                        DateShape::NumericDayMonth,
                        NameWidth::Abbreviated
                    )
                    .as_deref(),
                    Some(expected),
                    "{format:?}"
                );
            }
        }

        #[test]
        fn only_the_us_layout_names_the_month_first() {
            use DateShape as S;
            use NameWidth::{Abbreviated as A, Full as F};

            let day_first_layouts = [
                DateFormat::DdMmYyyyDot,
                DateFormat::DdMmYyyySlash,
                DateFormat::DMYyyySlash,
                DateFormat::DdMmYyyyDash,
                DateFormat::YyyyMDSlash,
                DateFormat::YyyyMmDdDot,
                DateFormat::YyyyMmDdDash,
            ];
            #[rustfmt::skip]
            let named = [
                (S::DayMonth,            A, "4 Mar",                "Mar 4"),
                (S::DayMonth,            F, "4 March",              "March 4"),
                (S::DayMonthYear,        A, "4 Mar 2025",           "Mar 4, 2025"),
                (S::DayMonthYear,        F, "4 March 2025",         "March 4, 2025"),
                (S::WeekdayDayMonth,     A, "Tue 4 Mar",            "Tue, Mar 4"),
                (S::WeekdayDayMonth,     F, "Tuesday 4 March",      "Tuesday, March 4"),
                (S::WeekdayDayMonthYear, A, "Tue 4 Mar 2025",       "Tue, Mar 4, 2025"),
                (S::WeekdayDayMonthYear, F, "Tuesday 4 March 2025", "Tuesday, March 4, 2025"),
                (S::MonthYear,           A, "Mar 2025",             "Mar 2025"),
                (S::MonthYear,           F, "March 2025",           "March 2025"),
                (S::Weekday,             A, "Tue",                  "Tue"),
                (S::Weekday,             F, "Tuesday",              "Tuesday"),
                (S::Month,               A, "Mar",                  "Mar"),
                (S::Month,               F, "March",                "March"),
                (S::Year,                A, "2025",                 "2025"),
                (S::Year,                F, "2025",                 "2025"),
            ];
            for (shape, width, day_first, month_first) in named {
                for format in day_first_layouts {
                    assert_eq!(
                        written(DateLayout::Fixed(format), shape, width).as_deref(),
                        Some(day_first),
                        "{format:?} {shape:?} {width:?}"
                    );
                }
                assert_eq!(
                    written(DateLayout::Fixed(DateFormat::MDYyyySlash), shape, width).as_deref(),
                    Some(month_first),
                    "{shape:?} {width:?}"
                );
            }
        }

        #[test]
        fn a_fixed_layout_writes_the_names_in_the_device_language() {
            let profile = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../assets/intl/profile-languages");
            let (translations, report) = bmc_intl::Translations::load(&[profile]);
            assert!(report.is_clean(), "{report}");
            let intl = translations.formatter(Language::ZH);
            assert_eq!(
                write_date(
                    &intl,
                    DateLayout::Fixed(DateFormat::DdMmYyyyDot),
                    TUESDAY,
                    DateShape::WeekdayDayMonth,
                    NameWidth::Abbreviated
                )
                .as_deref(),
                Some("周二 4日 3月")
            );
        }

        #[test]
        fn under_follow_the_language_writes_the_date() {
            assert_eq!(
                written(
                    DateLayout::FollowLanguage,
                    DateShape::Numeric,
                    NameWidth::Abbreviated
                )
                .as_deref(),
                Some("3/4/2025")
            );
        }

        #[test]
        fn both_layouts_stop_after_the_year_9999() {
            let intl = bmc_intl::shared_formatter(Language::EN_US);
            let last = CalendarDate::new(9_999, 12, 31).expect("BUG: a calendar date");
            let past = CalendarDate::new(10_000, 1, 1).expect("BUG: a calendar date");
            for layout in [
                DateLayout::Fixed(DateFormat::DdMmYyyyDot),
                DateLayout::FollowLanguage,
            ] {
                let year =
                    |date| write_date(&intl, layout, date, DateShape::Year, NameWidth::Abbreviated);
                assert_eq!(year(last).as_deref(), Some("9999"), "{layout:?}");
                assert_eq!(year(past), None, "{layout:?}");
            }
        }

        #[test]
        fn a_fixed_layout_writes_a_range_in_its_own_order() {
            let intl = bmc_intl::shared_formatter(Language::EN_US);
            let end = CalendarDate {
                day: 6,
                weekday: 3,
                ..TUESDAY
            };
            let range = |layout| {
                write_date_range(
                    &intl,
                    layout,
                    TUESDAY,
                    end,
                    DateShape::DayMonth,
                    NameWidth::Abbreviated,
                )
            };
            assert_eq!(
                range(DateLayout::Fixed(DateFormat::DdMmYyyyDot)).as_deref(),
                Some("4 – 6 Mar")
            );
            assert_eq!(
                range(DateLayout::Fixed(DateFormat::MDYyyySlash)).as_deref(),
                Some("Mar 4 – Mar 6")
            );
            let follow = range(DateLayout::FollowLanguage).expect("BUG: en-US writes a range");
            assert_eq!(
                follow.matches("Mar").count(),
                1,
                "{follow:?} names the month the two share once"
            );
        }

        #[test]
        fn a_date_and_a_time_keep_the_layouts_date_within_the_languages_glue() {
            let intl = bmc_intl::shared_formatter(Language::EN_US);
            let evening = LocalDateTime {
                year: TUESDAY.year,
                month: TUESDAY.month,
                day: TUESDAY.day,
                hour: 21,
                minute: 41,
                second: 0,
                weekday: TUESDAY.weekday,
            };
            let written = |layout, shape| {
                write_date_time(
                    &intl,
                    layout,
                    evening,
                    TimeFormat::Hour12,
                    shape,
                    NameWidth::Abbreviated,
                    TimePrecision::Minute,
                )
            };
            for (layout, shape, expected) in [
                (
                    DateLayout::FollowLanguage,
                    DateShape::Numeric,
                    ["3/4/2025, 9:41", NARROW_NBSP, "PM"].concat().as_str(),
                ),
                (
                    DateLayout::Fixed(DateFormat::DdMmYyyyDot),
                    DateShape::Numeric,
                    ["04.03.2025, 9:41", NARROW_NBSP, "PM"].concat().as_str(),
                ),
                (
                    DateLayout::Fixed(DateFormat::DdMmYyyyDot),
                    DateShape::WeekdayDayMonth,
                    ["Tue 4 Mar, 9:41", NARROW_NBSP, "PM"].concat().as_str(),
                ),
                (
                    DateLayout::Fixed(DateFormat::DdMmYyyyDot),
                    DateShape::Weekday,
                    ["Tue, 9:41", NARROW_NBSP, "PM"].concat().as_str(),
                ),
            ] {
                assert_eq!(
                    written(layout, shape).as_deref(),
                    Some(expected),
                    "{layout:?} {shape:?}"
                );
            }
        }
    }
}
