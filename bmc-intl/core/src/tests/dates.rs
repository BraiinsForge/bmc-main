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

use std::sync::Arc;

use bmc_shared_time::time::{DateFormat, TimeSystem};
use bmc_shared_utils::typography::{ENDASH, NARROW_NBSP, THIN_SPACE};
use chrono::{NaiveDate, NaiveTime};
use icu_provider_blob::BlobDataProvider;

use super::profile;
use crate::data::Data;
use crate::date::{self, DateTimeFormats};
use crate::{
    Clock, DateShape, DayPeriod, Intl, Language, NameWidth, NamesOrder, Side, TimePart, TimePiece,
    TimePrecision, Translations,
};

fn day(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).expect("BUG: a calendar date")
}

fn at(hour: u32, minute: u32, second: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(hour, minute, second).expect("BUG: a time of day")
}

/// Over the BMC application's own packs,
/// so Chinese formats with the blob a device carries.
fn formatter(language: Language) -> Intl {
    let (translations, report) = Translations::load(&[profile()]);
    assert!(report.is_clean(), "{report}");
    translations.formatter(language)
}

/// Every shape, in the order of the expectations below.
const SHAPES: [DateShape; <DateShape as strum::EnumCount>::COUNT] = [
    DateShape::Numeric,
    DateShape::NumericDayMonth,
    DateShape::DayMonth,
    DateShape::DayMonthYear,
    DateShape::WeekdayDayMonth,
    DateShape::WeekdayDayMonthYear,
    DateShape::MonthYear,
    DateShape::Weekday,
    DateShape::Month,
    DateShape::Year,
];

/// Christmas Eve 2025, a Wednesday, as `language` writes each shape: abbreviated, then in full.
fn spelled(language: Language) -> Vec<(DateShape, [String; 2])> {
    let intl = formatter(language);
    SHAPES
        .into_iter()
        .map(|shape| {
            let width = |width| {
                intl.date(day(2025, 12, 24), shape, width)
                    .expect("BUG: 2025 is within the years ICU4X's calendar holds")
            };
            (
                shape,
                [width(NameWidth::Abbreviated), width(NameWidth::Full)],
            )
        })
        .collect()
}

fn expected(rows: &[[&str; 2]; 10]) -> Vec<(DateShape, [String; 2])> {
    SHAPES
        .into_iter()
        .zip(rows)
        .map(|(shape, row)| (shape, row.map(str::to_owned)))
        .collect()
}

#[test]
fn british_english_writes_the_day_before_the_month() {
    assert_eq!(
        spelled(Language::EN_GB),
        expected(&[
            ["24/12/2025", "24/12/2025"],
            ["24/12", "24/12"],
            ["24 Dec", "24 December"],
            ["24 Dec 2025", "24 December 2025"],
            ["Wed 24 Dec", "Wednesday 24 December"],
            ["Wed, 24 Dec 2025", "Wednesday, 24 December 2025"],
            ["Dec 2025", "December 2025"],
            ["Wed", "Wednesday"],
            ["Dec", "December"],
            ["2025", "2025"],
        ])
    );
}

#[test]
fn american_english_writes_the_month_before_the_day() {
    assert_eq!(
        spelled(Language::EN_US),
        expected(&[
            ["12/24/2025", "12/24/2025"],
            ["12/24", "12/24"],
            ["Dec 24", "December 24"],
            ["Dec 24, 2025", "December 24, 2025"],
            ["Wed, Dec 24", "Wednesday, December 24"],
            ["Wed, Dec 24, 2025", "Wednesday, December 24, 2025"],
            ["Dec 2025", "December 2025"],
            ["Wed", "Wednesday"],
            ["Dec", "December"],
            ["2025", "2025"],
        ])
    );
}

#[test]
fn chinese_writes_the_year_first_and_its_own_names() {
    assert_eq!(
        spelled(Language::ZH),
        expected(&[
            ["2025/12/24", "2025/12/24"],
            ["12/24", "12/24"],
            ["12月24日", "12月24日"],
            ["2025年12月24日", "2025年12月24日"],
            ["12月24日周三", "12月24日星期三"],
            ["2025年12月24日周三", "2025年12月24日星期三"],
            ["2025年12月", "2025年12月"],
            ["周三", "星期三"],
            ["12月", "十二月"],
            ["2025年", "2025年"],
        ])
    );
}

