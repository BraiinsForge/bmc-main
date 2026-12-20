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
        (9, SystemFieldKind::Language),
        (10, SystemFieldKind::InstallableWidgets),
        (11, SystemFieldKind::WidgetInstall),
    ];
    for (tag, variant) in expected {
        assert_eq!(
            SystemFieldKind::try_from(tag)
                .expect("BUG: tag in test table must round-trip to its variant"),
            variant
        );
        assert_eq!(variant as u8, tag);
    }
    assert_eq!(SystemFieldKind::try_from(12), Err(12));
    assert_eq!(SystemFieldKind::try_from(255), Err(255));
}

#[cfg(feature = "host")]
#[test]
fn a_domain_date_layout_becomes_the_wire_layout_of_its_name() {
    use bmc_shared_time::time::DateFormat as Domain;
    for domain in [
        Domain::DdMmYyyyDot,
        Domain::DdMmYyyySlash,
        Domain::DMYyyySlash,
        Domain::MDYyyySlash,
        Domain::DdMmYyyyDash,
        Domain::YyyyMDSlash,
        Domain::YyyyMmDdDot,
        Domain::YyyyMmDdDash,
    ] {
        assert_eq!(
            format!("{:?}", DateFormat::from(domain)),
            format!("{domain:?}")
        );
    }
}

#[cfg(feature = "host")]
#[test]
fn a_domain_number_format_becomes_the_wire_format_of_its_name() {
    use bmc_shared_utils::number_format::NumberFormat as Domain;
    for domain in [
        Domain::SpaceGroupCommaDecimal,
        Domain::CommaGroupDotDecimal,
        Domain::DotGroupCommaDecimal,
        Domain::SpaceGroupDotDecimal,
    ] {
        assert_eq!(
            format!("{:?}", NumberFormat::from(domain)),
            format!("{domain:?}")
        );
    }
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
    assert_eq!(s.date_layout(), None);
    assert_eq!(s.number_style(), None);
    assert_eq!(s.first_day_of_week(), None);
    assert_eq!(s.temperature_unit(), None);
    assert_eq!(s.unit_system(), None);
    assert_eq!(s.next_alarm(), None);
    assert_eq!(s.night_mode(), None);
    assert_eq!(s.language(), None);
}

#[test]
fn follow_reads_apart_from_every_fixed_layout_and_format() {
    let follows = SnapshotBuilder::new()
        .date_layout(DateLayout::FollowLanguage)
        .number_style(NumberStyle::FollowLanguage)
        .build();
    assert_eq!(follows.date_layout(), Some(DateLayout::FollowLanguage));
    assert_eq!(follows.number_style(), Some(NumberStyle::FollowLanguage));

    for tag in 0..=7 {
        let fixed = DateFormat::try_from(tag).expect("BUG: 0 to 7 are the fixed layouts");
        assert_ne!(
            DateLayout::Fixed(fixed).tag(),
            DateLayout::FollowLanguage.tag()
        );
    }
    for tag in 0..=3 {
        let fixed = NumberFormat::try_from(tag).expect("BUG: 0 to 3 are the fixed formats");
        assert_ne!(
            NumberStyle::Fixed(fixed).tag(),
            NumberStyle::FollowLanguage.tag()
        );
    }
}

#[test]
#[expect(deprecated, reason = "the fixed-only accessors are what this pins")]
fn the_fixed_only_accessors_read_follow_as_no_fixed_value() {
    let follows = SnapshotBuilder::new()
        .date_layout(DateLayout::FollowLanguage)
        .number_style(NumberStyle::FollowLanguage)
        .build();
    assert_eq!(
        (follows.date_format(), follows.number_format()),
        (None, None)
    );

    let fixed = SnapshotBuilder::new()
        .date_format(DateFormat::MDYyyySlash)
        .number_format(NumberFormat::DotGroupCommaDecimal)
        .build();
    assert_eq!(
        (fixed.date_format(), fixed.number_format()),
        (
            Some(DateFormat::MDYyyySlash),
            Some(NumberFormat::DotGroupCommaDecimal)
        )
    );
}

