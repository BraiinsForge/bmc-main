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

use super::super::*;

#[test]
fn days_mask_puts_monday_in_bit_0_and_sunday_in_bit_6() {
    let schedule =
        AlarmSchedule::from_parts(7, 0, 0b100_0001).expect("BUG: a valid schedule must parse");

    assert_eq!(
        schedule.repeat,
        BTreeSet::from([WeekDay::Monday, WeekDay::Sunday])
    );
}

#[test]
fn days_mask_puts_each_day_back_on_its_own_bit() {
    // Monday, Wednesday and Saturday: no two mirror each other across the week.
    let schedule =
        AlarmSchedule::from_parts(7, 0, 0b010_0101).expect("BUG: a valid schedule must parse");

    assert_eq!(AlarmSchedule::days_mask(&schedule.repeat), 0b010_0101);
}

#[test]
fn an_empty_days_mask_rings_once() {
    let schedule = AlarmSchedule::from_parts(7, 0, 0).expect("BUG: a valid schedule must parse");

    assert!(schedule.repeat.is_empty());
}

#[test]
fn the_last_minute_of_the_day_is_a_time() {
    let schedule = AlarmSchedule::from_parts(23, 59, 0).expect("BUG: a valid schedule must parse");

    assert_eq!(
        schedule.time,
        NaiveTime::from_hms_opt(23, 59, 0).expect("BUG: valid test time")
    );
}

#[test]
fn hour_24_is_refused() {
    assert_eq!(
        AlarmSchedule::from_parts(24, 0, 0),
        Err(InvalidSchedule::Time {
            hour: 24,
            minute: 0
        })
    );
}

#[test]
fn minute_60_is_refused() {
    assert_eq!(
        AlarmSchedule::from_parts(7, 60, 0),
        Err(InvalidSchedule::Time {
            hour: 7,
            minute: 60
        })
    );
}

#[test]
fn a_bit_past_sunday_is_refused() {
    assert_eq!(
        AlarmSchedule::from_parts(7, 0, 0b1000_0001),
        Err(InvalidSchedule::Days(0b1000_0001))
    );
}

#[test]
fn test_weekday_to_num_string() {
    let cases = [
        (WeekDay::Monday, "1".to_owned()),
        (WeekDay::Tuesday, "2".to_owned()),
        (WeekDay::Wednesday, "3".to_owned()),
        (WeekDay::Thursday, "4".to_owned()),
        (WeekDay::Friday, "5".to_owned()),
        (WeekDay::Saturday, "6".to_owned()),
        (WeekDay::Sunday, "7".to_owned()),
    ];

    for (weekday, expected) in cases {
        let num_string = weekday.as_number_string();
        assert_eq!(num_string, expected);
    }
}

#[test]
fn test_weekday_to_string() {
    let cases = [
        (WeekDay::Monday, "Monday".to_owned()),
        (WeekDay::Tuesday, "Tuesday".to_owned()),
        (WeekDay::Wednesday, "Wednesday".to_owned()),
        (WeekDay::Thursday, "Thursday".to_owned()),
        (WeekDay::Friday, "Friday".to_owned()),
        (WeekDay::Saturday, "Saturday".to_owned()),
        (WeekDay::Sunday, "Sunday".to_owned()),
    ];

    for (weekday, expected) in cases {
        let value = weekday.to_string();
        assert_eq!(value, expected);
    }
}

#[test]
fn test_parse_simple_alarm_data_to_cron() -> anyhow::Result<()> {
    let time = NaiveTime::parse_from_str("10:30", "%H:%M")?;
    let alarm_data = AlarmData::new(false, String::new(), time, BTreeSet::new(), None, None);

    let cron = alarm_data
        .cron()
        .expect("BUG: failed to create cron from alarm data");

    let cron_string = cron.to_string();

    assert_eq!(String::from("0 30 10 * * *"), cron_string);

    Ok(())
}

#[test]
fn test_weekdays_to_num_string() {
    let cases: Vec<(BTreeSet<WeekDay>, &str)> = vec![
        (
            [WeekDay::Monday, WeekDay::Tuesday, WeekDay::Wednesday].into(),
            "1,2,3",
        ),
        (
            [WeekDay::Thursday, WeekDay::Monday, WeekDay::Sunday].into(),
            "1,4,7",
        ),
        ([].into(), ""),
    ];

    for (weekdays, expected) in cases {
        let num_string = AlarmData::weekdays_to_number_string(&weekdays);

        assert_eq!(&num_string, expected);
    }
}

#[test]
fn test_parse_alarm_data_with_repeat_to_cron() -> anyhow::Result<()> {
    let time = NaiveTime::parse_from_str("14:58", "%H:%M")?;
    let repeat = [WeekDay::Monday, WeekDay::Tuesday, WeekDay::Wednesday].into();
    let alarm_data = AlarmData::new(false, String::new(), time, repeat, None, None);

    let cron = alarm_data
        .cron()
        .expect("BUG: failed to create cron from alarm data");

    let cron_string = cron.to_string();

    assert_eq!(String::from("0 58 14 * * 1,2,3"), cron_string);

    Ok(())
}

#[test]
fn test_parse_alarm_data_with_all_days_to_cron() -> anyhow::Result<()> {
    let time = NaiveTime::parse_from_str("14:58", "%H:%M")?;
    let repeat = [
        WeekDay::Monday,
        WeekDay::Tuesday,
        WeekDay::Wednesday,
        WeekDay::Thursday,
        WeekDay::Friday,
        WeekDay::Saturday,
        WeekDay::Sunday,
    ]
    .into();

    let alarm_data = AlarmData::new(false, String::new(), time, repeat, None, None);

    let cron = alarm_data
        .cron()
        .expect("BUG: failed to create cron from alarm data");

    let cron_string = cron.to_string();

    assert_eq!(String::from("0 58 14 * * 1,2,3,4,5,6,7"), cron_string);

    Ok(())
}