#[test]
fn the_two_englishes_keep_their_own_order_though_they_share_englishs_formatting() {
    let (translations, _) = Translations::load(&[]);
    let numeric = |language| {
        translations.formatter(language).date(
            day(2025, 12, 24),
            DateShape::Numeric,
            NameWidth::Abbreviated,
        )
    };
    assert_eq!(
        [numeric(Language::EN_GB), numeric(Language::EN_US)],
        [Some("24/12/2025".to_owned()), Some("12/24/2025".to_owned())]
    );
}

#[test]
fn a_language_without_a_pack_writes_its_dates_as_its_english_copy_does() -> super::R {
    assert_eq!(
        formatter(Language::parse("cs")?).date(
            day(2025, 12, 24),
            DateShape::WeekdayDayMonth,
            NameWidth::Full
        ),
        Some("Wednesday, December 24".to_owned()),
        "English, not Czech's `středa 24. prosince`"
    );
    Ok(())
}

#[test]
fn a_date_past_the_years_icu4xs_calendar_holds_is_none() {
    let intl = formatter(Language::EN_GB);
    assert_eq!(
        intl.date(day(10_000, 1, 1), DateShape::Year, NameWidth::Full),
        None
    );
    assert_eq!(
        intl.date_range(
            day(2025, 12, 24),
            day(10_000, 1, 1),
            DateShape::DayMonth,
            NameWidth::Abbreviated
        ),
        None
    );
}

#[test]
fn a_day_month_range_names_what_its_days_share_once() {
    let dash = format!("{THIN_SPACE}{ENDASH}{THIN_SPACE}");
    for (language, within_month, across_months) in [
        (
            Language::EN_GB,
            format!("24{dash}26 Dec"),
            format!("30 Jan{dash}2 Feb"),
        ),
        (
            Language::EN_US,
            format!("Dec 24{dash}26"),
            format!("Jan 30{dash}Feb 2"),
        ),
        (
            Language::ZH,
            "12月24日至26日".to_owned(),
            "1月30日至2月2日".to_owned(),
        ),
    ] {
        assert_eq!(
            [
                day_month_range(language, day(2025, 12, 24), day(2025, 12, 26)),
                day_month_range(language, day(2025, 1, 30), day(2025, 2, 2)),
            ],
            [Some(within_month), Some(across_months)],
            "{language}"
        );
    }
}

#[test]
fn a_day_month_range_across_a_year_writes_both_dates_whole() {
    let dash = format!("{THIN_SPACE}{ENDASH}{THIN_SPACE}");
    for (language, into_january, a_year_apart) in [
        (
            Language::EN_GB,
            format!("24 Dec{dash}2 Jan"),
            format!("24 Dec{dash}24 Dec"),
        ),
        (
            Language::EN_US,
            format!("Dec 24{dash}Jan 2"),
            format!("Dec 24{dash}Dec 24"),
        ),
        (
            Language::ZH,
            format!("12月24日 {ENDASH} 1月2日"),
            format!("12月24日 {ENDASH} 12月24日"),
        ),
    ] {
        assert_eq!(
            [
                day_month_range(language, day(2025, 12, 24), day(2026, 1, 2)),
                day_month_range(language, day(2025, 12, 24), day(2026, 12, 24)),
            ],
            [Some(into_january), Some(a_year_apart)],
            "{language}"
        );
    }
}

fn day_month_range(language: Language, start: NaiveDate, end: NaiveDate) -> Option<String> {
    formatter(language).date_range(start, end, DateShape::DayMonth, NameWidth::Abbreviated)
}

#[test]
fn a_range_the_device_does_not_write_yet_is_none_never_a_placeholder() {
    let intl = formatter(Language::ZH);
    assert_eq!(
        intl.date_range(
            day(2025, 12, 24),
            day(2025, 12, 26),
            DateShape::DayMonthYear,
            NameWidth::Abbreviated
        ),
        None,
        "ICU4X 2.4 writes this one with `M12` for the month, or panics in a debug build"
    );
}

