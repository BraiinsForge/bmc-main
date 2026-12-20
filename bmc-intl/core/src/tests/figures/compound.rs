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
use crate::figure::{ListText, Prefix};

#[test]
fn a_unit_of_several_parts_is_composed_by_the_languages_patterns() {
    let five = |language, measure: Measure| {
        joined(
            language,
            &figure(5.0, Unit::Measure(measure), Style::default()),
        )
    };
    let kilowatt = || Part::cldr(CldrUnit::PowerWatt).prefixed(Prefix::Decimal(3));
    let english = |measure| five(Language::EN_US, measure);
    assert_eq!(english(kilowatt().into()), format!("5{NBSP}kW"));
    assert_eq!(five(Language::ZH, kilowatt().into()), "5k瓦");
    assert_eq!(
        english(Part::cldr(CldrUnit::LengthMeter).squared().into()),
        format!("5{NBSP}m²")
    );
    assert_eq!(
        english(
            Part::cldr(CldrUnit::LengthMeter)
                .prefixed(Prefix::Decimal(3))
                .cubed()
                .into()
        ),
        format!("5{NBSP}km³"),
        "the prefix goes on before the power"
    );
    assert_eq!(
        english(Measure::from(kilowatt()).times(Part::cldr(CldrUnit::DurationHour))),
        format!("5{NBSP}kW⋅hr")
    );
    assert_eq!(
        english(
            Measure::from(Part::cldr(CldrUnit::LengthMeter))
                .per(Part::cldr(CldrUnit::DurationSecond))
        ),
        format!("5{NBSP}m/s"),
        "the second's own form after a per, not its `sec`"
    );
    let terahash = Part::own("H", CldrUnit::DigitalBit).prefixed(Prefix::Decimal(12));
    assert_eq!(
        english(Measure::from(terahash).per(Part::cldr(CldrUnit::DurationSecond))),
        format!("5{NBSP}TH/s")
    );
}

#[test]
fn a_prefixed_divisor_keeps_its_prefix_where_the_bare_unit_has_its_own_per_form() {
    let per_millisecond = Measure::from(Part::cldr(CldrUnit::PowerWatt))
        .per(Part::cldr(CldrUnit::DurationSecond).prefixed(Prefix::Decimal(-3)));
    assert_eq!(
        english_unit_text(per_millisecond).as_deref(),
        Some("W/msec"),
        "not the second's own `/s`, a thousand times off"
    );
}

#[test]
fn each_part_of_a_unit_takes_the_plural_the_language_derives_for_it() {
    let days = |value, measure: Measure| {
        joined(
            Language::EN_US,
            &figure(value, Unit::Measure(measure), Style::default()),
        )
    };
    let day = || Measure::from(Part::cldr(CldrUnit::DurationDay));
    let per_month_squared = || day().per(Part::cldr(CldrUnit::DurationMonth).squared());
    assert_eq!(
        days(5.0, per_month_squared()),
        format!("5{NBSP}days/mth²"),
        "the numerator takes the number's plural and the divisor is one"
    );
    assert_eq!(days(1.0, per_month_squared()), format!("1{NBSP}day/mth²"));
    assert_eq!(
        days(5.0, day().times(Part::cldr(CldrUnit::DurationMonth))),
        format!("5{NBSP}day⋅mths"),
        "of parts times one another, the last takes the number's plural"
    );
    assert_eq!(
        days(5.0, Part::cldr(CldrUnit::DurationDay).squared().into()),
        format!("5{NBSP}days²"),
        "under a power the unit keeps the number's plural"
    );
    assert_eq!(
        days(
            5.0,
            Part::cldr(CldrUnit::DurationDay)
                .prefixed(Prefix::Decimal(3))
                .into()
        ),
        format!("5{NBSP}kdays"),
        "and under a prefix"
    );
}

#[test]
fn a_part_whose_plural_the_language_fixes_takes_it_whatever_the_count() {
    let english = crate::data::builtin_units();
    let second_is_one = [units::Derive::Compound, units::Derive::Fixed(Plural::One)];
    let swedish = swedish_with_units(&units::Units {
        derivations: units::Derivations {
            per: [units::Derive::Fixed(Plural::One); 2],
            power: second_is_one,
            prefix: second_is_one,
            ..english.get().derivations
        },
        ..english.get().clone()
    });
    let day = || Part::cldr(CldrUnit::DurationDay);
    for (measure, written) in [
        (Measure::from(day()), "days"),
        (day().squared().into(), "day²"),
        (day().prefixed(Prefix::Decimal(3)).into(), "kday"),
        (
            Measure::from(day()).per(Part::cldr(CldrUnit::DurationMonth).squared()),
            "day/mth²",
        ),
    ] {
        let five = swedish
            .figure(
                &figure(5.0, Unit::Measure(measure), Style::default()),
                NumberStyle::FollowLanguage,
            )
            .expect("BUG: the pack has English's units");
        assert_eq!(five.to_string(), format!("5{NBSP}{written}"));
    }
}

