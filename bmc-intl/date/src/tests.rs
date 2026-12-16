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

use crate::{Clock, DateShape, DayPeriod, NameWidth, Side, TimePart, TimePiece, TimePrecision};

#[test]
fn every_shape_width_precision_and_part_keeps_its_number() {
    use DateShape as S;

    for (number, shape) in [
        (0, S::Numeric),
        (1, S::NumericDayMonth),
        (2, S::DayMonth),
        (3, S::DayMonthYear),
        (4, S::WeekdayDayMonth),
        (5, S::WeekdayDayMonthYear),
        (6, S::MonthYear),
        (7, S::Weekday),
        (8, S::Month),
        (9, S::Year),
    ] {
        assert_eq!(shape as u32, number, "{shape:?}");
        assert_eq!(DateShape::try_from(number), Ok(shape));
    }
    for (number, width) in [(0, NameWidth::Abbreviated), (1, NameWidth::Full)] {
        assert_eq!(width as u32, number, "{width:?}");
        assert_eq!(NameWidth::try_from(number), Ok(width));
    }
    for (number, precision) in [
        (0, TimePrecision::Hour),
        (1, TimePrecision::Minute),
        (2, TimePrecision::Second),
    ] {
        assert_eq!(precision as u32, number, "{precision:?}");
        assert_eq!(TimePrecision::try_from(number), Ok(precision));
    }
    for (number, part) in [
        (0, TimePart::Hour),
        (1, TimePart::Minute),
        (2, TimePart::Separator),
        (3, TimePart::DayPeriod),
        (4, TimePart::Gap),
        (5, TimePart::Second),
    ] {
        assert_eq!(part as u8, number, "{part:?}");
        assert_eq!(TimePart::try_from(number), Ok(part));
    }
}

#[test]
fn the_number_after_the_last_of_each_is_refused() {
    assert_eq!(DateShape::try_from(10), Err(10), "a shape this list lacks");
    assert_eq!(NameWidth::try_from(2), Err(2), "a width this list lacks");
    assert_eq!(
        TimePrecision::try_from(3),
        Err(3),
        "a precision this list lacks"
    );
    assert_eq!(TimePart::try_from(6), Err(6), "a part this list lacks");
}

mod clocks {
    use super::{Clock, DayPeriod, Side, TimePart as P, TimePiece};
    use bmc_shared_utils::typography::NARROW_NBSP;

    fn clock(written: &[(P, &str)]) -> Clock {
        let pieces: Vec<TimePiece> = written
            .iter()
            .map(|(part, text)| TimePiece {
                part: *part,
                text: (*text).to_owned(),
            })
            .collect();
        Clock::from_pieces(&pieces)
    }

    fn day_period(text: &str, side: Side) -> DayPeriod {
        DayPeriod {
            text: text.to_owned(),
            side,
        }
    }

    #[test]
    fn a_day_period_written_after_the_digits_follows_them() {
        assert_eq!(
            clock(&[
                (P::Hour, "9"),
                (P::Separator, ":"),
                (P::Minute, "41"),
                (P::Gap, NARROW_NBSP),
                (P::DayPeriod, "PM"),
            ]),
            Clock {
                digits: "9:41".to_owned(),
                day_period: Some(day_period("PM", Side::After)),
            }
        );
    }

    #[test]
    fn a_day_period_written_first_leads_the_digits() {
        assert_eq!(
            clock(&[
                (P::DayPeriod, "下午"),
                (P::Hour, "9"),
                (P::Separator, ":"),
                (P::Minute, "41"),
            ]),
            Clock {
                digits: "9:41".to_owned(),
                day_period: Some(day_period("下午", Side::Before)),
            }
        );
    }

    /// Korean writes `오후 9:41`, a space after the day period that leads.
    #[test]
    fn the_space_after_a_leading_day_period_is_the_screens_to_draw() {
        assert_eq!(
            clock(&[
                (P::DayPeriod, "오후"),
                (P::Gap, " "),
                (P::Hour, "9"),
                (P::Separator, ":"),
                (P::Minute, "41"),
            ]),
            Clock {
                digits: "9:41".to_owned(),
                day_period: Some(day_period("오후", Side::Before)),
            }
        );
    }

    #[test]
    fn text_beside_the_day_period_other_than_a_space_stays_with_the_digits() {
        let lettered = clock(&[(P::Hour, "9"), (P::Gap, " h"), (P::DayPeriod, "PM")]);
        assert_eq!(lettered.digits, "9 h");
    }

    /// A pattern such as `'at' a h:mm`: the period comes before
    /// the hour, but the digits a screen draws start with `at`.
    #[test]
    fn a_day_period_after_other_text_follows_the_digits_even_before_the_hour() {
        let worded = clock(&[
            (P::Gap, "at "),
            (P::DayPeriod, "pm"),
            (P::Gap, " "),
            (P::Hour, "9"),
            (P::Separator, ":"),
            (P::Minute, "41"),
        ]);
        assert_eq!(
            worded.day_period.map(|period| period.side),
            Some(Side::After)
        );
    }

    #[test]
    fn a_twenty_four_hour_time_has_no_day_period() {
        assert_eq!(
            clock(&[(P::Hour, "21"), (P::Separator, ":"), (P::Minute, "41")]),
            Clock {
                digits: "21:41".to_owned(),
                day_period: None,
            }
        );
    }
}
