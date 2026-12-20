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

use icu_pattern::DoublePlaceholderPattern;

use super::super::currency_pattern;
use super::*;
use crate::figures::{
    CurrencyPlace, ShownSign, Side, currency_in, currency_placed, negative_placed,
};

fn currency(symbol: &str) -> Unit {
    Unit::Currency {
        symbol: symbol.to_owned(),
    }
}

fn place(side: Side, gap: impl Into<String>, sign_at: SignAt) -> CurrencyPlace {
    CurrencyPlace {
        side,
        gap: gap.into(),
        sign_at,
    }
}

/// The side a currency is placed on, and its gap.
fn side_and_gap(placed: Placed) -> (Side, String) {
    match (placed.before, placed.after) {
        (Some(currency), None) => (Side::Before, currency.gap),
        (None, Some(currency)) => (Side::After, currency.gap),
        sides => panic!("BUG: a currency sits on one side of the number: {sides:?}"),
    }
}

#[test]
fn a_negative_currency_pattern_places_the_sign_and_gap_as_it_writes_them() {
    let placed = |pattern: &str, minus: &str| negative_placed(&currency_pattern(pattern), minus);
    let minus = MINUS.to_string();
    let negative = |pattern: &str| placed(pattern, &minus);
    assert_eq!(
        negative("-{1}{0}"),
        Some(place(Side::Before, "", SignAt::Figure))
    );
    assert_eq!(
        negative(&format!("{{1}} {MINUS}{{0}}")),
        Some(place(Side::Before, NBSP, SignAt::Digits)),
        "the gap stays, the language's own minus leaves it"
    );
    assert_eq!(
        negative("{1} -{0}"),
        Some(place(Side::Before, NBSP, SignAt::Digits)),
        "a plain minus is the sign too, where the language writes another"
    );
    assert_eq!(
        negative(&format!("{{0}}{LRM}{NBSP}{{1}}")),
        Some(place(Side::After, format!("{LRM}{NBSP}"), SignAt::Digits)),
        "the gap keeps its direction marks, as the positive pattern's does"
    );
    assert_eq!(
        placed(
            &format!("{{1}} {LRM}{MINUS}{{0}}"),
            &format!("{LRM}{MINUS}")
        ),
        Some(place(Side::Before, NBSP, SignAt::Digits)),
        "Persian's minus, marked for direction, leaves the gap whole, marks and all"
    );
    assert_eq!(
        placed(&format!("{{1}} {MINUS}{{0}}"), &format!("{LRM}{MINUS}")),
        Some(place(Side::Before, NBSP, SignAt::Digits)),
        "the same minus without its mark is still the sign"
    );
    assert_eq!(
        placed(
            &format!("{RLM}{LRM}-{{0}}{NBSP}{RLM}{{1}}"),
            &format!("{LRM}-")
        ),
        Some(place(Side::After, format!("{NBSP}{RLM}"), SignAt::Figure)),
        "Hebrew's sign leads the figure past the marks ahead of it"
    );
    for pattern in ["(-{1}{0}", "- {1}{0}"] {
        assert_eq!(
            negative(pattern),
            None,
            "{pattern:?}: a sign with more beside it is a shape no figure carries"
        );
    }
    assert_eq!(
        negative("{1}- {0}"),
        None,
        "a sign by the currency, not the number, is a shape no figure carries"
    );
    assert_eq!(
        negative("{0}- {1}"),
        None,
        "nor is one after the number, ahead of a trailing currency"
    );
}
#[test]
fn a_positive_currency_pattern_is_read_only_with_its_two_parts_at_its_ends_and_no_sign() {
    assert_eq!(
        currency_placed(&currency_pattern("{0} {1}")),
        Some(place(Side::After, NBSP, SignAt::Figure))
    );
    assert_eq!(
        currency_placed(&currency_pattern("{1}{0}")),
        Some(place(Side::Before, "", SignAt::Figure))
    );
    let minus_between = format!("{{1}}{MINUS}{{0}}");
    for pattern in [
        "({1}{0})",
        "{0}",
        "-{1}{0}",
        "{1}{0}-",
        "{0}-{1}",
        "{1} -{0}",
        "{1}+{0}",
        &minus_between,
    ] {
        assert_eq!(
            currency_placed(&currency_pattern(pattern)),
            None,
            "{pattern}"
        );
    }
}