#[test]
fn a_range_icu4x_would_write_with_a_placeholder_writes_both_dates_whole() {
    let root = super::Root::new();
    root.cldr("es-AR", &super::fixture_blob("es-AR"));
    let (translations, report) = Translations::load(&[root.path()]);
    assert!(report.is_clean(), "{report}");
    let argentine = translations.formatter(Language::parse("es-AR").expect("BUG: a language tag"));
    let range =
        |start, end| argentine.date_range(start, end, DateShape::DayMonth, NameWidth::Abbreviated);

    assert_eq!(
        range(day(2025, 8, 24), day(2025, 8, 26)).as_deref(),
        Some("24 ago a el 26 ago"),
        "CLDR's pattern within a month, `dd – dd 'de' MM`, has the month in digits"
    );
    assert_eq!(
        range(day(2025, 8, 30), day(2025, 9, 2)).as_deref(),
        Some("30 de ago al 2 de sep"),
        "its pattern across a month names both, as the single date does"
    );
}

fn parts(pieces: &[(TimePart, &str)]) -> Vec<TimePiece> {
    pieces
        .iter()
        .map(|(part, text)| TimePiece {
            part: *part,
            text: (*text).to_owned(),
        })
        .collect()
}

#[test]
fn a_twelve_hour_time_places_its_day_period_as_the_language_does() {
    use TimePart::{DayPeriod, Gap, Hour, Minute, Separator};
    for (language, pieces) in [
        (
            Language::EN_GB,
            parts(&[
                (Hour, "9"),
                (Separator, ":"),
                (Minute, "41"),
                (Gap, NARROW_NBSP),
                (DayPeriod, "pm"),
            ]),
        ),
        (
            Language::EN_US,
            parts(&[
                (Hour, "9"),
                (Separator, ":"),
                (Minute, "41"),
                (Gap, NARROW_NBSP),
                (DayPeriod, "PM"),
            ]),
        ),
        (
            Language::ZH,
            parts(&[
                (DayPeriod, "下午"),
                (Hour, "9"),
                (Separator, ":"),
                (Minute, "41"),
            ]),
        ),
    ] {
        assert_eq!(
            formatter(language).time_parts(
                at(21, 41, 30),
                TimeSystem::Hour12,
                TimePrecision::Minute
            ),
            pieces,
            "{language}"
        );
    }
}

#[test]
fn a_twenty_four_hour_time_pads_its_hour_and_has_no_day_period() {
    use TimePart::{Hour, Minute, Separator};
    for language in [Language::EN_GB, Language::EN_US, Language::ZH] {
        assert_eq!(
            formatter(language).time_parts(at(9, 5, 30), TimeSystem::Hour24, TimePrecision::Minute),
            parts(&[(Hour, "09"), (Separator, ":"), (Minute, "05")]),
            "{language}"
        );
    }
}

#[test]
fn a_time_to_the_second_separates_its_seconds_as_its_minutes() {
    use TimePart::{DayPeriod, Gap, Hour, Minute, Second, Separator};
    for (language, system, pieces) in [
        (
            Language::EN_US,
            TimeSystem::Hour12,
            parts(&[
                (Hour, "9"),
                (Separator, ":"),
                (Minute, "41"),
                (Separator, ":"),
                (Second, "30"),
                (Gap, NARROW_NBSP),
                (DayPeriod, "PM"),
            ]),
        ),
        (
            Language::ZH,
            TimeSystem::Hour12,
            parts(&[
                (DayPeriod, "下午"),
                (Hour, "9"),
                (Separator, ":"),
                (Minute, "41"),
                (Separator, ":"),
                (Second, "30"),
            ]),
        ),
        (
            Language::EN_GB,
            TimeSystem::Hour24,
            parts(&[
                (Hour, "21"),
                (Separator, ":"),
                (Minute, "41"),
                (Separator, ":"),
                (Second, "30"),
            ]),
        ),
    ] {
        assert_eq!(
            formatter(language).time_parts(at(21, 41, 30), system, TimePrecision::Second),
            pieces,
            "{language} {system:?}"
        );
    }
}

