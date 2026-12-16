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

//! Days, times and durations as the alarm screens word them.

use bmc_intl::{Intl, NameWidth, TimePrecision, TimeUnit, format_message};
use bmc_shared_time::time::TimeSystem;
use bmc_system_overlay::Days;
use chrono::{NaiveDate, NaiveTime};

/// A day of the week, numbered as the protocol numbers it: Monday 1 through Sunday 7.
///
/// The tray's own rather than the wire's, which is non-exhaustive: every day the tray words is one of these seven.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Weekday {
    #[default]
    Monday = 1,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl Weekday {
    /// Monday through Sunday.
    pub const ALL: [Self; 7] = [
        Self::Monday,
        Self::Tuesday,
        Self::Wednesday,
        Self::Thursday,
        Self::Friday,
        Self::Saturday,
        Self::Sunday,
    ];

    /// The day the compositor named; `None` for one a newer protocol might add.
    #[must_use]
    pub fn from_wire(day: bmc_system_overlay::Weekday) -> Option<Self> {
        use bmc_system_overlay::Weekday as Wire;
        match day {
            Wire::Monday => Some(Self::Monday),
            Wire::Tuesday => Some(Self::Tuesday),
            Wire::Wednesday => Some(Self::Wednesday),
            Wire::Thursday => Some(Self::Thursday),
            Wire::Friday => Some(Self::Friday),
            Wire::Saturday => Some(Self::Saturday),
            Wire::Sunday => Some(Self::Sunday),
            // The wire enum is non-exhaustive.
            _ => None,
        }
    }

    pub const WEEKDAYS: Days = Days::Monday
        .union(Days::Tuesday)
        .union(Days::Wednesday)
        .union(Days::Thursday)
        .union(Days::Friday);
    pub const WEEKENDS: Days = Days::Saturday.union(Days::Sunday);

    /// The day among an alarm's days.
    #[must_use]
    pub fn day(self) -> Days {
        match self {
            Self::Monday => Days::Monday,
            Self::Tuesday => Days::Tuesday,
            Self::Wednesday => Days::Wednesday,
            Self::Thursday => Days::Thursday,
            Self::Friday => Days::Friday,
            Self::Saturday => Days::Saturday,
            Self::Sunday => Days::Sunday,
        }
    }

    /// The seven days in the order a week starting on `first` shows them.
    #[must_use]
    pub fn week_from(first: Self) -> [Self; 7] {
        let start = first as usize - 1;
        std::array::from_fn(|index| Self::ALL[(start + index) % 7])
    }
}

/// The day's two-letter name, such as "Mo", for a day chip or an alarm's day letters.
#[must_use]
pub fn weekday_label(intl: &Intl, day: Weekday) -> String {
    match day {
        Weekday::Monday => format_message!(
            intl,
            default_message: "Mo",
            description: "Monday, shortened to fit a small round button and a row of seven day letters; two letters, or one character",
        ),
        Weekday::Tuesday => format_message!(
            intl,
            default_message: "Tu",
            description: "Tuesday, shortened to fit a small round button and a row of seven day letters; two letters, or one character",
        ),
        Weekday::Wednesday => format_message!(
            intl,
            default_message: "We",
            description: "Wednesday, shortened to fit a small round button and a row of seven day letters; two letters, or one character",
        ),
        Weekday::Thursday => format_message!(
            intl,
            default_message: "Th",
            description: "Thursday, shortened to fit a small round button and a row of seven day letters; two letters, or one character",
        ),
        Weekday::Friday => format_message!(
            intl,
            default_message: "Fr",
            description: "Friday, shortened to fit a small round button and a row of seven day letters; two letters, or one character",
        ),
        Weekday::Saturday => format_message!(
            intl,
            default_message: "Sa",
            description: "Saturday, shortened to fit a small round button and a row of seven day letters; two letters, or one character",
        ),
        Weekday::Sunday => format_message!(
            intl,
            default_message: "Su",
            description: "Sunday, shortened to fit a small round button and a row of seven day letters; two letters, or one character",
        ),
    }
}