#[test]
fn a_positive_currency_pattern_reads_past_the_marks_steering_it() {
    assert_eq!(
        currency_placed(&currency_pattern(&format!("{RLM}{{0}} {RLM}{{1}}"))),
        Some(place(Side::After, format!("{NBSP}{RLM}"), SignAt::Figure)),
        "Hebrew's currency follows the number, its gap keeping the mark"
    );
    assert_eq!(
        currency_placed(&currency_pattern(&format!("{LRM}{{1}} {{0}}"))),
        Some(place(Side::Before, NBSP, SignAt::Figure)),
        "Persian's currency leads the number"
    );
}

#[test]
fn a_currency_under_a_fixed_number_format_keeps_the_owners_digits() {
    let dollars = formatter(Language::EN_US)
        .figure(
            &figure(1_234.5, currency("$"), decimals(2)),
            NumberStyle::Fixed(NumberFormat::SpaceGroupCommaDecimal),
        )
        .expect("BUG: English has currency patterns");
    assert_eq!(dollars.to_string(), format!("$1{NBSP}234,50"));
}

#[test]
fn a_currency_sits_where_the_language_puts_one() {
    let dollars = written(Language::EN_US, &figure(-5.0, currency("$"), decimals(2)));
    assert_eq!(
        (
            dollars.before.clone(),
            dollars.sign.as_ref().map(|sign| sign.at),
            dollars.to_string()
        ),
        (
            Some(affix("$", "")),
            Some(SignAt::Figure),
            "-$5.00".to_owned()
        )
    );
}

#[test]
fn a_currencys_negative_pattern_places_its_negative_figures() {
    use icu_experimental::dimension::provider::currency::essentials::{
        CurrencyEssentials, PatternIndices,
    };

    // The standard and its negative, the alpha-next-to-number form and its negative,
    // and a negative no figure can carry.
    let patterns = ["{1}{0}", "{1}-{0}", "{1} {0}", "{1} -{0}", "{1}{0}-"].map(currency_pattern);
    let stored: Vec<&DoublePlaceholderPattern> =
        patterns.iter().map(|pattern| &**pattern).collect();
    let essentials = |negative, alpha_negative| CurrencyEssentials {
        patterns: zerovec::VarZeroVec::from(&stored[..]),
        indices: PatternIndices {
            standard: 0,
            standard_alpha_next_to_number: 2,
            standard_negative: negative,
            standard_alpha_next_to_number_negative: alpha_negative,
            ..PatternIndices::default()
        },
    };
    let placed = |essentials: &CurrencyEssentials<'_>, symbol, sign| {
        currency_in(essentials, "-", symbol, sign).map(|placed| {
            let sign_at = placed.sign_at;
            let (side, gap) = side_and_gap(placed);
            (side, gap, sign_at)
        })
    };
    let explicit = essentials(Some(1), Some(3));
    assert_eq!(
        placed(&explicit, "€", ShownSign::Minus),
        Some((Side::Before, String::new(), SignAt::Digits)),
        "the negative pattern's sign sits by the digits"
    );
    assert_eq!(
        placed(&explicit, "€", ShownSign::Plus),
        Some((Side::Before, String::new(), SignAt::Digits)),
        "a plus goes where a minus would"
    );
    assert_eq!(
        placed(&explicit, "CHF", ShownSign::Minus),
        Some((Side::Before, NBSP.to_owned(), SignAt::Digits)),
        "a currency of letters takes the alpha form's negative"
    );
    assert_eq!(
        placed(&explicit, "kr.", ShownSign::Minus),
        Some((Side::Before, String::new(), SignAt::Digits)),
        "but not one with no letter facing the number"
    );
    assert_eq!(
        placed(&essentials(Some(1), None), "CHF", ShownSign::Minus),
        Some((Side::Before, NBSP.to_owned(), SignAt::Figure)),
        "an alpha form with no negative of its own takes the minus ahead of it"
    );
    let gaps_differ = essentials(Some(1), Some(1));
    assert_eq!(
        placed(&gaps_differ, "CHF", ShownSign::Plus),
        Some((Side::Before, String::new(), SignAt::Digits)),
        "a plus takes the negative pattern whole, its gap included"
    );
    assert_eq!(
        placed(&gaps_differ, "CHF", ShownSign::None),
        Some((Side::Before, NBSP.to_owned(), SignAt::Digits)),
        "a figure showing no sign keeps the positive pattern's gap"
    );
    let unreadable = essentials(Some(4), None);
    assert_eq!(placed(&unreadable, "€", ShownSign::Minus), None);
    assert_eq!(
        placed(&unreadable, "€", ShownSign::Plus),
        None,
        "a plus has nowhere to go that the negative pattern can tell"
    );
    assert_eq!(
        placed(&unreadable, "€", ShownSign::None).map(|(side, gap, _)| (side, gap)),
        Some((Side::Before, String::new())),
        "a figure showing no sign is written all the same"
    );
}

