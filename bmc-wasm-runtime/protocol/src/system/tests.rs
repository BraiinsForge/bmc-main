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

#[test]
fn system_field_kind_round_trips_every_tag() {
    let expected = [
        (0, SystemFieldKind::Timezone),
        (1, SystemFieldKind::TimeFormat),
        (2, SystemFieldKind::DateFormat),
        (3, SystemFieldKind::NumberFormat),
        (4, SystemFieldKind::FirstDayOfWeek),
        (5, SystemFieldKind::TemperatureUnit),
        (6, SystemFieldKind::UnitSystem),
        (7, SystemFieldKind::NextAlarm),
        (8, SystemFieldKind::NightMode),
    ];
    for (tag, variant) in expected {
        assert_eq!(
            SystemFieldKind::try_from(tag)
                .expect("BUG: tag in test table must round-trip to its variant"),
            variant
        );
        assert_eq!(variant as u8, tag);
    }
    assert_eq!(SystemFieldKind::try_from(9), Err(9));
    assert_eq!(SystemFieldKind::try_from(255), Err(255));
}

#[test]
fn time_format_round_trips_every_tag() {
    for (tag, variant) in [(0, TimeFormat::Hour12), (1, TimeFormat::Hour24)] {
        assert_eq!(
            TimeFormat::try_from(tag)
                .expect("BUG: tag in test table must round-trip to its variant"),
            variant
        );
        assert_eq!(variant as u8, tag);
    }
    assert_eq!(TimeFormat::try_from(2), Err(2));
}

#[test]
fn date_format_round_trips_every_tag() {
    let expected = [
        (0, DateFormat::DdMmYyyyDot),
        (1, DateFormat::DdMmYyyySlash),
        (2, DateFormat::DMYyyySlash),
        (3, DateFormat::MDYyyySlash),
        (4, DateFormat::DdMmYyyyDash),
        (5, DateFormat::YyyyMDSlash),
        (6, DateFormat::YyyyMmDdDot),
        (7, DateFormat::YyyyMmDdDash),
    ];
    for (tag, variant) in expected {
        assert_eq!(
            DateFormat::try_from(tag)
                .expect("BUG: tag in test table must round-trip to its variant"),
            variant
        );
        assert_eq!(variant as u8, tag);
    }
    assert_eq!(DateFormat::try_from(8), Err(8));
}

#[test]
fn number_format_round_trips_every_tag() {
    let expected = [
        (0, NumberFormat::SpaceGroupCommaDecimal),
        (1, NumberFormat::CommaGroupDotDecimal),
        (2, NumberFormat::DotGroupCommaDecimal),
        (3, NumberFormat::SpaceGroupDotDecimal),
    ];
    for (tag, variant) in expected {
        assert_eq!(
            NumberFormat::try_from(tag)
                .expect("BUG: tag in test table must round-trip to its variant"),
            variant
        );
        assert_eq!(variant as u8, tag);
    }
    assert_eq!(NumberFormat::try_from(4), Err(4));
}

#[test]
fn weekday_round_trips_every_tag() {
    let expected = [
        (1, Weekday::Monday),
        (2, Weekday::Tuesday),
        (3, Weekday::Wednesday),
        (4, Weekday::Thursday),
        (5, Weekday::Friday),
        (6, Weekday::Saturday),
        (7, Weekday::Sunday),
    ];
    for (tag, variant) in expected {
        assert_eq!(
            Weekday::try_from(tag).expect("BUG: tag in test table must round-trip to its variant"),
            variant
        );
        assert_eq!(variant as u8, tag);
    }
    assert_eq!(Weekday::try_from(0), Err(0));
    assert_eq!(Weekday::try_from(8), Err(8));
}

#[test]
fn temperature_unit_round_trips_every_tag() {
    for (tag, variant) in [
        (0, TemperatureUnit::Celsius),
        (1, TemperatureUnit::Fahrenheit),
    ] {
        assert_eq!(
            TemperatureUnit::try_from(tag)
                .expect("BUG: tag in test table must round-trip to its variant"),
            variant
        );
        assert_eq!(variant as u8, tag);
    }
    assert_eq!(TemperatureUnit::try_from(2), Err(2));
}

#[test]
fn unit_system_round_trips_every_tag() {
    for (tag, variant) in [(0, UnitSystem::Metric), (1, UnitSystem::Imperial)] {
        assert_eq!(
            UnitSystem::try_from(tag)
                .expect("BUG: tag in test table must round-trip to its variant"),
            variant
        );
        assert_eq!(variant as u8, tag);
    }
    assert_eq!(UnitSystem::try_from(2), Err(2));
}

#[test]
fn default_snapshot_yields_none_on_every_field() {
    let s = Snapshot::default();
    assert_eq!(s.timezone(), None);
    assert_eq!(s.time_format(), None);
    assert_eq!(s.date_format(), None);
    assert_eq!(s.number_format(), None);
    assert_eq!(s.first_day_of_week(), None);
    assert_eq!(s.temperature_unit(), None);
    assert_eq!(s.unit_system(), None);
    assert_eq!(s.next_alarm(), None);
    assert_eq!(s.night_mode(), None);
}