#[test]
fn a_time_to_the_hour_writes_no_minutes() {
    use TimePart::{DayPeriod, Gap, Hour};
    for (language, system, pieces) in [
        (
            Language::EN_US,
            TimeSystem::Hour12,
            parts(&[(Hour, "9"), (Gap, NARROW_NBSP), (DayPeriod, "PM")]),
        ),
        (
            Language::ZH,
            TimeSystem::Hour12,
            parts(&[(DayPeriod, "下午"), (Hour, "9"), (Gap, "时")]),
        ),
        (Language::EN_GB, TimeSystem::Hour24, parts(&[(Hour, "21")])),
    ] {
        assert_eq!(
            formatter(language).time_parts(at(21, 41, 30), system, TimePrecision::Hour),
            pieces,
            "{language} {system:?}"
        );
    }
}

#[test]
fn one_formatter_keeps_each_clock_and_precision_apart() {
    let english = formatter(Language::EN_US);
    let evening = at(21, 41, 30);
    for (system, precision, expected) in [
        (
            TimeSystem::Hour12,
            TimePrecision::Hour,
            format!("9{NARROW_NBSP}PM"),
        ),
        (
            TimeSystem::Hour12,
            TimePrecision::Minute,
            format!("9:41{NARROW_NBSP}PM"),
        ),
        (
            TimeSystem::Hour12,
            TimePrecision::Second,
            format!("9:41:30{NARROW_NBSP}PM"),
        ),
        (TimeSystem::Hour24, TimePrecision::Hour, "21".to_owned()),
        (
            TimeSystem::Hour24,
            TimePrecision::Minute,
            "21:41".to_owned(),
        ),
        (
            TimeSystem::Hour24,
            TimePrecision::Second,
            "21:41:30".to_owned(),
        ),
    ] {
        assert_eq!(
            english.time(evening, system, precision),
            expected,
            "{system:?} {precision:?}"
        );
    }
}

#[test]
fn a_time_reads_as_its_parts_do() {
    assert_eq!(
        formatter(Language::ZH).time(at(21, 41, 30), TimeSystem::Hour12, TimePrecision::Minute),
        "下午9:41"
    );
}

#[test]
fn only_chinese_leads_with_the_day_period() {
    for (language, side) in [
        (Language::EN_GB, Side::After),
        (Language::EN_US, Side::After),
        (Language::ZH, Side::Before),
    ] {
        assert_eq!(formatter(language).day_period_side(), side, "{language:?}");
    }
}

#[test]
fn a_time_gives_its_day_period_apart_on_whichever_side_the_language_writes_it() {
    let evening = at(21, 41, 0);
    for (language, system, digits, day_period) in [
        (
            Language::EN_GB,
            TimeSystem::Hour12,
            "9:41",
            Some(("pm", Side::After)),
        ),
        (
            Language::EN_US,
            TimeSystem::Hour12,
            "9:41",
            Some(("PM", Side::After)),
        ),
        (
            Language::ZH,
            TimeSystem::Hour12,
            "9:41",
            Some(("下午", Side::Before)),
        ),
        (Language::EN_US, TimeSystem::Hour24, "21:41", None),
    ] {
        let clock = formatter(language).clock(evening, system, TimePrecision::Minute);
        assert_eq!(
            clock,
            Clock {
                digits: digits.to_owned(),
                day_period: day_period.map(|(text, side)| DayPeriod {
                    text: text.to_owned(),
                    side,
                }),
            },
            "{language:?} {system:?}"
        );
    }
}

#[test]
fn a_date_joins_a_time_by_the_glue_its_length_takes() {
    let lengths = [
        (DateShape::Numeric, NameWidth::Full),
        (DateShape::DayMonthYear, NameWidth::Abbreviated),
        (DateShape::DayMonthYear, NameWidth::Full),
    ];
    for (language, expected) in [
        (
            Language::EN_GB,
            ["DATE, TIME", "DATE, TIME", "DATE at TIME"],
        ),
        (Language::ZH, ["DATE TIME", "DATE TIME", "DATE TIME"]),
    ] {
        let intl = formatter(language);
        let joined =
            lengths.map(|(shape, width)| intl.join_date_time("DATE", "TIME", shape, width));
        assert_eq!(joined, expected, "{language:?}");
    }
}