/// When the next alarm rings, as "Next: Tue, 07:00",
/// the day and the time in the language's own pattern for the two.
#[must_use]
pub fn next_ring_label(
    intl: &Intl,
    day: Weekday,
    hour: u32,
    minute: u32,
    clock: HourFormat,
) -> String {
    // Any date on `day` names it: 2024 opened on a Monday.
    let date = NaiveDate::from_ymd_opt(2024, 1, day as u32)
        .expect("BUG: January 2024 has its first seven days");
    let time = time_of_day(hour, minute);
    let when = intl
        .weekday_time(
            date,
            time,
            NameWidth::Abbreviated,
            clock.system(),
            TimePrecision::Minute,
        )
        .unwrap_or_else(|| intl.time(time, clock.system(), TimePrecision::Minute));
    format_message!(
        intl,
        default_message: "Next: {when}",
        description: "Settings tray, when the next alarm rings: under Alarms in Settings and on the main page's Alarms tile; when is the weekday and the time of day, such as Tue, 07:00",
        values: { when: when },
    )
}

/// How the user reads the time, as bmc reports the setting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HourFormat {
    #[default]
    H24,
    H12,
}

impl HourFormat {
    /// The clock the compositor named; `None` for one a newer protocol might add.
    #[must_use]
    pub fn from_wire(system: bmc_system_overlay::TimeSystem) -> Option<Self> {
        use bmc_system_overlay::TimeSystem as Wire;
        match system {
            Wire::Hour12 => Some(Self::H12),
            Wire::Hour24 => Some(Self::H24),
            // The wire enum is non-exhaustive.
            _ => None,
        }
    }

    /// The clock as `bmc_intl` takes it.
    #[must_use]
    pub fn system(self) -> TimeSystem {
        match self {
            Self::H24 => TimeSystem::Hour24,
            Self::H12 => TimeSystem::Hour12,
        }
    }
}

/// An hour and a minute from the wire, wrapped onto the dial.
fn time_of_day(hour: u32, minute: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(hour % 24, minute % 60, 0).expect("BUG: wrapped onto the dial")
}

/// A time of day as the language writes it on `clock`:
/// "07:00", "7:00 am", Chinese "上午7:00".
#[must_use]
pub fn time_label(intl: &Intl, hour: u32, minute: u32, clock: HourFormat) -> String {
    intl.time(
        time_of_day(hour, minute),
        clock.system(),
        TimePrecision::Minute,
    )
}

/// The language's names for the two halves
/// of the day, before noon and from it.
#[must_use]
pub fn day_periods(intl: &Intl) -> (String, String) {
    let period = |hour| {
        intl.clock(
            time_of_day(hour, 0),
            TimeSystem::Hour12,
            TimePrecision::Minute,
        )
        .day_period
        .map(|period| period.text)
        .unwrap_or_default()
    };
    (period(9), period(21))
}

