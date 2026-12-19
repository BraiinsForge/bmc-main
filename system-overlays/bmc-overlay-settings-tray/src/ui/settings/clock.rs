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

use bmc_intl::{Intl, TimeUnit, format_message};
use bmc_system_overlay::Days;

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

/// When the next alarm rings, as "Next: Tue 07:00", the whole phrase one message
/// so a language can word the day as its grammar wants it there.
#[must_use]
pub fn next_ring_label(intl: &Intl, day: Weekday, time: &str) -> String {
    let day = match day {
        Weekday::Monday => "mon",
        Weekday::Tuesday => "tue",
        Weekday::Wednesday => "wed",
        Weekday::Thursday => "thu",
        Weekday::Friday => "fri",
        Weekday::Saturday => "sat",
        Weekday::Sunday => "sun",
    };
    format_message!(
        intl,
        default_message: "Next: {day, select, mon {Mon} tue {Tue} wed {Wed} thu {Thu} fri {Fri} sat {Sat} other {Sun}} {time}",
        description: "Settings tray, when the next alarm rings: under Alarms in Settings and on the main page's Alarms tile; day picks the weekday (other is Sunday), each branch the day's short name; time is a time of day such as 07:00 or 7:00 AM",
        values: { day: day, time: time },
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
}

/// A time of day, "07:00" on a 24-hour clock and "7:00 AM" on a 12-hour one.
#[must_use]
pub fn time_label(intl: &Intl, hour: u32, minute: u32, clock: HourFormat) -> String {
    if clock == HourFormat::H24 {
        return format!("{hour:02}:{minute:02}");
    }
    let on_dial = match hour % 12 {
        0 => 12,
        hour => hour,
    };
    let time = format!("{on_dial}:{minute:02}");
    if hour < 12 {
        format_message!(
            intl,
            default_message: "{time} AM",
            description: "A time of day before noon on a 12-hour clock; time is such as 7:00",
            values: { time: time },
        )
    } else {
        format_message!(
            intl,
            default_message: "{time} PM",
            description: "A time of day from noon on a 12-hour clock; time is such as 7:00",
            values: { time: time },
        )
    }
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
    use super::{Days, HourFormat, Weekday, duration_label, next_ring_label, time_label};
    use crate::ui::test_support::english;

    #[test]
    fn the_next_ring_names_its_day() {
        assert_eq!(
            next_ring_label(&english(), Weekday::Tuesday, "07:00"),
            "Next: Tue 07:00"
        );
    }

    #[test]
    fn the_next_ring_names_sunday_through_the_other_branch() {
        assert_eq!(
            next_ring_label(&english(), Weekday::Sunday, "07:00"),
            "Next: Sun 07:00"
        );
    }

    #[test]
    fn a_12_hour_clock_reads_midnight_as_12_am() {
        assert_eq!(time_label(&english(), 0, 5, HourFormat::H12), "12:05 AM");
    }

    #[test]
    fn a_12_hour_clock_reads_noon_as_12_pm() {
        assert_eq!(time_label(&english(), 12, 0, HourFormat::H12), "12:00 PM");
    }

    #[test]
    fn an_hour_off_the_dial_from_the_wire_reads_without_overflowing() {
        assert_eq!(
            time_label(&english(), u32::MAX, 0, HourFormat::H12),
            "3:00 PM"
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