#[test]
fn a_weekday_and_a_time_take_the_languages_own_pattern() {
    let wednesday = day(2025, 12, 24);
    let evening = at(21, 41, 0);
    for (language, system, width, expected) in [
        (
            Language::EN_GB,
            TimeSystem::Hour12,
            NameWidth::Abbreviated,
            format!("Wed, 9:41{NARROW_NBSP}pm").as_str(),
        ),
        (
            Language::EN_US,
            TimeSystem::Hour24,
            NameWidth::Abbreviated,
            "Wed, 21:41",
        ),
        (
            Language::EN_GB,
            TimeSystem::Hour24,
            NameWidth::Full,
            "Wednesday at 21:41",
        ),
        (
            Language::ZH,
            TimeSystem::Hour12,
            NameWidth::Abbreviated,
            "周三 下午9:41",
        ),
    ] {
        assert_eq!(
            formatter(language)
                .weekday_time(wednesday, evening, width, system, TimePrecision::Minute)
                .as_deref(),
            Some(expected),
            "{language:?} {system:?} {width:?}"
        );
    }
}

/// Christmas Eve 2025 as a fixed layout writes `shape` in `intl`'s language.
fn fixed(intl: &Intl, shape: DateShape, width: NameWidth, order: NamesOrder) -> String {
    intl.fixed_date(day(2025, 12, 24), shape, width, order)
        .expect("BUG: a shape with names, within the years ICU4X's calendar holds")
}

#[test]
fn a_fixed_layout_writes_the_names_of_the_language_in_its_own_order() {
    use DateShape as S;
    use NameWidth::{Abbreviated as A, Full as F};
    use NamesOrder::{DayFirst, MonthFirst};

    for (language, shape, width, order, expected) in [
        (
            Language::EN_US,
            S::WeekdayDayMonthYear,
            A,
            DayFirst,
            "Wed 24 Dec 2025",
        ),
        (
            Language::EN_US,
            S::WeekdayDayMonthYear,
            F,
            MonthFirst,
            "Wednesday, December 24, 2025",
        ),
        (
            Language::ZH,
            S::WeekdayDayMonth,
            A,
            DayFirst,
            "周三 24日 12月",
        ),
        (
            Language::ZH,
            S::DayMonthYear,
            F,
            MonthFirst,
            "十二月 24日, 2025",
        ),
        (Language::EN_US, S::MonthYear, F, DayFirst, "December 2025"),
        (Language::EN_US, S::Weekday, A, DayFirst, "Wed"),
    ] {
        assert_eq!(
            fixed(&formatter(language), shape, width, order),
            expected,
            "{language} {shape:?} {width:?} {order:?}"
        );
    }
}

#[test]
fn a_month_named_within_a_date_takes_the_form_the_language_gives_it_there() {
    let root = super::Root::new();
    root.cldr("cs", &super::fixture_blob("cs"));
    let (translations, report) = Translations::load(&[root.path()]);
    assert!(report.is_clean(), "{report}");
    let czech = translations.formatter(Language::parse("cs").expect("BUG: a language tag"));

    let named = |shape| fixed(&czech, shape, NameWidth::Full, NamesOrder::DayFirst);
    assert_eq!(named(DateShape::DayMonthYear), "24. prosince 2025");
    assert_eq!(named(DateShape::MonthYear), "prosinec 2025");
    assert_eq!(named(DateShape::Month), "prosinec");
    assert_eq!(
        fixed(
            &czech,
            DateShape::WeekdayDayMonth,
            NameWidth::Abbreviated,
            NamesOrder::DayFirst
        ),
        "st 24. pro"
    );
}

#[test]
fn a_fixed_layout_keeps_its_digits_in_a_language_that_counts_in_others() {
    // Below the loader, which refuses a language the device's fonts do not draw.
    let persian = Language::parse("fa").expect("BUG: a language tag");
    let blob = BlobDataProvider::try_new_from_blob(super::fixture_blob("fa").into_boxed_slice())
        .expect("BUG: the fa fixture is a blob");
    let dates = DateTimeFormats::new(Arc::new(Data::with_packs(vec![(persian, blob)])), persian);
    let fixed = date::fixed(
        DateShape::DayMonthYear,
        NameWidth::Full,
        NamesOrder::DayFirst,
    )
    .expect("BUG: a shape with names");
    let christmas_eve = date::gregorian(day(2025, 12, 24)).expect("BUG: a calendar date");

    assert_eq!(
        dates.fixed_date(christmas_eve, fixed).as_deref(),
        Some("24 دسامبر 2025")
    );
}

