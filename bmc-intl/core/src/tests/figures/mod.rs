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

use std::num::NonZeroUsize;

use bmc_shared_utils::number_format::NumberFormat;
use bmc_shared_utils::typography::{DEGREE, ENDASH, LRM, MINUS, NARROW_NBSP, NBSP, RLM};

use super::{Root, profile, profile_zh};
use crate::figure::{
    Affix, Affixed, Amount, CldrUnit, Digits, Figure, Measure, NonEmptyText, Part, Sign, SignAt,
    Signed, Style, Unit, Width,
};
use crate::figures::{Placed, fixed_writing, placed};
use crate::units::Plural;
use crate::{Intl, Language, NumberStyle, Translations, units};

mod compound;
mod currency;

/// Over the device's own packs.
fn formatter(language: Language) -> Intl {
    let (translations, report) = Translations::load(&[profile()]);
    assert!(report.is_clean(), "{report}");
    translations.formatter(language)
}

fn cldr(unit: CldrUnit) -> Unit {
    Unit::Measure(Measure::from(Part::cldr(unit)))
}

fn decimals(decimals: usize) -> Style {
    Style {
        digits: Digits::Decimals(decimals),
        ..Style::default()
    }
}

fn figure(value: f64, unit: Unit, style: Style) -> Figure {
    Figure {
        amount: Amount::Value(value),
        unit,
        style,
    }
}

fn range(start: f64, end: f64, unit: Unit) -> Figure {
    Figure {
        amount: Amount::Range { start, end },
        unit,
        style: Style::default(),
    }
}

/// Under the "Follow the language" number format.
fn written(language: Language, figure: &Figure) -> Affixed {
    formatter(language)
        .figure(figure, NumberStyle::FollowLanguage)
        .expect("BUG: the test asks for a figure the language writes")
}

fn joined(language: Language, figure: &Figure) -> String {
    written(language, figure).to_string()
}

#[test]
fn a_unit_sits_where_the_language_writes_it_with_its_own_gap() {
    let celsius = figure(21.4, cldr(CldrUnit::TemperatureCelsius), decimals(1));
    let watts = figure(5.0, cldr(CldrUnit::PowerWatt), Style::default());
    assert_eq!(joined(Language::EN_US, &celsius), format!("21.4{DEGREE}C"));
    assert_eq!(joined(Language::EN_US, &watts), format!("5{NBSP}W"));
    assert_eq!(joined(Language::ZH, &watts), "5瓦");
}

#[test]
fn the_narrow_form_is_the_tightest_the_language_has() {
    let watts = figure(
        5.0,
        cldr(CldrUnit::PowerWatt),
        Style {
            width: Width::Narrow,
            ..Style::default()
        },
    );
    assert_eq!(joined(Language::EN_US, &watts), "5W");
    assert_eq!(joined(Language::ZH, &watts), "5W");
}

#[test]
fn the_unit_takes_the_plural_of_the_number_as_written() {
    let days = |value, style| {
        joined(
            Language::EN_US,
            &figure(value, cldr(CldrUnit::DurationDay), style),
        )
    };
    assert_eq!(days(1.0, Style::default()), format!("1{NBSP}day"));
    assert_eq!(
        days(1.0, decimals(1)),
        format!("1.0{NBSP}days"),
        "one written with a decimal is no longer English's one"
    );
}

#[test]
fn the_language_groups_its_digits() {
    let large = figure(1_234_567.8, Unit::None, decimals(1));
    assert_eq!(joined(Language::EN_US, &large), "1,234,567.8");
}

#[test]
fn each_shipped_language_has_the_fixed_number_format_nearest_its_digits() {
    for language in [Language::EN_GB, Language::EN_US, Language::ZH] {
        assert_eq!(
            formatter(language).legacy_number_format(),
            Some(NumberFormat::CommaGroupDotDecimal),
            "{language}"
        );
    }
    let (translations, _) = Translations::load(&[profile()]);
    for language in translations.languages() {
        assert!(
            translations
                .formatter(language)
                .legacy_number_format()
                .is_some(),
            "{language}: an older widget would read 1 234 567,89"
        );
    }
    let root = super::Root::new();
    root.cldr("sv", &super::fixture_blob("sv"));
    assert_eq!(
        swedish(&root).legacy_number_format(),
        Some(NumberFormat::SpaceGroupCommaDecimal),
        "Swedish groups by a no-break space and points by a comma"
    );
}

