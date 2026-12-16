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

use core::num::NonZeroUsize;

use bmc_ui::typography::{BITCOIN, DEGREE, NBSP};

use super::{
    Affix, Affixed, Amount, CldrUnit, Digits, Figure, ListText, Measure, NonEmptyText, Part,
    Prefix, Sign, SignAt, Signed, Style, UNIT_LIST_MAX_LEN, Unit, UnitList, Width, decode_affixed,
    decode_figure, decode_list_text, decode_unit_list, encode_affixed, encode_figure,
    encode_list_text, encode_unit_list,
};

const LONGEST_TEXT: usize = u8::MAX as usize;
const LONGEST_LIST: usize = u8::MAX as usize;

/// The bytes the layout bounds a figure to: a range in a measure of 255 parts
/// over 255, each an own unit with a prefix and two texts of 255 bytes.
const FIGURE_MAX_LEN: usize = 263_184;

/// The count byte of a list of one part, and of two.
const ONE_PART: u8 = 1;
const TWO_PARTS: u8 = 2;

fn three_significant() -> Digits {
    Digits::Significant(NonZeroUsize::new(3).expect("BUG: three is not zero"))
}

fn bare(value: f64) -> Figure {
    Figure {
        amount: Amount::Value(value),
        unit: Unit::None,
        style: Style::default(),
    }
}

fn per_many(count: usize) -> Figure {
    let per_days = (0..count).fold(
        Measure::from(Part::cldr(CldrUnit::LengthMeter)),
        |measure, _| measure.per(Part::cldr(CldrUnit::DurationDay)),
    );
    Figure {
        unit: Unit::Measure(per_days),
        ..bare(1.0)
    }
}