#[test]
fn each_field_decodes_its_own_entry() {
    struct Fields {
        timezone: &'static str,
        time: TimeFormat,
        date: DateLayout,
        number: NumberStyle,
        weekday: Weekday,
        temperature: TemperatureUnit,
        units: UnitSystem,
        alarm: (i64, &'static str),
        night: bool,
        language: &'static str,
    }

    // Every field changes from one snapshot to the next,
    // so a reader that ignores its entry fails.
    let snapshots = [
        Fields {
            timezone: "Europe/Bratislava",
            time: TimeFormat::Hour12,
            date: DateLayout::FollowLanguage,
            number: NumberStyle::Fixed(NumberFormat::SpaceGroupDotDecimal),
            weekday: Weekday::Sunday,
            temperature: TemperatureUnit::Celsius,
            units: UnitSystem::Imperial,
            alarm: (1_700_000_000_000, "Wake up"),
            night: false,
            language: "zh",
        },
        Fields {
            timezone: "America/New_York",
            time: TimeFormat::Hour24,
            date: DateLayout::Fixed(DateFormat::DdMmYyyyDash),
            number: NumberStyle::FollowLanguage,
            weekday: Weekday::Friday,
            temperature: TemperatureUnit::Fahrenheit,
            units: UnitSystem::Metric,
            alarm: (1_800_000_000_000, "Stand-up"),
            night: true,
            language: "en-US",
        },
    ];
    for fields in snapshots {
        let s = SnapshotBuilder::new()
            .timezone(fields.timezone)
            .time_format(fields.time)
            .date_layout(fields.date)
            .number_style(fields.number)
            .first_day_of_week(fields.weekday)
            .temperature_unit(fields.temperature)
            .unit_system(fields.units)
            .next_alarm_some(fields.alarm.0, fields.alarm.1)
            .night_mode(fields.night)
            .language(fields.language)
            .build();
        assert_eq!(s.timezone(), Some(fields.timezone));
        assert_eq!(s.time_format(), Some(fields.time));
        assert_eq!(s.date_layout(), Some(fields.date));
        assert_eq!(s.number_style(), Some(fields.number));
        assert_eq!(s.first_day_of_week(), Some(fields.weekday));
        assert_eq!(s.temperature_unit(), Some(fields.temperature));
        assert_eq!(s.unit_system(), Some(fields.units));
        let next = s
            .next_alarm()
            .expect("BUG: every snapshot here encodes an alarm");
        assert_eq!((next.fire_at_utc_ms, next.name), fields.alarm);
        assert_eq!(s.night_mode(), Some(fields.night));
        assert_eq!(s.language(), Some(fields.language));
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

#[test]
fn install_fields_read_back_after_the_older_fields() {
    let s = SnapshotBuilder::new()
        .language("en-GB")
        .installable_widgets(r#"[{"package":"weather"}]"#)
        .widget_install(7, WidgetInstallStatus::NeedsFirmware)
        .build();
    assert_eq!(s.installable_widgets(), Some(r#"[{"package":"weather"}]"#));
    assert_eq!(
        s.widget_install(),
        Some(WidgetInstallView {
            request_id: 7,
            status: WidgetInstallStatus::NeedsFirmware,
        })
    );
}

#[test]
fn every_install_status_reads_back_from_its_tag() {
    use WidgetInstallStatus as S;
    for status in [
        S::Accepted,
        S::Succeeded,
        S::Failed,
        S::NeedsFirmware,
        S::Busy,
        S::Unavailable,
        S::Declined,
        S::Blocked,
    ] {
        assert_eq!(S::try_from(status as u8), Ok(status));
    }
}

#[test]
fn blocked_round_trips_through_the_wire() {
    assert_eq!(
        WidgetInstallStatus::try_from(7),
        Ok(WidgetInstallStatus::Blocked)
    );
    assert_eq!(WidgetInstallStatus::try_from(8), Err(8));
}

#[test]
fn an_unknown_install_status_reads_as_absent() {
    let mut bytes = SnapshotBuilder::new()
        .widget_install(7, WidgetInstallStatus::Busy)
        .build_bytes();
    *bytes
        .last_mut()
        .expect("BUG: the entry ends in its status byte") = 200;
    assert_eq!(Snapshot::from_bytes(bytes).widget_install(), None);
}