#[test]
fn a_reader_of_fixed_formats_gets_the_owners_or_under_follow_the_nearest() {
    use bmc_shared_utils::number_format::NumberStyle;
    let root = super::Root::new();
    root.cldr("sv", &super::fixture_blob("sv"));
    let swedish = swedish(&root);
    assert_eq!(
        swedish.fixed_number_format(NumberStyle::Fixed(NumberFormat::CommaGroupDotDecimal)),
        NumberFormat::CommaGroupDotDecimal,
        "a fixed format passes as the owner picked it"
    );
    assert_eq!(
        swedish.fixed_number_format(NumberStyle::FollowLanguage),
        NumberFormat::SpaceGroupCommaDecimal
    );
}

#[test]
fn a_fixed_number_format_is_matched_by_its_grouping_and_point() {
    for (written, format) in [
        (
            format!("1{NBSP}234{NBSP}567,89"),
            Some(NumberFormat::SpaceGroupCommaDecimal),
        ),
        (
            "1,234,567.89".to_owned(),
            Some(NumberFormat::CommaGroupDotDecimal),
        ),
        (
            "1.234.567,89".to_owned(),
            Some(NumberFormat::DotGroupCommaDecimal),
        ),
        (
            format!("1{NARROW_NBSP}234{NARROW_NBSP}567.89"),
            Some(NumberFormat::SpaceGroupDotDecimal),
        ),
        ("1'234'567.89".to_owned(), None),
        ("12,34,567.89".to_owned(), None),
        ("1234567.89".to_owned(), None),
        ("1,234.567,89".to_owned(), None),
        ("1,234.567.89".to_owned(), None),
    ] {
        assert_eq!(fixed_writing(&written), format, "{written}");
    }
}

#[test]
fn more_decimals_than_a_rounding_position_holds_are_no_figure() {
    let english = formatter(Language::EN_US);
    let written = |count, numbers| {
        english
            .figure(&figure(1.5, Unit::None, decimals(count)), numbers)
            .is_some()
    };
    let past_any_position = usize::try_from(i16::MAX).expect("BUG: i16::MAX fits usize") + 1;
    for numbers in [
        NumberStyle::FollowLanguage,
        NumberStyle::Fixed(NumberFormat::SpaceGroupCommaDecimal),
    ] {
        assert!(written(255, numbers), "{numbers:?}");
        assert!(!written(past_any_position, numbers), "{numbers:?}");
    }
}

fn fixed(value: f64, style: Style) -> Affixed {
    formatter(Language::ZH)
        .figure(
            &figure(value, Unit::None, style),
            NumberStyle::Fixed(NumberFormat::SpaceGroupCommaDecimal),
        )
        .expect("BUG: a bare number is always written")
}

#[test]
fn a_fixed_number_format_writes_its_digits_and_sign_rounding_half_away_from_zero() {
    for (value, decimals, expected) in [
        (1_234_567.8, 1, format!("1{NBSP}234{NBSP}567,8")),
        (21.25, 1, "21,3".to_owned()),
        (2.5, 0, "3".to_owned()),
        (-2.5, 0, "-3".to_owned()),
        (-1_234.5, 1, format!("-1{NBSP}234,5")),
    ] {
        let written = fixed(value, self::decimals(decimals));
        assert_eq!(
            format!(
                "{}{}",
                written.sign.as_ref().map_or("", |sign| sign.text.as_str()),
                written.digits
            ),
            expected,
            "{value}"
        );
    }
}