#[test]
fn a_fixed_layout_names_a_month_a_range_shares_once_after_its_marked_days() {
    let root = super::Root::new();
    root.cldr("cs", &super::fixture_blob("cs"));
    let (translations, report) = Translations::load(&[root.path()]);
    assert!(report.is_clean(), "{report}");
    let czech = translations.formatter(Language::parse("cs").expect("BUG: a language tag"));

    let range = |intl: &Intl, start, end, order| {
        intl.fixed_date_range(
            start,
            end,
            DateShape::DayMonth,
            NameWidth::Abbreviated,
            order,
        )
        .expect("BUG: a written range, within the years ICU4X's calendar holds")
    };
    let weekend = (day(2026, 8, 21), day(2026, 8, 23));
    let across = (day(2026, 10, 30), day(2026, 11, 1));
    let (en, zh) = (formatter(Language::EN_GB), formatter(Language::ZH));
    for (written, expected) in [
        (
            range(&en, weekend.0, weekend.1, NamesOrder::DayFirst),
            "21 – 23 Aug",
        ),
        (
            range(&zh, weekend.0, weekend.1, NamesOrder::DayFirst),
            "21日 – 23日 8月",
        ),
        (
            range(&czech, weekend.0, weekend.1, NamesOrder::DayFirst),
            "21. – 23. srp",
        ),
        (
            range(&en, across.0, across.1, NamesOrder::DayFirst),
            "30 Oct – 1 Nov",
        ),
        (
            range(&en, weekend.0, weekend.1, NamesOrder::MonthFirst),
            "Aug 21 – Aug 23",
        ),
        (
            range(&en, day(2025, 8, 30), day(2026, 8, 2), NamesOrder::DayFirst),
            "30 Aug – 2 Aug",
        ),
        (
            range(&zh, weekend.1, weekend.1, NamesOrder::DayFirst),
            "23日 8月",
        ),
    ] {
        assert_eq!(written, expected);
    }
    assert_eq!(
        en.fixed_date_range(
            weekend.0,
            weekend.1,
            DateShape::DayMonthYear,
            NameWidth::Abbreviated,
            NamesOrder::DayFirst
        ),
        None,
        "a range no layout writes yet"
    );
}

#[test]
fn a_shape_without_names_is_left_to_the_fixed_layout() {
    let intl = formatter(Language::ZH);
    for shape in [
        DateShape::Numeric,
        DateShape::NumericDayMonth,
        DateShape::Year,
    ] {
        assert_eq!(
            intl.fixed_date(
                day(2025, 12, 24),
                shape,
                NameWidth::Full,
                NamesOrder::DayFirst
            ),
            None,
            "{shape:?}"
        );
    }
}

#[test]
fn each_shipped_language_has_the_fixed_layout_nearest_its_numeric_date() {
    for (language, layout) in [
        (Language::EN_GB, DateFormat::DdMmYyyySlash),
        (Language::EN_US, DateFormat::MDYyyySlash),
        (Language::ZH, DateFormat::YyyyMDSlash),
    ] {
        assert_eq!(
            formatter(language).legacy_date_format(),
            Some(layout),
            "{language}"
        );
    }
    let (translations, _) = Translations::load(&[profile()]);
    for language in translations.languages() {
        assert!(
            translations
                .formatter(language)
                .legacy_date_format()
                .is_some(),
            "{language}: an older widget would read DD.MM.YYYY"
        );
    }
}

#[test]
fn a_reader_of_fixed_layouts_gets_the_owners_or_under_follow_the_nearest() {
    use bmc_shared_time::time::DateLayout;
    let american = formatter(Language::EN_US);
    assert_eq!(
        american.fixed_date_format(DateLayout::Fixed(DateFormat::YyyyMmDdDash)),
        DateFormat::YyyyMmDdDash,
        "a fixed layout passes as the owner picked it"
    );
    assert_eq!(
        american.fixed_date_format(DateLayout::FollowLanguage),
        DateFormat::MDYyyySlash
    );
}