#[test]
fn each_field_decodes_its_own_entry() {
    struct Fields {
        timezone: &'static str,
        time: TimeFormat,
        date: DateFormat,
        number: NumberFormat,
        weekday: Weekday,
        temperature: TemperatureUnit,
        units: UnitSystem,
        alarm: (i64, &'static str),
        night: bool,
    }

    // The two-valued fields take the patterns 001, 010, 100 and 011 across the three,
    // apart from each other and from the nonzero bytes `night_mode` would misread as true.
    // The other fields change too, so a reader that ignores its entry fails.
    let snapshots = [
        Fields {
            timezone: "Europe/Bratislava",
            time: TimeFormat::Hour12,
            date: DateFormat::YyyyMmDdDot,
            number: NumberFormat::SpaceGroupDotDecimal,
            weekday: Weekday::Sunday,
            temperature: TemperatureUnit::Celsius,
            units: UnitSystem::Imperial,
            alarm: (1_700_000_000_000, "Wake up"),
            night: false,
        },
        Fields {
            timezone: "America/New_York",
            time: TimeFormat::Hour12,
            date: DateFormat::DdMmYyyyDash,
            number: NumberFormat::DotGroupCommaDecimal,
            weekday: Weekday::Friday,
            temperature: TemperatureUnit::Fahrenheit,
            units: UnitSystem::Metric,
            alarm: (1_800_000_000_000, "Stand-up"),
            night: true,
        },
        Fields {
            timezone: "Asia/Tokyo",
            time: TimeFormat::Hour24,
            date: DateFormat::YyyyMDSlash,
            number: NumberFormat::SpaceGroupDotDecimal,
            weekday: Weekday::Saturday,
            temperature: TemperatureUnit::Celsius,
            units: UnitSystem::Metric,
            alarm: (1_900_000_000_000, "Lunch"),
            night: true,
        },
    ];
    for fields in snapshots {
        let s = SnapshotBuilder::new()
            .timezone(fields.timezone)
            .time_format(fields.time)
            .date_format(fields.date)
            .number_format(fields.number)
            .first_day_of_week(fields.weekday)
            .temperature_unit(fields.temperature)
            .unit_system(fields.units)
            .next_alarm_some(fields.alarm.0, fields.alarm.1)
            .night_mode(fields.night)
            .build();
        assert_eq!(s.timezone(), Some(fields.timezone));
        assert_eq!(s.time_format(), Some(fields.time));
        assert_eq!(s.date_format(), Some(fields.date));
        assert_eq!(s.number_format(), Some(fields.number));
        assert_eq!(s.first_day_of_week(), Some(fields.weekday));
        assert_eq!(s.temperature_unit(), Some(fields.temperature));
        assert_eq!(s.unit_system(), Some(fields.units));
        let next = s
            .next_alarm()
            .expect("BUG: every snapshot here encodes an alarm");
        assert_eq!((next.fire_at_utc_ms, next.name), fields.alarm);
        assert_eq!(s.night_mode(), Some(fields.night));
    }
}

#[test]
fn night_mode_inactive_decodes_false() {
    let s = SnapshotBuilder::new().night_mode(false).build();
    assert_eq!(s.night_mode(), Some(false));
}

#[test]
fn night_mode_missing_entry_returns_none() {
    // No NightMode entry — accessor must yield None.
    let s = SnapshotBuilder::new()
        .timezone("UTC")
        .next_alarm_none()
        .build();
    assert_eq!(s.night_mode(), None);
}

#[test]
fn next_alarm_none_returns_none() {
    let s = SnapshotBuilder::new().next_alarm_none().build();
    assert_eq!(s.next_alarm(), None);
}

#[test]
fn next_alarm_rejects_invalid_present_byte() {
    // Wire spec: 0 = None, 1 = Some. A non-{0,1} present byte
    // must yield None rather than fabricate an alarm out of garbage.
    // Guards against a one-bit flip in the byte stream materialising
    // a phantom alarm.
    for present in [2_u8, 7, 42, 255] {
        let mut bytes = SnapshotBuilder::new()
            .next_alarm_some(1_700_000_000_000, "garbage")
            .build_bytes();
        // Locate and overwrite the present byte (the byte after
        // SystemFieldKind::NextAlarm in the stream).
        let tag = SystemFieldKind::NextAlarm as u8;
        let tag_idx = bytes
            .iter()
            .position(|&b| b == tag)
            .expect("BUG: builder emitted NextAlarm tag");
        bytes[tag_idx + 1] = present;
        let s = Snapshot::from_bytes(bytes);
        assert_eq!(
            s.next_alarm(),
            None,
            "present byte {present} must reject as None"
        );
    }
}

#[test]
fn truncated_buffer_yields_none_past_the_cut() {
    let mut bytes = SnapshotBuilder::new()
        .timezone("Europe/Bratislava")
        .time_format(TimeFormat::Hour12)
        .build_bytes();
    bytes.truncate(bytes.len() - 1);
    let s = Snapshot::from_bytes(bytes);
    // Timezone fits before the truncation.
    // time_format can't be reached after the truncation
    // removes its payload byte, so the accessor yields None.
    assert_eq!(s.timezone(), Some("Europe/Bratislava"));
    assert_eq!(s.time_format(), None);
}