#[test]
fn a_power_is_written_in_its_own_plural_not_the_units() {
    let english = crate::data::builtin_units();
    // Pashto's square differs by plural too.
    let swedish = swedish_with_units(&units::Units {
        short: units::Width {
            powers: units::Map2d::new([
                ("power2", Plural::One, "sq {0}"),
                ("power2", Plural::Other, "{0}²"),
            ])
            .expect("BUG: two entries are far under a map's size"),
            ..english.get().short.clone()
        },
        ..english.get().clone()
    });
    let square_days = Part::cldr(CldrUnit::DurationDay).squared();
    let five = swedish
        .figure(
            &figure(5.0, Unit::Measure(square_days.into()), Style::default()),
            NumberStyle::FollowLanguage,
        )
        .expect("BUG: the pack has days and their square");
    assert_eq!(
        five.to_string(),
        format!("5{NBSP}sq days"),
        "the power's form for one around the days' form for five"
    );
}

#[test]
fn a_unit_the_pack_cannot_compose_whole_is_englishs_whole() {
    let profiles = super::profile_zh(units::FILE);
    let profiles = units::Units::from_bytes(&profiles).expect("BUG: the profile's units");
    let no_prefixes = units::Units {
        short: units::Width {
            prefixes: units::Map::new([]).expect("BUG: an empty map is far under a map's size"),
            ..profiles.short.clone()
        },
        ..profiles
    };
    let later = super::Root::new();
    later.write_bytes("zh", units::FILE, &no_prefixes.to_bytes());
    let (translations, report) = Translations::load(&[profile(), later.path()]);
    assert!(report.is_clean(), "{report}");
    let kilowatts = translations
        .formatter(Language::ZH)
        .figure(
            &figure(
                5.0,
                Unit::Measure(
                    Part::cldr(CldrUnit::PowerWatt)
                        .prefixed(Prefix::Decimal(3))
                        .into(),
                ),
                Style::default(),
            ),
            NumberStyle::FollowLanguage,
        )
        .expect("BUG: English has the prefix");
    assert_eq!(
        kilowatts.to_string(),
        format!("5{NBSP}kW"),
        "English's prefix on English's watt, not on the pack's 瓦"
    );
}

/// The prefix is Persian's, whose script shows where it lands.
#[test]
fn an_own_symbol_takes_the_si_letter_where_a_cldr_unit_takes_the_languages_prefix() {
    let profiles = super::profile_zh(units::FILE);
    let profiles = units::Units::from_bytes(&profiles).expect("BUG: the profile's units");
    let worded_tera = units::Units {
        short: units::Width {
            prefixes: units::Map::new([("10p12", "ترا{0}")])
                .expect("BUG: one entry is far under a map's size"),
            ..profiles.short.clone()
        },
        ..profiles
    };
    let later = super::Root::new();
    later.write_bytes("zh", units::FILE, &worded_tera.to_bytes());
    let (translations, report) = Translations::load(&[profile(), later.path()]);
    assert!(report.is_clean(), "{report}");
    let chinese = translations.formatter(Language::ZH);
    let five_tera = |part: Part| {
        chinese
            .figure(
                &figure(
                    5.0,
                    Unit::Measure(part.prefixed(Prefix::Decimal(12)).into()),
                    Style::default(),
                ),
                NumberStyle::FollowLanguage,
            )
            .expect("BUG: the pack has the prefix")
            .to_string()
    };
    assert_eq!(
        [
            five_tera(Part::own("H", CldrUnit::PowerWatt)),
            five_tera(Part::cldr(CldrUnit::PowerWatt)),
        ],
        ["5TH", "5ترا瓦"]
    );
}