#[test]
fn the_language_rounds_the_decimal_as_written_half_away_from_zero() {
    let rounded = |value, places| {
        joined(
            Language::EN_US,
            &figure(value, Unit::None, decimals(places)),
        )
    };
    assert_eq!(
        rounded(1.15, 1),
        "1.2",
        "the decimal 1.15, not the binary double just below it"
    );
    assert_eq!(rounded(2.5, 0), "3", "a tie goes away from zero");
    assert_eq!(rounded(0.125, 2), "0.13");
    assert_eq!(rounded(-2.5, 0), "-3", "the sign does not bend the tie");
}

#[test]
fn under_a_fixed_number_format_the_unit_takes_the_plural_of_the_digits_written() {
    let one_day = formatter(Language::EN_US)
        .figure(
            &figure(1.0, cldr(CldrUnit::DurationDay), decimals(1)),
            NumberStyle::Fixed(NumberFormat::SpaceGroupCommaDecimal),
        )
        .expect("BUG: English has days");
    assert_eq!(one_day.to_string(), format!("1,0{NBSP}days"));
}

fn shown(text: &str) -> NonEmptyText {
    NonEmptyText::new(text).expect("BUG: a sample's text is never empty")
}

fn affix(text: &str, gap: &str) -> Affix {
    Affix {
        text: shown(text),
        gap: gap.to_owned(),
    }
}

fn placed_as(before: Option<Affix>, after: Option<Affix>) -> Placed {
    Placed {
        before,
        after,
        sign_at: SignAt::Digits,
    }
}

#[test]
fn direction_marks_beside_a_unit_are_part_of_its_gap() {
    assert_eq!(
        placed(&format!("{{0}}{LRM} km/h")),
        Some(placed_as(
            None,
            Some(affix("km/h", &format!("{LRM}{NBSP}")))
        )),
        "Persian's mark goes with the gap, and the plain space goes no-break"
    );
    for pattern in [
        format!("{RLM}{{0}} {DEGREE}C"),
        format!("{{0}} {DEGREE}C{RLM}"),
    ] {
        assert_eq!(
            placed(&pattern),
            Some(placed_as(None, Some(affix(&format!("{DEGREE}C"), NBSP)))),
            "{pattern:?}: a mark opening or closing the pattern is dropped from its pieces"
        );
    }
}

#[test]
fn a_unit_written_ahead_of_its_number_is_placed_before_it() {
    assert_eq!(
        placed("%{0}"),
        Some(placed_as(Some(affix("%", "")), None)),
        "Turkish"
    );
    assert_eq!(
        placed("% {0}"),
        Some(placed_as(Some(affix("%", NBSP)), None)),
        "Basque"
    );
}

#[test]
fn a_unit_written_around_its_number_is_placed_on_both_sides() {
    assert_eq!(
        placed("蒲福風級 {0} 級"),
        Some(placed_as(
            Some(affix("蒲福風級", NBSP)),
            Some(affix("級", NBSP))
        )),
        "Traditional Chinese's Beaufort, each side with its own gap"
    );
    assert_eq!(
        placed(&format!("北纬{{0}}{DEGREE}")),
        Some(placed_as(Some(affix("北纬", "")), Some(affix(DEGREE, "")))),
        "Chinese's compass point, flush with the digits on both sides"
    );
}

#[test]
fn a_pattern_of_its_number_alone_places_nothing() {
    assert_eq!(placed("{0}"), Some(placed_as(None, None)));
    assert_eq!(
        placed("{0} "),
        Some(placed_as(None, None)),
        "a gap with no text beside it is no gap"
    );
}

#[test]
fn a_negative_measure_signs_its_digits() {
    let cold = written(
        Language::EN_US,
        &figure(-5.0, cldr(CldrUnit::TemperatureCelsius), Style::default()),
    );
    assert_eq!(
        cold.sign,
        Some(Signed {
            text: shown("-"),
            at: SignAt::Digits
        })
    );
    assert_eq!(cold.to_string(), format!("-5{DEGREE}C"));
}

