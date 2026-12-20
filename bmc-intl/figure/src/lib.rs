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

//! A figure in no language, and the pieces a language writes it in.
//!
//! A caller asks with a [`Figure`]: an [`Amount`] in a [`Unit`], styled as its layout needs.
//! `bmc-intl` answers with an [`Affixed`]: the sign and where it sits,
//! the digits, and the unit's text with its gap on each side of them.
//!
//! It reads no CLDR and depends on nothing, so a widget's SDK can carry the same types.

use std::fmt;
use std::num::NonZeroUsize;

/// What to write, in what, and how the layout wants it.
#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    pub amount: Amount,
    pub unit: Unit,
    pub style: Style,
}

impl Figure {
    /// `value` in `unit` to `decimals` places, otherwise styled by default.
    #[must_use]
    pub fn new(value: f64, unit: impl Into<Unit>, decimals: usize) -> Self {
        Self {
            amount: Amount::Value(value),
            unit: unit.into(),
            style: Style {
                digits: Digits::Decimals(decimals),
                ..Style::default()
            },
        }
    }

    /// `value` with no unit, to as many digits as `digits` asks.
    #[must_use]
    pub fn number(value: f64, digits: Digits) -> Self {
        Self {
            amount: Amount::Value(value),
            unit: Unit::None,
            style: Style {
                digits,
                ..Style::default()
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Amount {
    Value(f64),
    /// Both ends in the order given, joined by the language's range pattern,
    /// or English's where its data has none, with the unit once,
    /// even where they round alike: `5–5`, as a pack's data carries no `~5` form.
    Range {
        start: f64,
        end: f64,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Unit {
    /// A bare number.
    #[default]
    None,
    Measure(Measure),
    /// A currency's symbol as the caller spells it, `$` or `BTC`,
    /// placed where the language places a currency.
    /// A rate in money is a measure of its own: hashprice is `USD` per petahash and day.
    Currency {
        symbol: String,
    },
}

impl From<Measure> for Unit {
    fn from(measure: Measure) -> Self {
        Self::Measure(measure)
    }
}

impl From<Part> for Unit {
    fn from(part: Part) -> Self {
        Self::Measure(part.into())
    }
}

/// A unit of one part or of several, times one another and per others:
/// a kilowatt-hour is kilowatt times hour, a hashrate a tera-prefixed hash per second.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Measure {
    times: Vec<Part>,
    per: Vec<Part>,
}

impl Measure {
    /// The parts multiplied, at least one.
    #[must_use]
    pub fn numerator(&self) -> &[Part] {
        &self.times
    }

    #[must_use]
    pub fn denominator(&self) -> &[Part] {
        &self.per
    }

    #[must_use]
    pub fn times(mut self, part: Part) -> Self {
        self.times.push(part);
        self
    }

    #[must_use]
    pub fn per(mut self, part: Part) -> Self {
        self.per.push(part);
        self
    }
}

impl From<Part> for Measure {
    fn from(part: Part) -> Self {
        Self {
            times: vec![part],
            per: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub base: Base,
    pub prefix: Option<Prefix>,
    pub power: Power,
}

impl Part {
    #[must_use]
    pub fn cldr(unit: CldrUnit) -> Self {
        Self::of(Base::Cldr(unit))
    }

    /// A unit CLDR does not have, spelled `symbol`
    /// and placed as the language places `like`.
    /// Its prefix is the SI letter in every language, `TH`.
    #[must_use]
    pub fn own(symbol: impl Into<String>, like: CldrUnit) -> Self {
        Self::of(Base::Own {
            symbol: symbol.into(),
            like,
        })
    }

    fn of(base: Base) -> Self {
        Self {
            base,
            prefix: None,
            power: Power::One,
        }
    }

    #[must_use]
    pub fn prefixed(self, prefix: Prefix) -> Self {
        Self {
            prefix: Some(prefix),
            ..self
        }
    }

    #[must_use]
    pub fn squared(self) -> Self {
        Self {
            power: Power::Square,
            ..self
        }
    }

    #[must_use]
    pub fn cubed(self) -> Self {
        Self {
            power: Power::Cubic,
            ..self
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Base {
    Cldr(CldrUnit),
    Own { symbol: String, like: CldrUnit },
}

/// One table gives the enum, its ids
/// and its list, so none can miss a unit.
macro_rules! cldr_units {
    ($($unit:ident => $id:literal,)+) => {
        /// A unit CLDR names, which a [`Part`] prefixes and raises
        /// and a [`Measure`] combines.
        ///
        /// Every unit English's patterns in the pinned CLDR place a number by.
        /// A host decodes a figure's unit by its id, so the set is part of the protocol
        /// and moves only with the pinned CLDR.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum CldrUnit {
            $($unit,)+
        }

        impl CldrUnit {
            pub const ALL: &[Self] = &[$(Self::$unit,)+];

            /// CLDR's id, with its category: `length-meter`.
            #[must_use]
            pub const fn id(self) -> &'static str {
                match self {
                    $(Self::$unit => $id,)+
                }
            }

            /// `None` for an id that names no unit here.
            #[must_use]
            pub fn from_id(id: &str) -> Option<Self> {
                match id {
                    $($id => Some(Self::$unit),)+
                    _ => None,
                }
            }
        }
    };
}

include!("cldr_units.rs");

/// A power of ten or of 1024, by its exponent.
/// A language may lack a prefix's pattern,
/// so a formatter refuses one it has none for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prefix {
    Decimal(isize),
    Binary(usize),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Power {
    #[default]
    One,
    Square,
    Cubic,
}

/// The layout's choices, as against the language's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub digits: Digits,
    pub width: Width,
    pub sign: Sign,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Digits {
    Decimals(usize),
    /// Significant digits, never cutting into the integer part.
    Significant(NonZeroUsize),
}

impl Default for Digits {
    fn default() -> Self {
        Self::Decimals(0)
    }
}

/// The forms of a unit taken from CLDR:
/// short, and narrow, the tightest, which may match short.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Width {
    #[default]
    Short,
    Narrow,
}

/// Whether a positive number shows its sign.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sign {
    #[default]
    Auto,
    Always,
}

/// Where the language puts the sign when the unit leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignAt {
    /// Beside the digits, as every measure has it
    /// and a currency in some languages, Dutch among them.
    Digits,
    /// Ahead of the whole figure: `-$5` in English.
    Figure,
}

/// A figure as a language writes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Affixed {
    /// `None` for a figure that shows no sign and for a range.
    pub sign: Option<Signed>,
    /// `1,234.5` without its sign,
    /// or a range's two numbers joined, each with its own: `-5 – 3`.
    pub digits: String,
    /// The unit's text ahead of the digits:
    /// `$` in `$5`, `北纬` in Chinese `北纬51.5°`.
    pub before: Option<Affix>,
    /// The unit's text after the digits:
    /// `°C` in `21.5 °C`, `°` in `北纬51.5°`.
    pub after: Option<Affix>,
}

/// The minus or plus a figure shows,
/// and where the language puts it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signed {
    pub text: NonEmptyText,
    pub at: SignAt,
}

/// A unit's text on one side of the digits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Affix {
    pub text: NonEmptyText,
    /// What the language parts the text from the digits with, empty for nothing:
    /// a no-break space, or a narrow one as French writes before `°C`,
    /// with a plain space in the language's pattern made a no-break one
    /// and the pattern's direction marks kept.
    pub gap: String,
}

/// Text a figure shows, never empty: no text is none instead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NonEmptyText(String);

impl NonEmptyText {
    /// `None` for empty text.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Option<Self> {
        let text = text.into();
        (!text.is_empty()).then_some(Self(text))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<NonEmptyText> for String {
    fn from(text: NonEmptyText) -> Self {
        text.0
    }
}

impl fmt::Display for NonEmptyText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A piece of an [`Affixed`], tagged so a layout can style each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece<'a> {
    Sign(&'a str),
    Digits(&'a str),
    Gap(&'a str),
    Unit(&'a str),
    /// What a [`Joined`] writes around and between its figures.
    Literal(&'a str),
}

impl Affixed {
    /// The pieces in the order the language reads them.
    /// An empty gap writes no piece.
    pub fn pieces(&self) -> impl Iterator<Item = Piece<'_>> {
        fn side(affix: Option<&Affix>) -> (Option<Piece<'_>>, Option<Piece<'_>>) {
            let Some(affix) = affix else {
                return (None, None);
            };
            let gap = (!affix.gap.is_empty()).then_some(Piece::Gap(&affix.gap));
            (Some(Piece::Unit(affix.text.as_str())), gap)
        }
        let sign = self
            .sign
            .as_ref()
            .map(|sign| Piece::Sign(sign.text.as_str()));
        let (before, before_gap) = side(self.before.as_ref());
        let (after, after_gap) = side(self.after.as_ref());
        let digits = Some(Piece::Digits(&self.digits));
        let ahead = match self.sign.as_ref().map(|sign| sign.at) {
            Some(SignAt::Figure) => [sign, before, before_gap],
            Some(SignAt::Digits) | None => [before, before_gap, sign],
        };
        ahead
            .into_iter()
            .chain([digits, after_gap, after])
            .flatten()
    }
}

impl<'a> Piece<'a> {
    #[must_use]
    pub fn text(self) -> &'a str {
        match self {
            Self::Sign(text)
            | Self::Digits(text)
            | Self::Gap(text)
            | Self::Unit(text)
            | Self::Literal(text) => text,
        }
    }
}

impl fmt::Display for Affixed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.pieces()
            .try_for_each(|piece| f.write_str(piece.text()))
    }
}

/// What a language writes around the parts of one value:
/// before the first, and after each, `, ` and ` and `
/// among them, mostly empty.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListText {
    pub before: String,
    pub after: Vec<String>,
}

/// The figures of one value, joined as a language joins units:
/// a duration's days, hours and minutes, or a height's feet and inches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Joined {
    figures: Vec<Affixed>,
    text: ListText,
}

impl Joined {
    /// `None` where `text` has no text after some figure,
    /// or text after one `figures` lacks.
    #[must_use]
    pub fn new(figures: Vec<Affixed>, text: ListText) -> Option<Self> {
        (figures.len() == text.after.len()).then_some(Self { figures, text })
    }

    /// The pieces in the order the language reads them,
    /// the figures' own and the text between them.
    pub fn pieces(&self) -> impl Iterator<Item = Piece<'_>> {
        fn literal(text: &str) -> Option<Piece<'_>> {
            (!text.is_empty()).then_some(Piece::Literal(text))
        }
        let figures = self.figures.iter().zip(&self.text.after);
        literal(&self.text.before)
            .into_iter()
            .chain(figures.flat_map(move |(figure, after)| figure.pieces().chain(literal(after))))
    }
}

impl fmt::Display for Joined {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.pieces()
            .try_for_each(|piece| f.write_str(piece.text()))
    }
}

#[cfg(test)]
mod tests;