#[test]
fn a_unit_written_around_its_number_stands_alone_and_a_compound_of_it_is_englishs() {
    let profiles = super::profile_zh(units::FILE);
    let profiles = units::Units::from_bytes(&profiles).expect("BUG: the profile's units");
    let watt_around = units::Units {
        short: units::Width {
            units: units::Map2d::new([
                ("power-watt", Plural::Other, "功{0}瓦"),
                ("duration-hour", Plural::Other, "{0}小时"),
            ])
            .expect("BUG: two entries are far under a map's size"),
            ..profiles.short.clone()
        },
        ..profiles
    };
    let later = super::Root::new();
    later.write_bytes("zh", units::FILE, &watt_around.to_bytes());
    let (translations, report) = Translations::load(&[profile(), later.path()]);
    assert!(report.is_clean(), "{report}");
    let chinese = translations.formatter(Language::ZH);
    let in_chinese = |unit: Measure| {
        chinese
            .figure(
                &figure(5.0, Unit::Measure(unit), Style::default()),
                NumberStyle::FollowLanguage,
            )
            .expect("BUG: Chinese or English writes it")
            .to_string()
    };
    let in_english = |unit: Measure| {
        joined(
            Language::EN_US,
            &figure(5.0, Unit::Measure(unit), Style::default()),
        )
    };
    let watt = || Part::cldr(CldrUnit::PowerWatt);
    let hour = || Part::cldr(CldrUnit::DurationHour);

    assert_eq!(in_chinese(watt().into()), "功5瓦");
    for (unit, case) in [
        (
            Measure::from(watt().prefixed(Prefix::Decimal(3))),
            "a prefix",
        ),
        (Measure::from(watt().squared()), "a power"),
        (Measure::from(watt()).times(hour()), "times another part"),
        (Measure::from(hour()).per(watt()), "a divisor"),
        (Measure::from(watt()).per(hour()), "over a divisor"),
        (
            Measure::from(Part::own("TH/s", CldrUnit::PowerWatt)),
            "an own symbol placed like it",
        ),
    ] {
        assert_eq!(
            in_chinese(unit.clone()),
            in_english(unit),
            "{case}: a compound has no place for text on both sides"
        );
    }
}

#[test]
fn a_prefix_cldr_has_no_pattern_for_is_not_written() {
    let myriawatt = Part::cldr(CldrUnit::PowerWatt).prefixed(Prefix::Decimal(4));
    let written = formatter(Language::EN_US).figure(
        &figure(5.0, Unit::Measure(myriawatt.into()), Style::default()),
        NumberStyle::FollowLanguage,
    );
    assert_eq!(written, None);
}

/// The text `language` writes after a number in `measure`'s unit,
/// `None` where it writes no figure.
fn unit_text(language: Language, measure: Measure) -> Option<String> {
    formatter(language)
        .figure(
            &figure(1.0, Unit::Measure(measure), Style::default()),
            NumberStyle::FollowLanguage,
        )
        .map(|written| {
            written
                .after
                .expect("BUG: the language writes these units after the number")
                .text
                .into()
        })
}

fn english_unit_text(measure: Measure) -> Option<String> {
    unit_text(Language::EN_US, measure)
}

/// The length of the unit text `joined` writes,
/// from an own symbol of `x` bytes and one of `y`,
/// sized to 255 bytes and to one byte past it.
fn written_up_to_the_longest_answer(
    joined: impl Fn(usize, usize) -> Measure,
) -> [Option<usize>; 2] {
    let between = english_unit_text(joined(1, 1))
        .expect("BUG: English joins two one-letter units")
        .len()
        - 2;
    let fill = 255 - between - 1;
    [fill, fill + 1].map(|fill| english_unit_text(joined(1, fill)).map(|text| text.len()))
}

fn own(letter: &str, len: usize) -> Part {
    Part::own(letter.repeat(len), CldrUnit::DigitalBit)
}

#[test]
fn a_product_stops_at_the_longest_text_an_answer_carries() {
    let product = |x, y| Measure::from(own("x", x)).times(own("y", y));
    assert_eq!(written_up_to_the_longest_answer(product), [Some(255), None]);
}

#[test]
fn a_per_stops_at_the_longest_text_an_answer_carries() {
    let per = |x, y| Measure::from(own("x", x)).per(own("y", y));
    assert_eq!(written_up_to_the_longest_answer(per), [Some(255), None]);
}

#[test]
fn a_unit_too_long_in_its_language_is_not_written_in_english_instead() {
    let written = |language, count| unit_text(language, metres(count)).is_some();
    assert!(
        written(Language::ZH, 2),
        "BUG: Chinese writes metres times metres"
    );
    let first_chinese_refuses = (2..=usize::from(u8::MAX))
        .find(|&count| !written(Language::ZH, count))
        .expect("BUG: Chinese writes every product up to 255 metres");

    assert!(
        written(Language::EN_US, first_chinese_refuses),
        "{first_chinese_refuses} metres, which English's shorter `m` still writes"
    );
}