#[test]
fn a_positive_shows_its_sign_only_when_asked() {
    let up = |sign, value| {
        joined(
            Language::EN_US,
            &figure(
                value,
                Unit::None,
                Style {
                    sign,
                    ..Style::default()
                },
            ),
        )
    };
    assert_eq!(up(Sign::Auto, 2.0), "2");
    assert_eq!(up(Sign::Always, 2.0), "+2");
    assert_eq!(up(Sign::Always, 0.0), "0", "zero is neither");
}

#[test]
fn a_negative_that_rounds_to_zero_has_no_sign() {
    assert_eq!(
        joined(Language::EN_US, &figure(-0.04, Unit::None, decimals(1))),
        "0.0"
    );
}

#[test]
fn significant_digits_never_cut_into_the_integer_part() {
    let three = |value| joined(Language::EN_US, &figure(value, Unit::None, significant(3)));
    assert_eq!(three(1_234.6), "1,235");
    assert_eq!(three(0.012_345), "0.0123");
    assert_eq!(
        three(9.9996),
        "10.0",
        "rounding into a new leading digit takes one decimal fewer"
    );
    assert_eq!(
        three(1e-13),
        "0.00",
        "a number rounding to zero reads as zero does"
    );
}

fn significant(digits: usize) -> Style {
    Style {
        digits: Digits::Significant(NonZeroUsize::new(digits).expect("BUG: a digit at least")),
        ..Style::default()
    }
}

#[test]
fn a_fixed_number_format_keeps_the_decimals_of_its_significant_digits() {
    assert_eq!(fixed(1.234, significant(3)).digits, "1,23");
}

#[test]
fn a_unit_takes_the_plural_of_the_decimals_left_once_rounding_drops_one() {
    let nearly_a_day = figure(0.96, cldr(CldrUnit::DurationDay), significant(1));
    assert_eq!(
        joined(Language::EN_US, &nearly_a_day),
        format!("1{NBSP}day"),
        "the one written, not the 1.0 first rounded to"
    );
}

#[test]
fn a_fixed_number_format_drops_the_decimal_its_own_rounding_carries_into() {
    assert_eq!(
        fixed(0.95, significant(1)).digits,
        "1",
        "0.95 to one significant digit rounds into a new leading digit, which takes no decimal"
    );
}

#[test]
fn a_unit_a_pack_lacks_is_borrowed_from_english_in_englishs_plural() {
    let root = super::Root::new();
    root.cldr("zh", &super::profile_zh("cldr.postcard"));
    let (translations, report) = Translations::load(&[root.path()]);
    assert!(report.is_clean(), "{report}");
    let without_units = translations.formatter(Language::ZH);
    let write = |value, unit| {
        without_units
            .figure(
                &figure(value, cldr(unit), Style::default()),
                NumberStyle::FollowLanguage,
            )
            .expect("BUG: English has the unit")
            .to_string()
    };
    assert_eq!(
        write(5.0, CldrUnit::PowerWatt),
        format!("5{NBSP}W"),
        "English's unit, where zh's own pack would write 5瓦"
    );
    assert_eq!(write(1.0, CldrUnit::DurationDay), format!("1{NBSP}day"));
    let range = without_units
        .figure(
            &range(2.0, 4.0, cldr(CldrUnit::PowerWatt)),
            NumberStyle::FollowLanguage,
        )
        .expect("BUG: English has the range and the unit");
    assert_eq!(
        range.to_string(),
        format!("2{ENDASH}4{NBSP}W"),
        "English's range pattern, where zh's own pack would write 2-4"
    );
}

/// Over `root`, which holds a Swedish pack.
fn swedish(root: &super::Root) -> Intl {
    let (translations, report) = Translations::load(&[root.path()]);
    assert!(report.is_clean(), "{report}");
    translations.formatter(Language::parse("sv").expect("BUG: a language tag"))
}

