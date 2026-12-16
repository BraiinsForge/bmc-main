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
fn the_base_datas_currency_patterns_are_a_figures_to_use() {
    for language in [Language::EN, Language::EN_GB, Language::EN_US] {
        assert_eq!(
            currency_problem(&Data::builtin(), language),
            None,
            "{language}"
        );
    }
}

/// A store icu_pattern 0.5.1 takes, whose `{0}` lies 255 bytes into its two bytes of text:
/// `\u{200}` is key 0, its offset 255 stored as 256, `\u{1}` key 1 with no offset.
const PLACED_PAST_ITS_TEXT: &str = "\u{200}\u{1}ab";

#[test]
fn a_currency_pattern_no_figure_can_use_is_named() {
    use icu_experimental::dimension::provider::currency::essentials::PatternIndices;
    use icu_pattern::DoublePlaceholderPattern;

    let (taken, outside, signed) = (
        currency_pattern("{1}{0}"),
        currency_pattern("({1}{0})"),
        currency_pattern("{1}-{0}"),
    );
    let off_its_text = DoublePlaceholderPattern::from_ref_store(PLACED_PAST_ITS_TEXT)
        .expect("BUG: icu_pattern's own check takes this store");
    let essentials = |standard, alpha, negative, alpha_negative| CurrencyEssentials {
        patterns: zerovec::VarZeroVec::from(&[&*taken, &*outside, off_its_text, &*signed][..]),
        indices: PatternIndices {
            standard,
            standard_alpha_next_to_number: alpha,
            standard_negative: negative,
            standard_alpha_next_to_number_negative: alpha_negative,
            ..PatternIndices::default()
        },
    };
    assert_eq!(essentials_problem(&essentials(0, 0, None, None)), None);
    assert_eq!(
        essentials_problem(&essentials(0, 1, None, None)).as_deref(),
        Some("its alpha-next-to-number currency pattern: a shape no figure can place")
    );
    assert_eq!(
        essentials_problem(&essentials(4, 0, None, None)).as_deref(),
        Some("its standard currency pattern is missing")
    );
    assert_eq!(
        essentials_problem(&essentials(0, 0, Some(3), Some(3))),
        None,
        "a negative pattern carries its sign"
    );
    assert_eq!(
        essentials_problem(&essentials(3, 0, None, None)).as_deref(),
        Some("its standard currency pattern: a shape no figure can place")
    );
    assert_eq!(
        essentials_problem(&essentials(2, 0, None, None)).as_deref(),
        Some("its standard currency pattern: a placeholder off its text's character boundaries")
    );
    assert_eq!(
        essentials_problem(&essentials(0, 2, None, None)).as_deref(),
        Some(
            "its alpha-next-to-number currency pattern: \
             a placeholder off its text's character boundaries"
        )
    );
    assert_eq!(
        essentials_problem(&essentials(0, 0, Some(2), None)).as_deref(),
        Some("its negative currency pattern: a placeholder off its text's character boundaries")
    );
    assert_eq!(
        essentials_problem(&essentials(0, 0, None, Some(2))).as_deref(),
        Some(
            "its negative alpha-next-to-number currency pattern: \
             a placeholder off its text's character boundaries"
        )
    );
}

#[test]
fn money_goes_unwritten_where_a_currency_pattern_is_no_figures_to_use() {
    use icu_experimental::dimension::provider::currency::essentials::PatternIndices;

    let (taken, outside) = (currency_pattern("{1}{0}"), currency_pattern("({1}{0})"));
    let essentials = |standard| {
        DataPayload::<CurrencyEssentialsV1>::from_owned(CurrencyEssentials {
            patterns: zerovec::VarZeroVec::from(&[&*taken, &*outside][..]),
            indices: PatternIndices {
                standard,
                standard_alpha_next_to_number: 0,
                ..PatternIndices::default()
            },
        })
    };
    assert!(
        usable_currency(essentials(0)).is_some(),
        "patterns a figure can place"
    );
    assert!(
        usable_currency(essentials(1)).is_none(),
        "a standard pattern with text outside its number and currency"
    );
}

#[test]
fn a_negative_currency_pattern_no_figure_can_carry_is_named() {
    use icu_experimental::dimension::provider::currency::essentials::PatternIndices;

    // The last is Frisian's, its minus after the number.
    let (touching, spaced, trailing) = (
        currency_pattern("{1}{0}"),
        currency_pattern("{1} {0}"),
        currency_pattern("{1} {0}-"),
    );
    let essentials = |negative, alpha_negative| CurrencyEssentials {
        patterns: zerovec::VarZeroVec::from(&[&*touching, &*spaced, &*trailing][..]),
        indices: PatternIndices {
            standard: 0,
            standard_alpha_next_to_number: 1,
            standard_negative: negative,
            standard_alpha_next_to_number_negative: alpha_negative,
            ..PatternIndices::default()
        },
    };
    let problem = |essentials| crate::figures::signed_currency_problem_in(&essentials, "-");
    assert_eq!(
        problem(essentials(None, None)),
        None,
        "UTS #35's minus ahead"
    );
    assert_eq!(
        problem(essentials(Some(2), None)).as_deref(),
        Some(
            "its negative currency pattern: a shape no figure can carry, \
             so money that takes it is not written"
        )
    );
    assert_eq!(
        problem(essentials(None, Some(2))).as_deref(),
        Some(
            "its negative alpha-next-to-number currency pattern: \
             a shape no figure can carry, so money that takes it is not written"
        )
    );
}