/// Chinese that names metres and no other unit.
fn chinese_of_metres_alone() -> Intl {
    let profiles = super::profile_zh(units::FILE);
    let profiles = units::Units::from_bytes(&profiles).expect("BUG: the profile's units");
    let metres_alone = units::Units {
        short: units::Width {
            units: units::Map2d::new([("length-meter", Plural::Other, "{0}米")])
                .expect("BUG: one entry is far under a map's size"),
            ..profiles.short.clone()
        },
        ..profiles
    };
    let later = super::Root::new();
    later.write_bytes("zh", units::FILE, &metres_alone.to_bytes());
    let (translations, report) = Translations::load(&[profile(), later.path()]);
    assert!(report.is_clean(), "{report}");
    translations.formatter(Language::ZH)
}

fn metres(count: usize) -> Measure {
    (1..count).fold(
        Measure::from(Part::cldr(CldrUnit::LengthMeter)),
        |product, _| product.times(Part::cldr(CldrUnit::LengthMeter)),
    )
}

fn metre_per_metres(count: usize) -> Measure {
    (0..count).fold(
        Measure::from(Part::cldr(CldrUnit::LengthMeter)),
        |unit, _| unit.per(Part::cldr(CldrUnit::LengthMeter)),
    )
}

/// Whether `intl` writes `measure`,
/// in its own patterns or English's.
fn writes(intl: &Intl, measure: Measure) -> bool {
    intl.figure(
        &figure(1.0, Unit::Measure(measure), Style::default()),
        NumberStyle::FollowLanguage,
    )
    .is_some()
}

/// The fewest metres in `shape`
/// that Chinese writes too long for an answer, where it names every part.
fn first_too_long(chinese: &Intl, shape: impl Fn(usize) -> Measure) -> usize {
    (1..=usize::from(u8::MAX))
        .find(|&count| !writes(chinese, shape(count)))
        .expect("BUG: Chinese writes every such unit up to 255 metres")
}

#[test]
fn a_part_the_language_lacks_after_its_text_ran_too_long_still_takes_englishs() {
    let chinese = chinese_of_metres_alone();
    let count = first_too_long(&chinese, metres);
    assert!(
        writes(
            &chinese,
            metres(count).times(Part::cldr(CldrUnit::PowerWatt))
        ),
        "{count} metres times a watt, which English writes"
    );
}

#[test]
fn a_divisor_the_language_lacks_behind_a_numerator_too_long_still_takes_englishs() {
    let chinese = chinese_of_metres_alone();
    let count = first_too_long(&chinese, metres);
    assert!(
        writes(&chinese, metres(count).per(Part::cldr(CldrUnit::PowerWatt))),
        "{count} metres per watt, which English writes"
    );
}

#[test]
fn a_divisor_the_language_lacks_after_the_divisors_ran_too_long_still_takes_englishs() {
    let chinese = chinese_of_metres_alone();
    let count = first_too_long(&chinese, metre_per_metres);
    assert!(
        writes(
            &chinese,
            metre_per_metres(count).per(Part::cldr(CldrUnit::PowerWatt))
        ),
        "a metre per {count} metres per watt, which English writes"
    );
}

#[test]
fn a_units_own_per_form_written_ahead_of_its_numerator_gives_way_to_the_joined_one() {
    let profiles = super::profile_zh(units::FILE);
    let profiles = units::Units::from_bytes(&profiles).expect("BUG: the profile's units");
    // Shaped as Kyrgyz's own form for a month after a per, `а/{0}`.
    let per_day_leads = units::Units {
        short: units::Width {
            per_unit: units::Map::new([("duration-day", "天/{0}")])
                .expect("BUG: one entry is far under a map's size"),
            ..profiles.short.clone()
        },
        ..profiles
    };
    let later = super::Root::new();
    later.write_bytes("zh", units::FILE, &per_day_leads.to_bytes());
    let (translations, report) = Translations::load(&[profile(), later.path()]);
    assert!(report.is_clean(), "{report}");
    let chinese = translations.formatter(Language::ZH);
    let day = || Part::cldr(CldrUnit::DurationDay);
    let per_day = |unit| {
        chinese
            .figure(
                &figure(5.0, unit, Style::default()),
                NumberStyle::FollowLanguage,
            )
            .expect("BUG: Chinese has days")
    };
    let watts = per_day(Unit::Measure(
        Measure::from(Part::cldr(CldrUnit::PowerWatt)).per(day()),
    ));
    assert_eq!(
        watts.to_string(),
        "5瓦/天",
        "watts per day, where the day's own form would read as days per watt"
    );
}