#[test]
fn a_borrowed_unit_takes_the_packs_minus_only_where_the_language_writes_the_digits() {
    let root = super::Root::new();
    root.cldr("sv", &super::fixture_blob("sv"));
    let swedish = swedish(&root);
    let watts = figure(-1_234.5, cldr(CldrUnit::PowerWatt), decimals(1));
    let followed = swedish
        .figure(&watts, NumberStyle::FollowLanguage)
        .expect("BUG: English has the unit");
    assert_eq!(
        followed.to_string(),
        format!("{MINUS}1{NBSP}234,5{NBSP}W"),
        "Swedish's minus, grouping and decimal comma around English's watt"
    );
    let fixed = swedish
        .figure(
            &watts,
            NumberStyle::Fixed(NumberFormat::SpaceGroupCommaDecimal),
        )
        .expect("BUG: English has the unit");
    assert_eq!(
        fixed.to_string(),
        format!("-1{NBSP}234,5{NBSP}W"),
        "a fixed format writes a plain minus, not Swedish's"
    );
}

#[test]
fn a_unit_with_other_alone_takes_it_before_englishs_own_plural() {
    let root = super::Root::new();
    // Swedish has a plural for one, and Chinese's units have none.
    root.cldr("sv", &super::fixture_blob("sv")).write_bytes(
        "sv",
        units::FILE,
        &super::profile_zh(units::FILE),
    );
    let day = swedish(&root)
        .figure(
            &figure(1.0, cldr(CldrUnit::DurationDay), Style::default()),
            NumberStyle::FollowLanguage,
        )
        .expect("BUG: the pack's units have days");
    assert_eq!(day.to_string(), "1天", "not English's `1 day`");
}

#[test]
fn a_range_is_joined_as_the_language_joins_one_with_its_unit_once() {
    let days = range(2.0, 4.0, cldr(CldrUnit::DurationDay));
    assert_eq!(
        joined(Language::EN_US, &days),
        format!("2{ENDASH}4{NBSP}days")
    );
    assert_eq!(joined(Language::ZH, &days), "2-4天");
    let alike = Figure {
        amount: Amount::Range {
            start: 4.96,
            end: 5.04,
        },
        unit: cldr(CldrUnit::DurationDay),
        style: decimals(0),
    };
    assert_eq!(
        joined(Language::EN_US, &alike),
        format!("5{ENDASH}5{NBSP}days"),
        "ends that round alike are both written"
    );
}

#[test]
fn a_range_joined_with_spaces_keeps_them_from_breaking() {
    let profiles = super::profile_zh(units::FILE);
    let profiles = units::Units::from_bytes(&profiles).expect("BUG: the profile's units");
    let spaced = units::Units {
        range: format!("{{0}} {ENDASH} {{1}}").into(),
        ..profiles
    };
    let later = super::Root::new();
    later.write_bytes("zh", units::FILE, &spaced.to_bytes());
    let (translations, report) = Translations::load(&[profile(), later.path()]);
    assert!(report.is_clean(), "{report}");
    let chinese = translations.formatter(Language::ZH);
    let days = |start, end| {
        chinese
            .figure(
                &range(start, end, cldr(CldrUnit::DurationDay)),
                NumberStyle::FollowLanguage,
            )
            .expect("BUG: Chinese has days")
            .to_string()
    };
    assert_eq!(days(2.0, 4.0), format!("2{NBSP}{ENDASH}{NBSP}4天"));
    assert_eq!(
        days(-5.0, -3.0),
        format!("-5{NBSP}{ENDASH}{NBSP}-3天"),
        "a join with its own spaces takes no more for a sign"
    );
}

#[test]
fn every_cldr_unit_has_patterns_in_the_base_units() {
    let english = crate::data::builtin_units();
    let units = english.get();
    let missing: Vec<_> = CldrUnit::ALL
        .iter()
        .flat_map(|unit| [("short", &units.short), ("narrow", &units.narrow)].map(|w| (unit, w)))
        .filter(|(unit, (_, width))| width.units.get(unit.id(), Plural::Other).is_none())
        .map(|(unit, (width, _))| format!("{width} {}", unit.id()))
        .collect();
    assert!(missing.is_empty(), "no pattern for {missing:?}");
}