#[test]
fn a_trailing_currency_keeps_a_gap_from_the_number_where_a_letter_starts_its_symbol() {
    use icu_experimental::dimension::provider::currency::essentials::{
        CurrencyEssentials, PatternIndices,
    };

    // Occitan's standard and alpha-next-to-number forms.
    let (touching, spaced) = (currency_pattern("{0}{1}"), currency_pattern("{0} {1}"));
    let essentials = CurrencyEssentials {
        patterns: zerovec::VarZeroVec::from(&[&*touching, &*spaced][..]),
        indices: PatternIndices {
            standard: 0,
            standard_alpha_next_to_number: 1,
            ..PatternIndices::default()
        },
    };
    let placed = |symbol| currency_in(&essentials, "-", symbol, ShownSign::None).map(side_and_gap);
    assert_eq!(placed("kr."), Some((Side::After, NBSP.to_owned())));
    assert_eq!(placed("$b"), Some((Side::After, String::new())));
}

#[test]
fn a_currency_range_is_written_only_where_neither_end_shows_a_sign() {
    let dollars = |start, end, sign| Figure {
        style: Style {
            sign,
            ..Style::default()
        },
        ..range(start, end, currency("$"))
    };
    assert_eq!(
        joined(Language::EN_US, &dollars(2.0, 4.0, Sign::Auto)),
        format!("$2{ENDASH}4")
    );
    let english = formatter(Language::EN_US);
    assert_eq!(
        english.figure(&dollars(-5.0, 3.0, Sign::Auto), NumberStyle::FollowLanguage),
        None,
        "English writes `-$5`, which a range's one currency cannot follow"
    );
    assert_eq!(
        english.figure(
            &dollars(2.0, 4.0, Sign::Always),
            NumberStyle::FollowLanguage
        ),
        None
    );
    assert_eq!(
        english.figure(
            &dollars(0.0, 4.0, Sign::Always),
            NumberStyle::FollowLanguage
        ),
        None,
        "a sign on the second end alone"
    );
}

#[test]
fn a_positive_currency_shows_its_sign_ahead_of_its_symbol_when_asked() {
    let up = written(
        Language::EN_US,
        &figure(
            5.0,
            currency("$"),
            Style {
                sign: Sign::Always,
                ..decimals(2)
            },
        ),
    );
    assert_eq!(up.to_string(), "+$5.00");
}

#[test]
fn a_currency_of_letters_keeps_a_gap_from_the_number_with_the_sign_ahead() {
    let money = |value, symbol| {
        joined(
            Language::EN_US,
            &figure(value, currency(symbol), decimals(2)),
        )
    };
    assert_eq!(money(5.0, "CHF"), format!("CHF{NBSP}5.00"));
    assert_eq!(money(-5.0, "CHF"), format!("-CHF{NBSP}5.00"));
    assert_eq!(
        money(5.0, "kr."),
        "kr.5.00",
        "no letter faces the number, though one starts the symbol"
    );
}