#[test]
fn a_joined_per_form_written_ahead_of_its_numerator_gives_way_to_englishs() {
    let profiles = super::profile_zh(units::FILE);
    let profiles = units::Units::from_bytes(&profiles).expect("BUG: the profile's units");
    let divisor_leads = units::Units {
        short: units::Width {
            per_unit: units::Map::new([]).expect("BUG: an empty map is far under a map's size"),
            compounds: units::Map::new([("per", "{1}/{0}")])
                .expect("BUG: one entry is far under a map's size"),
            ..profiles.short.clone()
        },
        ..profiles
    };
    let later = super::Root::new();
    later.write_bytes("zh", units::FILE, &divisor_leads.to_bytes());
    let (translations, report) = Translations::load(&[profile(), later.path()]);
    assert!(report.is_clean(), "{report}");
    let watts_per_day = translations
        .formatter(Language::ZH)
        .figure(
            &figure(
                5.0,
                Unit::Measure(
                    Measure::from(Part::cldr(CldrUnit::PowerWatt))
                        .per(Part::cldr(CldrUnit::DurationDay)),
                ),
                Style::default(),
            ),
            NumberStyle::FollowLanguage,
        )
        .expect("BUG: English has watts and days");
    assert_eq!(
        watts_per_day.to_string(),
        format!("5{NBSP}W/d"),
        "watts per day, where the pack's pattern would read as days per watt"
    );
}

#[test]
fn a_units_own_per_form_behind_a_direction_mark_still_leads_with_its_numerator() {
    let profiles = super::profile_zh(units::FILE);
    let profiles = units::Units::from_bytes(&profiles).expect("BUG: the profile's units");
    let per_day = format!("{RLM}{{0}}每天");
    let marked = units::Units {
        short: units::Width {
            per_unit: units::Map::new([("duration-day", per_day.as_str())])
                .expect("BUG: one entry is far under a map's size"),
            ..profiles.short.clone()
        },
        ..profiles
    };
    let later = super::Root::new();
    later.write_bytes("zh", units::FILE, &marked.to_bytes());
    let (translations, report) = Translations::load(&[profile(), later.path()]);
    assert!(report.is_clean(), "{report}");
    let watts_per_day = translations
        .formatter(Language::ZH)
        .figure(
            &figure(
                5.0,
                Unit::Measure(
                    Measure::from(Part::cldr(CldrUnit::PowerWatt))
                        .per(Part::cldr(CldrUnit::DurationDay)),
                ),
                Style::default(),
            ),
            NumberStyle::FollowLanguage,
        )
        .expect("BUG: Chinese has days");
    assert!(
        watts_per_day.to_string().contains("每天"),
        "the day's own form, not the joined one: {watts_per_day}"
    );
}

#[test]
fn the_units_of_one_value_are_joined_as_the_language_joins_them() {
    let uptime = |language: Language| {
        let intl = formatter(language);
        let narrow = Style {
            width: Width::Narrow,
            ..Style::default()
        };
        let parts = [
            (2.0, CldrUnit::DurationDay),
            (3.0, CldrUnit::DurationHour),
            (57.0, CldrUnit::DurationMinute),
        ]
        .map(|(value, unit)| {
            intl.figure(
                &figure(value, cldr(unit), narrow),
                NumberStyle::FollowLanguage,
            )
            .expect("BUG: the language has the unit")
            .to_string()
        });
        intl.unit_list(&parts)
    };
    let text = |before: &str, after: [&str; 3]| ListText {
        before: before.to_owned(),
        after: after.map(str::to_owned).to_vec(),
    };
    assert_eq!(uptime(Language::EN_GB), text("", [NBSP, NBSP, ""]));
    assert_eq!(uptime(Language::ZH), text("", ["", "", ""]));
}

#[test]
fn a_regional_pack_joins_units_as_its_language_does() {
    let root = super::Root::new();
    root.cldr("zh-SG", &super::profile_zh("cldr.postcard"));
    let (translations, report) = Translations::load(&[root.path()]);
    assert!(report.is_clean(), "{report}");
    let zh_sg = Language::parse("zh-SG").expect("BUG: a language tag");
    assert_eq!(
        translations.formatter(zh_sg).unit_list(&["2天", "3小时"]),
        ListText {
            before: String::new(),
            after: vec![String::new(), String::new()],
        },
        "English's list parts the two by a space"
    );
}