/// A span of whole minutes, abbreviated: "9h 30m", "45m", "2h" under a day,
/// and from a day on in days and hours, the minutes dropped: "1d 8h", "2d".
#[must_use]
pub fn duration_label(intl: &Intl, minutes: u64) -> String {
    const DAY: u64 = 24 * 60;
    if minutes >= DAY {
        let (days, hours) = (
            minutes.div_euclid(DAY),
            minutes.rem_euclid(DAY).div_euclid(60),
        );
        let days_part = intl.time_count(days, TimeUnit::Day);
        if hours == 0 {
            return days_part;
        }
        return format_message!(
            intl,
            default_message: "{days} {hours}",
            description: "A span of days and hours, both abbreviated, such as 1d 8h; the order may change",
            values: { days: days_part, hours: intl.time_count(hours, TimeUnit::Hour) },
        );
    }
    let (hours, minutes) = (minutes.div_euclid(60), minutes.rem_euclid(60));
    let hours_part = intl.time_count(hours, TimeUnit::Hour);
    let minutes_part = intl.time_count(minutes, TimeUnit::Minute);
    match (hours, minutes) {
        (0, _) => minutes_part,
        (_, 0) => hours_part,
        _ => format_message!(
            intl,
            default_message: "{hours} {minutes}",
            description: "A span of hours and minutes, both abbreviated, such as 9h 30m; the order may change",
            values: { hours: hours_part, minutes: minutes_part },
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Days, HourFormat, Weekday, day_periods, duration_label, next_ring_label, time_label,
    };
    use crate::ui::test_support::english;
    use bmc_shared_utils::typography::NARROW_NBSP;

    #[test]
    fn the_next_ring_names_its_day() {
        assert_eq!(
            next_ring_label(&english(), Weekday::Tuesday, 7, 0, HourFormat::H24),
            "Next: Tue, 07:00"
        );
    }

    #[test]
    fn the_next_ring_names_sunday() {
        assert_eq!(
            next_ring_label(&english(), Weekday::Sunday, 7, 0, HourFormat::H24),
            "Next: Sun, 07:00"
        );
    }

    #[test]
    fn a_12_hour_clock_reads_midnight_as_12_am() {
        assert_eq!(
            time_label(&english(), 0, 5, HourFormat::H12),
            format!("12:05{NARROW_NBSP}am")
        );
    }

    #[test]
    fn a_12_hour_clock_reads_noon_as_12_pm() {
        assert_eq!(
            time_label(&english(), 12, 0, HourFormat::H12),
            format!("12:00{NARROW_NBSP}pm")
        );
    }

    #[test]
    fn an_hour_off_the_dial_from_the_wire_reads_without_overflowing() {
        assert_eq!(
            time_label(&english(), u32::MAX, 0, HourFormat::H12),
            format!("3:00{NARROW_NBSP}pm")
        );
    }

    #[test]
    fn the_halves_of_the_day_take_the_languages_names() {
        let american = bmc_intl::formatter(bmc_intl::Language::EN_US);
        assert_eq!(
            (day_periods(&english()), day_periods(&american)),
            (
                ("am".to_owned(), "pm".to_owned()),
                ("AM".to_owned(), "PM".to_owned())
            )
        );
    }

    #[test]
    fn a_24_hour_clock_pads_the_hour() {
        assert_eq!(time_label(&english(), 7, 0, HourFormat::H24), "07:00");
    }

    #[test]
    fn a_span_under_an_hour_names_only_minutes() {
        assert_eq!(duration_label(&english(), 45), "45m");
    }

    #[test]
    fn a_span_of_whole_hours_names_only_hours() {
        assert_eq!(duration_label(&english(), 120), "2h");
    }

    #[test]
    fn a_longer_span_names_hours_then_minutes() {
        assert_eq!(duration_label(&english(), 570), "9h 30m");
    }

    #[test]
    fn a_day_or_more_counts_days_and_hours() {
        assert_eq!(duration_label(&english(), 32 * 60 + 15), "1d 8h");
    }

    #[test]
    fn whole_days_drop_the_hours() {
        assert_eq!(duration_label(&english(), 2 * 24 * 60 + 40), "2d");
    }

    #[test]
    fn a_week_starting_on_sunday_ends_on_saturday() {
        let week = Weekday::week_from(Weekday::Sunday);
        assert_eq!((week[0], week[6]), (Weekday::Sunday, Weekday::Saturday));
    }

    #[test]
    fn the_seven_days_are_every_day_once_each() {
        let days = Weekday::ALL.map(Weekday::day);
        let all = days.iter().fold(Days::empty(), |all, day| all | *day);
        assert_eq!((all, all.bits().count_ones()), (Days::all(), 7));
    }

    #[test]
    fn each_wire_day_is_the_same_day() {
        use bmc_system_overlay::Weekday as Wire;
        assert_eq!(Weekday::from_wire(Wire::Monday), Some(Weekday::Monday));
        assert_eq!(Weekday::from_wire(Wire::Sunday), Some(Weekday::Sunday));
    }
}