/// Figures that between them hold every variant and field the layout has.
fn figures() -> Vec<Figure> {
    let hashrate =
        Measure::from(Part::own("H", CldrUnit::DigitalBit).prefixed(Prefix::Decimal(12)))
            .per(Part::cldr(CldrUnit::DurationSecond));
    let energy = Measure::from(Part::cldr(CldrUnit::PowerWatt).prefixed(Prefix::Decimal(3)))
        .times(Part::cldr(CldrUnit::DurationHour));
    vec![
        bare(-1_234.5),
        Figure {
            amount: Amount::Range {
                start: 0.25,
                end: 1e21,
            },
            unit: Unit::Measure(hashrate),
            style: Style {
                digits: three_significant(),
                width: Width::Narrow,
                sign: Sign::Always,
            },
        },
        Figure {
            unit: Unit::Measure(energy),
            style: Style {
                digits: Digits::Decimals(2),
                ..Style::default()
            },
            ..bare(42.0)
        },
        Figure {
            unit: Unit::Measure(
                Measure::from(
                    Part::cldr(CldrUnit::LengthMeter)
                        .squared()
                        .prefixed(Prefix::Decimal(-3)),
                )
                .per(Part::cldr(CldrUnit::LengthMeter).cubed())
                .per(Part::own("blk", CldrUnit::DurationDay).prefixed(Prefix::Binary(1))),
            ),
            ..bare(9.0)
        },
        Figure {
            unit: Unit::Currency {
                symbol: BITCOIN.to_owned(),
            },
            ..bare(0.000_058)
        },
        Figure {
            unit: Unit::Currency {
                symbol: "x".repeat(LONGEST_TEXT),
            },
            ..bare(1.0)
        },
        per_many(LONGEST_LIST),
    ]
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

fn dollars_owed() -> Affixed {
    Affixed {
        sign: Some(Signed {
            text: shown("-"),
            at: SignAt::Figure,
        }),
        digits: "1,234.50".to_owned(),
        before: Some(affix("$", "")),
        after: None,
    }
}

fn answers() -> Vec<Affixed> {
    vec![
        dollars_owed(),
        Affixed {
            sign: None,
            digits: "21,5".to_owned(),
            before: None,
            after: Some(affix(&format!("{DEGREE}C"), NBSP)),
        },
        Affixed {
            sign: None,
            digits: "51,5".to_owned(),
            before: Some(affix("北纬", "")),
            after: Some(affix(DEGREE, "")),
        },
    ]
}

#[test]
fn a_figure_decodes_to_what_it_was_encoded_from() {
    for figure in figures() {
        let bytes = encode_figure(&figure).expect("BUG: the sample fits its lengths and counts");
        assert_eq!(decode_figure(&bytes), Some(figure));
    }
}

#[test]
fn an_answer_decodes_to_what_it_was_encoded_from() {
    for answer in answers() {
        let bytes = encode_affixed(&answer).expect("BUG: the sample fits its lengths and counts");
        assert_eq!(decode_affixed(&bytes), Some(answer));
    }
}

/// The bytes a widget built today sends, which a later host must still read as this.
#[test]
fn a_figure_keeps_its_bytes() {
    const RANGE: u8 = 1;
    const MEASURE: u8 = 1;
    const OWN: u8 = 1;
    const CLDR: u8 = 0;
    const DECIMAL: u8 = 1;
    const NO_PREFIX: u8 = 0;
    const ONE: u8 = 0;
    const SQUARE: u8 = 1;
    const SIGNIFICANT: u8 = 1;
    const NARROW: u8 = 1;
    const ALWAYS: u8 = 1;
    const MILLI: u8 = 0xfd;

    let figure = Figure {
        amount: Amount::Range {
            start: 1.0,
            end: 2.0,
        },
        unit: Unit::Measure(
            Measure::from(Part::own("H", CldrUnit::DigitalBit).prefixed(Prefix::Decimal(-3)))
                .times(Part::cldr(CldrUnit::DurationHour))
                .per(Part::cldr(CldrUnit::DurationSecond).squared()),
        ),
        style: Style {
            digits: three_significant(),
            width: Width::Narrow,
            sign: Sign::Always,
        },
    };
    let bytes = [
        &[RANGE][..],
        &1.0_f64.to_le_bytes(),
        &2.0_f64.to_le_bytes(),
        &[MEASURE],
        &[TWO_PARTS, OWN, 1],
        b"H",
        &[11],
        b"digital-bit",
        &[DECIMAL, MILLI, ONE],
        &[CLDR, 13],
        b"duration-hour",
        &[NO_PREFIX, ONE],
        &[ONE_PART, CLDR, 15],
        b"duration-second",
        &[NO_PREFIX, SQUARE],
        &[SIGNIFICANT, 3, NARROW, ALWAYS],
    ]
    .concat();

    assert_eq!(encode_figure(&figure).as_deref(), Some(bytes.as_slice()));
    assert_eq!(decode_figure(&bytes), Some(figure));
}

/// The bytes a host built today answers with, which a later widget must still read as this.
#[test]
fn an_answer_keeps_its_bytes() {
    const AHEAD_OF_THE_FIGURE: u8 = 1;
    const SOME: u8 = 1;
    const NONE: u8 = 0;

    let bytes = [
        &[SOME, 1][..],
        b"-",
        &[AHEAD_OF_THE_FIGURE, 8],
        b"1,234.50",
        &[SOME, 1],
        b"$",
        &[0, NONE],
    ]
    .concat();

    assert_eq!(
        encode_affixed(&dollars_owed()).as_deref(),
        Some(bytes.as_slice())
    );
    assert_eq!(decode_affixed(&bytes), Some(dollars_owed()));
}

#[test]
fn a_figure_cut_short_anywhere_reads_as_nothing() {
    for figure in figures() {
        let bytes = encode_figure(&figure).expect("BUG: the sample fits its lengths and counts");
        for kept in 0..bytes.len() {
            assert_eq!(
                decode_figure(&bytes[..kept]),
                None,
                "{kept} of {} bytes of {figure:?}",
                bytes.len()
            );
        }
    }
}

#[test]
fn an_answer_cut_short_anywhere_reads_as_nothing() {
    for answer in answers() {
        let bytes = encode_affixed(&answer).expect("BUG: the sample fits its lengths and counts");
        for kept in 0..bytes.len() {
            assert_eq!(
                decode_affixed(&bytes[..kept]),
                None,
                "{kept} of {} bytes of {answer:?}",
                bytes.len()
            );
        }
    }
}

#[test]
fn bytes_left_over_read_as_nothing() {
    let mut figure = encode_figure(&bare(1.0)).expect("BUG: a bare value has nothing to overflow");
    figure.push(0);
    assert_eq!(decode_figure(&figure), None);

    let mut answer =
        encode_affixed(&dollars_owed()).expect("BUG: the sample fits its lengths and counts");
    answer.push(0);
    assert_eq!(decode_affixed(&answer), None);
}

/// A value of one with `unit` and `style` as bytes written by hand.
fn one_with(unit: &[&[u8]], style: [u8; 4]) -> Vec<u8> {
    const VALUE: u8 = 0;

    let mut bytes = vec![VALUE];
    bytes.extend_from_slice(&1.0_f64.to_le_bytes());
    bytes.extend(unit.iter().copied().flatten());
    bytes.extend_from_slice(&style);
    bytes
}

const NO_UNIT: &[&[u8]] = &[&[0]];
const DEFAULT_STYLE: [u8; 4] = [0, 0, 0, 0];

#[test]
fn a_tag_this_side_does_not_know_reads_as_nothing() {
    assert_eq!(
        decode_figure(&one_with(NO_UNIT, DEFAULT_STYLE)),
        Some(bare(1.0)),
        "the bytes the cases below each change one tag of"
    );

    let unknown_amount = {
        let mut bytes = one_with(NO_UNIT, DEFAULT_STYLE);
        bytes[0] = 0xff;
        bytes
    };
    for (what, bytes) in [
        ("amount", unknown_amount),
        ("unit", one_with(&[&[0xff]], DEFAULT_STYLE)),
        ("digits", one_with(NO_UNIT, [0xff, 0, 0, 0])),
        ("width", one_with(NO_UNIT, [0, 0, 0xff, 0])),
        ("sign", one_with(NO_UNIT, [0, 0, 0, 0xff])),
    ] {
        assert_eq!(decode_figure(&bytes), None, "an unknown {what}");
    }
}

#[test]
fn no_significant_digits_read_as_nothing() {
    const SIGNIFICANT: u8 = 1;

    assert_eq!(
        decode_figure(&one_with(NO_UNIT, [SIGNIFICANT, 3, 0, 0])),
        Some(Figure {
            style: Style {
                digits: three_significant(),
                ..Style::default()
            },
            ..bare(1.0)
        })
    );
    assert_eq!(
        decode_figure(&one_with(NO_UNIT, [SIGNIFICANT, 0, 0, 0])),
        None
    );
}

#[test]
fn a_measure_of_no_part_reads_as_nothing() {
    const MEASURE: u8 = 1;
    const METER: &[&[u8]] = &[&[0, 12], b"length-meter", &[0, 0]];

    let over_nothing = [&[&[MEASURE, 1][..]], METER, &[&[0]]].concat();
    assert_eq!(
        decode_figure(&one_with(&over_nothing, DEFAULT_STYLE)),
        Some(Figure {
            unit: Unit::Measure(Part::cldr(CldrUnit::LengthMeter).into()),
            ..bare(1.0)
        })
    );

    let of_nothing = [&[&[MEASURE, 0][..]], &[&[1]], METER].concat();
    assert_eq!(decode_figure(&one_with(&of_nothing, DEFAULT_STYLE)), None);
}

#[test]
fn digits_or_an_exponent_past_their_byte_are_not_encoded() {
    let with_digits = |digits| Figure {
        style: Style {
            digits,
            ..Style::default()
        },
        ..bare(1.0)
    };
    let significant = |count| Digits::Significant(NonZeroUsize::new(count).expect("BUG: not zero"));
    let prefixed = |prefix| Figure {
        unit: Unit::Measure(Part::cldr(CldrUnit::PowerWatt).prefixed(prefix).into()),
        ..bare(1.0)
    };
    let fits = |figure: &Figure| encode_figure(figure).is_some();

    assert!(fits(&with_digits(Digits::Decimals(255))));
    assert!(!fits(&with_digits(Digits::Decimals(256))));
    assert!(fits(&with_digits(significant(255))));
    assert!(!fits(&with_digits(significant(256))));
    assert!(fits(&prefixed(Prefix::Decimal(-128))));
    assert!(!fits(&prefixed(Prefix::Decimal(-129))));
    assert!(fits(&prefixed(Prefix::Decimal(127))));
    assert!(!fits(&prefixed(Prefix::Decimal(128))));
    assert!(fits(&prefixed(Prefix::Binary(255))));
    assert!(!fits(&prefixed(Prefix::Binary(256))));
}

#[test]
fn a_unit_id_this_side_does_not_know_reads_as_nothing() {
    const MEASURE: u8 = 1;
    let in_unit = |id: &str| {
        let id_len = u8::try_from(id.len()).expect("BUG: a sample id fits its length byte");
        let unit: &[&[u8]] = &[&[MEASURE, 1, 0, id_len], id.as_bytes(), &[0, 0, 0]];
        decode_figure(&one_with(unit, DEFAULT_STYLE))
    };

    assert!(
        in_unit("length-meter").is_some(),
        "the same bytes of a known id"
    );
    assert_eq!(in_unit("length-smoot"), None, "an id CLDR does not have");
}

#[test]
fn text_longer_than_its_length_byte_is_not_encoded() {
    let too_long = "x".repeat(LONGEST_TEXT + 1);
    assert_eq!(
        encode_figure(&Figure {
            unit: Unit::Currency {
                symbol: too_long.clone(),
            },
            ..bare(1.0)
        }),
        None
    );
    assert_eq!(
        encode_affixed(&Affixed {
            digits: too_long,
            ..dollars_owed()
        }),
        None
    );
}

/// The tags and orders `a_figure_keeps_its_bytes` leaves out:
/// a currency, a binary prefix, a cube, and a width and sign that differ.
#[test]
fn a_currency_and_a_binary_prefixed_cube_keep_their_bytes() {
    const MEASURE: u8 = 1;
    const CURRENCY: u8 = 2;
    const OWN: u8 = 1;
    const CLDR: u8 = 0;
    const NO_PREFIX: u8 = 0;
    const ONE: u8 = 0;
    const BINARY: u8 = 2;
    const KIBI: u8 = 1;
    const CUBIC: u8 = 2;
    const DECIMALS: u8 = 0;
    const NARROW: u8 = 1;
    const AUTO: u8 = 0;

    let style = Style {
        digits: Digits::Decimals(2),
        width: Width::Narrow,
        sign: Sign::Auto,
    };
    let style_bytes = [DECIMALS, 2, NARROW, AUTO];
    let dollars = Figure {
        unit: Unit::Currency {
            symbol: "$".to_owned(),
        },
        style,
        ..bare(1.0)
    };
    let dollar_bytes = one_with(&[&[CURRENCY, 1], b"$"], style_bytes);
    let blocks = Figure {
        unit: Unit::Measure(
            Measure::from(
                Part::own("blk", CldrUnit::DurationDay)
                    .prefixed(Prefix::Binary(1))
                    .cubed(),
            )
            .per(Part::cldr(CldrUnit::DurationDay)),
        ),
        style,
        ..bare(1.0)
    };
    let block_bytes = one_with(
        &[
            &[MEASURE, ONE_PART, OWN, 3],
            b"blk",
            &[12],
            b"duration-day",
            &[BINARY, KIBI, CUBIC],
            &[ONE_PART, CLDR, 12],
            b"duration-day",
            &[NO_PREFIX, ONE],
        ],
        style_bytes,
    );

    for (figure, bytes) in [(dollars, dollar_bytes), (blocks, block_bytes)] {
        assert_eq!(encode_figure(&figure).as_deref(), Some(bytes.as_slice()));
        assert_eq!(decode_figure(&bytes), Some(figure));
    }
}

/// No sign and the text after the digits, which `an_answer_keeps_its_bytes` leaves out.
#[test]
fn a_trailing_unit_keeps_its_bytes() {
    const SOME: u8 = 1;
    const NONE: u8 = 0;

    let answer = Affixed {
        sign: None,
        digits: "21,5".to_owned(),
        before: None,
        after: Some(affix("km", NBSP)),
    };
    let bytes = [
        &[NONE, 4][..],
        b"21,5",
        &[NONE, SOME, 2],
        b"km",
        &[2],
        NBSP.as_bytes(),
    ]
    .concat();

    assert_eq!(encode_affixed(&answer).as_deref(), Some(bytes.as_slice()));
    assert_eq!(decode_affixed(&bytes), Some(answer));
}

#[test]
fn a_unit_around_its_number_keeps_both_texts_bytes() {
    const SOME: u8 = 1;
    const NONE: u8 = 0;

    let answer = Affixed {
        sign: None,
        digits: "5".to_owned(),
        before: Some(affix("北纬", "")),
        after: Some(affix(DEGREE, NBSP)),
    };
    let bytes = [
        &[NONE, 1][..],
        b"5",
        &[SOME, 6],
        "北纬".as_bytes(),
        &[0, SOME, 2],
        DEGREE.as_bytes(),
        &[2],
        NBSP.as_bytes(),
    ]
    .concat();

    assert_eq!(encode_affixed(&answer).as_deref(), Some(bytes.as_slice()));
    assert_eq!(decode_affixed(&bytes), Some(answer));
}

#[test]
fn a_part_with_a_tag_this_side_does_not_know_reads_as_nothing() {
    const MEASURE: u8 = 1;
    const NO_DENOMINATOR: &[u8] = &[0];

    let meter = |base: u8, prefix: u8, power: u8| {
        let unit: [&[u8]; 5] = [
            &[MEASURE, ONE_PART],
            &[base, 12],
            b"length-meter",
            &[prefix, power],
            NO_DENOMINATOR,
        ];
        decode_figure(&one_with(&unit, DEFAULT_STYLE))
    };

    assert_eq!(
        meter(0, 0, 0),
        Some(Figure {
            unit: Unit::Measure(Part::cldr(CldrUnit::LengthMeter).into()),
            ..bare(1.0)
        }),
        "the bytes the cases below each change one tag of"
    );
    assert_eq!(meter(0xff, 0, 0), None, "an unknown base");
    assert_eq!(meter(0, 0xff, 0), None, "an unknown prefix");
    assert_eq!(meter(0, 0, 0xff), None, "an unknown power");
}

#[test]
fn an_answer_with_a_tag_this_side_does_not_know_reads_as_nothing() {
    const SOME: u8 = 1;

    let minus_five = |sign: u8, sign_at: u8, before: u8, after: u8| {
        let bytes = [&[sign, 1][..], b"-", &[sign_at, 1], b"5", &[before, after]].concat();
        decode_affixed(&bytes)
    };

    assert_eq!(
        minus_five(SOME, 0, 0, 0),
        Some(Affixed {
            sign: Some(Signed {
                text: shown("-"),
                at: SignAt::Digits,
            }),
            digits: "5".to_owned(),
            before: None,
            after: None,
        }),
        "the bytes the cases below each change one tag of"
    );
    assert_eq!(
        minus_five(0xff, 0, 0, 0),
        None,
        "an unknown tag for the sign"
    );
    assert_eq!(
        minus_five(SOME, 0xff, 0, 0),
        None,
        "an unknown place for the sign"
    );
    assert_eq!(
        minus_five(SOME, 0, 0xff, 0),
        None,
        "an unknown tag for the text before"
    );
    assert_eq!(
        minus_five(SOME, 0, 0, 0xff),
        None,
        "an unknown tag for the text after"
    );
}

#[test]
fn an_empty_sign_or_unit_text_reads_as_nothing_as_only_none_stands_for_it() {
    const SOME: u8 = 1;
    const NONE: u8 = 0;
    const NO_TEXT: u8 = 0;
    const BESIDE_THE_DIGITS: u8 = 0;

    let five = |sign: &[u8], before: &[u8], after: &[u8]| {
        decode_affixed(&[sign, &[1], b"5", before, after].concat())
    };
    let empty_affix = [SOME, NO_TEXT, NO_TEXT];

    assert!(
        five(&[NONE], &[NONE], &[NONE]).is_some(),
        "the bytes the cases below each change one part of"
    );
    assert_eq!(
        five(&[SOME, NO_TEXT, BESIDE_THE_DIGITS], &[NONE], &[NONE]),
        None,
        "an empty sign"
    );
    assert_eq!(
        five(&[NONE], &empty_affix, &[NONE]),
        None,
        "an empty text before"
    );
    assert_eq!(
        five(&[NONE], &[NONE], &empty_affix),
        None,
        "an empty text after"
    );
}

#[test]
fn a_figure_that_makes_no_sense_still_decodes() {
    let backwards = Figure {
        amount: Amount::Range {
            start: f64::INFINITY,
            end: f64::NEG_INFINITY,
        },
        unit: Unit::Measure(Part::cldr(CldrUnit::LengthMeter).into()),
        style: Style::default(),
    };
    let bytes = encode_figure(&backwards).expect("BUG: the sample fits its lengths and counts");
    assert_eq!(decode_figure(&bytes), Some(backwards));

    let bytes = encode_figure(&bare(f64::NAN)).expect("BUG: a bare value has nothing to overflow");
    let Some(Figure {
        amount: Amount::Value(value),
        ..
    }) = decode_figure(&bytes)
    else {
        panic!("BUG: a value that is not a number decodes as a value");
    };
    assert!(value.is_nan(), "{value}");
}

#[test]
fn a_list_longer_than_its_count_byte_is_not_encoded() {
    assert_eq!(encode_figure(&per_many(LONGEST_LIST + 1)), None);
}

#[test]
fn the_longest_figure_is_as_long_as_the_layout_says() {
    let longest_text = "x".repeat(LONGEST_TEXT);
    let longest_unit = *CldrUnit::ALL
        .iter()
        .max_by_key(|unit| unit.id().len())
        .expect("BUG: CLDR names units");
    let longest_part = || Part::own(&longest_text, longest_unit).prefixed(Prefix::Decimal(3));
    let most_parts = (1..LONGEST_LIST).fold(Measure::from(longest_part()), |measure, _| {
        measure.times(longest_part())
    });
    let most_parts = (0..LONGEST_LIST).fold(most_parts, |measure, _| measure.per(longest_part()));
    let longest = Figure {
        amount: Amount::Range {
            start: 1.0,
            end: 2.0,
        },
        unit: Unit::Measure(most_parts),
        style: Style::default(),
    };

    let bytes = encode_figure(&longest).expect("BUG: every length and count is at its limit");
    let unit_id_shortfall = 2 * LONGEST_LIST * (LONGEST_TEXT - longest_unit.id().len());
    assert_eq!(
        bytes.len(),
        FIGURE_MAX_LEN - unit_id_shortfall,
        "the layout's longest, but for unit ids shorter than its longest text"
    );
    assert_eq!(decode_figure(&bytes), Some(longest));
}

fn unit_list(units: &[&str]) -> UnitList {
    UnitList(units.iter().map(|&unit| unit.to_owned()).collect())
}

#[test]
fn a_unit_list_is_a_count_then_each_unit_behind_its_length() {
    let units = unit_list(&["2天", "3h"]);
    let bytes = encode_unit_list(&units).expect("BUG: two short units fit");
    assert_eq!(bytes, [&[2, 4][..], "2天".as_bytes(), &[2], b"3h"].concat());
    assert_eq!(decode_unit_list(&bytes), Some(units));
}

#[test]
fn a_list_of_no_units_is_its_count() {
    let none = unit_list(&[]);
    assert_eq!(encode_unit_list(&none).as_deref(), Some(&[0][..]));
    assert_eq!(decode_unit_list(&[0]), Some(none));
}

#[test]
fn a_unit_list_cut_short_or_followed_by_more_reads_as_nothing() {
    let mut bytes = encode_unit_list(&unit_list(&["2d", "3h"])).expect("BUG: two short units fit");
    for kept in 0..bytes.len() {
        assert_eq!(decode_unit_list(&bytes[..kept]), None, "{kept} bytes");
    }
    bytes.push(0);
    assert_eq!(decode_unit_list(&bytes), None);
}

#[test]
fn the_longest_unit_list_is_as_long_as_the_layout_says() {
    let of = |units: usize, text: usize| UnitList(vec!["x".repeat(text); units]);

    let longest = encode_unit_list(&of(LONGEST_LIST, LONGEST_TEXT))
        .expect("BUG: the count and every length are at their limits");
    assert_eq!(longest.len(), UNIT_LIST_MAX_LEN);
    assert_eq!(
        decode_unit_list(&longest),
        Some(of(LONGEST_LIST, LONGEST_TEXT))
    );

    assert_eq!(encode_unit_list(&of(LONGEST_LIST + 1, 1)), None);
    assert_eq!(encode_unit_list(&of(1, LONGEST_TEXT + 1)), None);
}

fn list_text(before: &str, after: &[&str]) -> ListText {
    ListText {
        before: before.to_owned(),
        after: after.iter().map(|&text| text.to_owned()).collect(),
    }
}

#[test]
fn a_lists_text_is_what_leads_it_then_a_count_and_each_text_after_a_unit() {
    let text = list_text("", &[", ", " eta ", ""]);
    let bytes = encode_list_text(&text).expect("BUG: three short texts fit");
    assert_eq!(
        bytes,
        [&[0, 3, 2][..], b", ", &[5], b" eta ", &[0]].concat()
    );
    assert_eq!(decode_list_text(&bytes), Some(text));
}

#[test]
fn a_lists_text_cut_short_or_followed_by_more_reads_as_nothing() {
    let mut bytes = encode_list_text(&list_text("~", &[" ", ""])).expect("BUG: short texts fit");
    for kept in 0..bytes.len() {
        assert_eq!(decode_list_text(&bytes[..kept]), None, "{kept} bytes");
    }
    bytes.push(0);
    assert_eq!(decode_list_text(&bytes), None);
}

#[test]
fn a_lists_text_carries_one_after_each_unit_the_longest_list_has() {
    let of = |units: usize, text: usize| ListText {
        before: "x".repeat(text),
        after: vec!["x".repeat(text); units],
    };
    let longest = of(LONGEST_LIST, LONGEST_TEXT);
    let bytes = encode_list_text(&longest).expect("BUG: every count and length at its limit");
    assert_eq!(decode_list_text(&bytes), Some(longest));

    assert_eq!(encode_list_text(&of(LONGEST_LIST + 1, 1)), None);
    assert_eq!(encode_list_text(&of(1, LONGEST_TEXT + 1)), None);
}

#[test]
fn text_that_is_not_utf8_reads_as_nothing() {
    let mut bytes =
        encode_affixed(&dollars_owed()).expect("BUG: the sample fits its lengths and counts");
    assert_eq!(
        bytes[..3],
        [1, 1, b'-'],
        "the sign leads, tag, length then text"
    );
    bytes[2] = 0xff;
    assert_eq!(decode_affixed(&bytes), None);
}
