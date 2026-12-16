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

use bmc_shared_utils::typography::{NARROW_NBSP, NBSP};

use super::*;

fn shown(text: &str) -> NonEmptyText {
    NonEmptyText::new(text).expect("BUG: a sample's text is never empty")
}

fn affix(text: &str, gap: &str) -> Affix {
    Affix {
        text: shown(text),
        gap: gap.to_owned(),
    }
}

fn sign(text: &str, at: SignAt) -> Signed {
    Signed {
        text: shown(text),
        at,
    }
}

#[test]
fn empty_text_is_no_text() {
    assert_eq!(NonEmptyText::new(""), None);
    assert_eq!(
        NonEmptyText::new("km").map(String::from),
        Some("km".to_owned())
    );
}

fn affixed(sign: Option<Signed>, before: Option<Affix>, after: Option<Affix>) -> Affixed {
    Affixed {
        sign,
        digits: "0.5".to_owned(),
        before,
        after,
    }
}

/// `unit` after the digits, with no gap.
fn trailed(unit: &str) -> Affixed {
    affixed(None, None, Some(affix(unit, "")))
}

fn pieces(figure: &Affixed) -> Vec<Piece<'_>> {
    figure.pieces().collect()
}

#[test]
fn a_sign_the_language_puts_ahead_of_the_figure_leads_its_unit() {
    assert_eq!(
        pieces(&affixed(
            Some(sign("-", SignAt::Figure)),
            Some(affix("₿", "")),
            None
        )),
        [Piece::Sign("-"), Piece::Unit("₿"), Piece::Digits("0.5")]
    );
}

#[test]
fn a_sign_the_language_puts_by_the_digits_follows_a_leading_unit() {
    let dutch = affixed(
        Some(sign("-", SignAt::Digits)),
        Some(affix("€", NBSP)),
        None,
    );
    assert_eq!(
        pieces(&dutch),
        [
            Piece::Unit("€"),
            Piece::Gap(NBSP),
            Piece::Sign("-"),
            Piece::Digits("0.5")
        ]
    );
}

#[test]
fn a_sign_leads_digits_a_unit_follows_wherever_the_language_puts_the_sign() {
    for sign_at in [SignAt::Digits, SignAt::Figure] {
        let figure = affixed(Some(sign("-", sign_at)), None, Some(affix("°C", NBSP)));
        assert_eq!(
            pieces(&figure),
            [
                Piece::Sign("-"),
                Piece::Digits("0.5"),
                Piece::Gap(NBSP),
                Piece::Unit("°C")
            ],
            "{sign_at:?}"
        );
    }
}

#[test]
fn a_gap_parts_a_leading_unit_from_the_digits_it_leads() {
    assert_eq!(
        pieces(&affixed(None, Some(affix("CHF", NBSP)), None)),
        [Piece::Unit("CHF"), Piece::Gap(NBSP), Piece::Digits("0.5")]
    );
}

#[test]
fn a_unit_after_the_digits_follows_the_gap_the_language_sets() {
    assert_eq!(
        pieces(&affixed(None, None, Some(affix("°C", NBSP)))),
        [Piece::Digits("0.5"), Piece::Gap(NBSP), Piece::Unit("°C")]
    );
}

#[test]
fn a_unit_around_the_digits_reads_on_both_sides_each_with_its_gap() {
    let beaufort = affixed(
        Some(sign("-", SignAt::Figure)),
        Some(affix("蒲福風級", NBSP)),
        Some(affix("級", NARROW_NBSP)),
    );
    assert_eq!(
        pieces(&beaufort),
        [
            Piece::Sign("-"),
            Piece::Unit("蒲福風級"),
            Piece::Gap(NBSP),
            Piece::Digits("0.5"),
            Piece::Gap(NARROW_NBSP),
            Piece::Unit("級"),
        ]
    );
}

#[test]
fn a_figure_joined_keeps_the_gap_its_language_writes() {
    assert_eq!(
        affixed(
            Some(sign("+", SignAt::Figure)),
            None,
            Some(affix("°C", NARROW_NBSP))
        )
        .to_string(),
        format!("+0.5{NARROW_NBSP}°C")
    );
}

#[test]
fn parts_times_one_another_go_over_the_line_and_parts_per_them_under_it() {
    let kilometre = Part::cldr(CldrUnit::LengthMeter).prefixed(Prefix::Decimal(3));
    let flow = Measure::from(kilometre.clone())
        .times(Part::cldr(CldrUnit::MassKilogram))
        .per(Part::cldr(CldrUnit::DurationHour));
    assert_eq!(
        (flow.numerator(), flow.denominator()),
        (
            &[kilometre, Part::cldr(CldrUnit::MassKilogram)][..],
            &[Part::cldr(CldrUnit::DurationHour)][..]
        )
    );
}

fn list_text(before: &str, after: &[&str]) -> ListText {
    ListText {
        before: before.to_owned(),
        after: after.iter().map(|text| (*text).to_owned()).collect(),
    }
}

#[test]
fn joined_figures_read_with_the_text_around_each_and_no_empty_literal() {
    let hours = trailed("h");
    let minutes = trailed("m");
    let joined = Joined::new(vec![hours, minutes], list_text("", &[" eta ", ""]))
        .expect("BUG: text after each figure");
    assert_eq!(
        joined.pieces().collect::<Vec<_>>(),
        [
            Piece::Digits("0.5"),
            Piece::Unit("h"),
            Piece::Literal(" eta "),
            Piece::Digits("0.5"),
            Piece::Unit("m"),
        ]
    );
}

#[test]
fn text_before_the_first_figure_leads_the_joined_value() {
    let joined = Joined::new(vec![trailed("h")], list_text("~", &[""]))
        .expect("BUG: text after each figure");
    assert_eq!(joined.to_string(), "~0.5h");
}

#[test]
fn figures_and_their_text_must_pair_up() {
    let hours = trailed("h");
    assert_eq!(Joined::new(vec![hours.clone()], list_text("", &[])), None);
    assert_eq!(Joined::new(vec![hours], list_text("", &["", ""])), None);
}