#[test]
fn a_range_takes_the_plural_cldr_gives_its_two_ends() {
    assert_eq!(
        joined(
            Language::EN_US,
            &range(0.0, 1.0, cldr(CldrUnit::DurationDay))
        ),
        format!("0{ENDASH}1{NBSP}days"),
        "English's other to one ranges into other, though the end alone is one"
    );
}

fn swedish_with_units(units: &units::Units<'_>) -> Intl {
    let root = super::Root::new();
    root.cldr("sv", &super::fixture_blob("sv"))
        .write_bytes("sv", units::FILE, &units.to_bytes());
    swedish(&root)
}

/// `start` to `end` days in Swedish over English's units,
/// its plural ranges `plural_ranges`.
fn swedish_days(plural_ranges: &[(Plural, Plural, Plural)], start: f64, end: f64) -> String {
    let english = crate::data::builtin_units();
    let units = units::Units {
        plural_ranges: plural_ranges.iter().copied().collect(),
        ..english.get().clone()
    };
    swedish_with_units(&units)
        .figure(
            &range(start, end, cldr(CldrUnit::DurationDay)),
            NumberStyle::FollowLanguage,
        )
        .expect("BUG: the pack has days")
        .to_string()
}

#[test]
fn a_range_reads_its_plural_from_its_start_to_its_end_not_back() {
    let uneven = [
        (Plural::One, Plural::Other, Plural::One),
        (Plural::Other, Plural::One, Plural::Other),
    ];
    assert_eq!(
        swedish_days(&uneven, 1.0, 2.0),
        format!("1{ENDASH}2{NBSP}day"),
        "the table's one to other, where other to one and the end alone are other"
    );
}

#[test]
fn a_range_the_language_gives_no_plural_takes_its_ends() {
    assert_eq!(swedish_days(&[], 0.0, 1.0), format!("0{ENDASH}1{NBSP}day"));
}

#[test]
fn a_unit_of_our_own_is_placed_as_the_unit_it_is_like() {
    let hashrate = figure(
        95.0,
        Unit::Measure(Measure::from(Part::own("TH/s", CldrUnit::PowerWatt))),
        Style::default(),
    );
    assert_eq!(joined(Language::EN_US, &hashrate), format!("95{NBSP}TH/s"));
    assert_eq!(joined(Language::ZH, &hashrate), "95TH/s");
}

#[test]
fn a_range_showing_a_sign_writes_it_within_its_digits_and_spaces_the_join() {
    let days = |language, start, end, sign| {
        let figure = Figure {
            style: Style {
                sign,
                ..Style::default()
            },
            ..range(start, end, cldr(CldrUnit::DurationDay))
        };
        joined(language, &figure)
    };
    let english = |start, end, sign| days(Language::EN_US, start, end, sign);
    let dash = format!("{NBSP}{ENDASH}{NBSP}");
    assert_eq!(
        english(-5.0, -3.0, Sign::Auto),
        format!("-5{dash}-3{NBSP}days")
    );
    assert_eq!(
        english(-5.0, 3.0, Sign::Auto),
        format!("-5{dash}3{NBSP}days"),
        "spaced for a sign on either end"
    );
    assert_eq!(
        english(2.0, 4.0, Sign::Always),
        format!("+2{dash}+4{NBSP}days")
    );
    assert_eq!(
        english(0.0, 4.0, Sign::Always),
        format!("0{dash}+4{NBSP}days"),
        "a sign on the second end alone"
    );
    assert_eq!(
        days(Language::ZH, -5.0, -3.0, Sign::Auto),
        format!("-5{NBSP}-{NBSP}-3天")
    );
}

#[test]
fn a_number_that_is_none_is_not_written() {
    let english = formatter(Language::EN_US);
    let unwritten = |unit, value| {
        english
            .figure(
                &figure(value, unit, Style::default()),
                NumberStyle::FollowLanguage,
            )
            .is_none()
    };
    assert!(unwritten(Unit::None, f64::NAN));
    assert!(unwritten(Unit::None, f64::INFINITY));
}
