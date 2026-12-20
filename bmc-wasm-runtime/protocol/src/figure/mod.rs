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

//! A figure and its answer as they cross the boundary between a widget and its host:
//! a [`Figure`] one way, an [`Affixed`] back, and the units of one value one way,
//! the [`ListText`] that joins them back.
//!
//! Each type's newest layout is written once, in its `Wire` impl,
//! which both directions read, beside any earlier one the host
//! still speaks with older widgets.
//!
//! The primitives of `bmc_ui::wire` write it:
//! - an enum is a tag byte, then its fields;
//! - a struct is its fields in order;
//! - text is a length byte, then its UTF-8;
//! - a list is a count byte, then its items;
//! - a number is little-endian;
//! - a part's prefix is one tag for none, decimal or binary,
//!   then the exponent of a decimal or binary one;
//! - a sign is one tag for none or some, then its text and where it sits;
//! - a unit's text on one side of the digits is one tag for none or some,
//!   then the text and its gap.
//!
//! Decoding refuses a tag it does not know, bytes cut short and bytes left over,
//! so a host and an SDK built apart either agree on a figure or write none.
//!
//! It refuses what the types cannot hold as well: text that is not UTF-8,
//! no significant digits, a measure of no part, a unit id it does not know,
//! and an empty sign or unit text, which only none stands for.
//!
//! It checks the shape and not the sense: an amount that is not a number
//! and a range that runs backwards both decode, and are the formatter's to refuse.
//!
//! The layout does not grow in place.
//! A change to it bumps the protocol minor, and the host keeps reading
//! and writing the earlier layout for a widget built against an older version.

use core::num::NonZeroUsize;

pub use bmc_intl_figure::{
    Affix, Affixed, Amount, Base, CldrUnit, Digits, Figure, Joined, ListText, Measure,
    NonEmptyText, Part, Piece, Power, Prefix, Sign, SignAt, Signed, Style, Unit, Width,
};
use bmc_ui::wire::{Reader, Writer};

use crate::wire::{Text, Wire, decode, encode};

/// The longest figure the host reads,
/// far under the longest the layout carries.
///
/// It refuses a few figures the core would write:
/// scores of divisors whose text stays short enough for an answer,
/// as own symbols of one letter or none can.
///
/// No widget draws one,
/// and the cap keeps what a call reads and decodes small.
pub const FIGURE_REQUEST_MAX_LEN: usize = 4_096;

/// The bytes of the longest unit list the layout carries:
/// 255 units of 255 bytes each.
pub const UNIT_LIST_MAX_LEN: usize = 65_281;

/// The units of one value, each already written, for the host to join.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnitList(pub Vec<String>);

/// `None` for text longer than its length byte counts,
/// a list longer than its count byte,
/// or a digit count or prefix exponent past its byte.
#[must_use]
pub fn encode_figure(figure: &Figure) -> Option<Vec<u8>> {
    encode(figure)
}

#[must_use]
pub fn decode_figure(bytes: &[u8]) -> Option<Figure> {
    decode(bytes)
}

/// `None` for text longer than its length byte counts.
#[must_use]
pub fn encode_affixed(affixed: &Affixed) -> Option<Vec<u8>> {
    encode(affixed)
}

#[must_use]
pub fn decode_affixed(bytes: &[u8]) -> Option<Affixed> {
    decode(bytes)
}

/// `None` for a unit longer than its length byte counts,
/// or a list longer than its count byte.
#[must_use]
pub fn encode_unit_list(units: &UnitList) -> Option<Vec<u8>> {
    encode(units)
}

#[must_use]
pub fn decode_unit_list(bytes: &[u8]) -> Option<UnitList> {
    decode(bytes)
}

/// `None` for text longer than its length byte counts,
/// or more figures than a count byte.
#[must_use]
pub fn encode_list_text(text: &ListText) -> Option<Vec<u8>> {
    encode(text)
}

#[must_use]
pub fn decode_list_text(bytes: &[u8]) -> Option<ListText> {
    decode(bytes)
}

/// An enum without fields, as the tag byte beside each variant.
macro_rules! tagged {
    ($type:ty { $($tag:literal => $variant:path),+ $(,)? }) => {
        impl Wire for $type {
            fn put(&self, out: &mut Writer<'_>) {
                out.u8(match self {
                    $($variant => $tag,)+
                });
            }

            fn take(bytes: &mut Reader<'_>) -> Option<Self> {
                match bytes.u8().ok()? {
                    $($tag => Some($variant),)+
                    _ => None,
                }
            }
        }
    };
}

tagged!(Width { 0 => Width::Short, 1 => Width::Narrow });
tagged!(Sign { 0 => Sign::Auto, 1 => Sign::Always });
tagged!(Power { 0 => Power::One, 1 => Power::Square, 2 => Power::Cubic });
tagged!(SignAt { 0 => SignAt::Digits, 1 => SignAt::Figure });

impl Wire for UnitList {
    fn put(&self, out: &mut Writer<'_>) {
        out.count_u8(self.0.len(), "a list has more units than a byte counts");
        for unit in &self.0 {
            Text::from(unit).put(out);
        }
    }

    fn take(bytes: &mut Reader<'_>) -> Option<Self> {
        (0..bytes.u8().ok()?)
            .map(|_| Text::take(bytes).map(String::from))
            .collect::<Option<_>>()
            .map(Self)
    }
}

impl Wire for ListText {
    fn put(&self, out: &mut Writer<'_>) {
        Text::from(&self.before).put(out);
        out.count_u8(self.after.len(), "a list has more units than a byte counts");
        for text in &self.after {
            Text::from(text).put(out);
        }
    }

    fn take(bytes: &mut Reader<'_>) -> Option<Self> {
        let before = Text::take(bytes)?.into();
        let after = (0..bytes.u8().ok()?)
            .map(|_| Text::take(bytes).map(String::from))
            .collect::<Option<_>>()?;
        Some(Self { before, after })
    }
}

impl Wire for Vec<Part> {
    fn put(&self, out: &mut Writer<'_>) {
        put_parts(self, out);
    }

    fn take(bytes: &mut Reader<'_>) -> Option<Self> {
        (0..bytes.u8().ok()?).map(|_| Part::take(bytes)).collect()
    }
}

fn put_parts(parts: &[Part], out: &mut Writer<'_>) {
    out.count_u8(parts.len(), "a unit has more parts than a byte counts");
    for part in parts {
        part.put(out);
    }
}

impl Wire for Figure {
    fn put(&self, out: &mut Writer<'_>) {
        self.amount.put(out);
        self.unit.put(out);
        self.style.put(out);
    }

    fn take(bytes: &mut Reader<'_>) -> Option<Self> {
        Some(Self {
            amount: Wire::take(bytes)?,
            unit: Wire::take(bytes)?,
            style: Wire::take(bytes)?,
        })
    }
}

impl Wire for Amount {
    fn put(&self, out: &mut Writer<'_>) {
        match self {
            Self::Value(value) => {
                out.u8(0);
                out.f64(*value);
            }
            Self::Range { start, end } => {
                out.u8(1);
                out.f64(*start);
                out.f64(*end);
            }
        }
    }

    fn take(bytes: &mut Reader<'_>) -> Option<Self> {
        match bytes.u8().ok()? {
            0 => Some(Self::Value(bytes.f64().ok()?)),
            1 => Some(Self::Range {
                start: bytes.f64().ok()?,
                end: bytes.f64().ok()?,
            }),
            _ => None,
        }
    }
}

impl Wire for Unit {
    fn put(&self, out: &mut Writer<'_>) {
        match self {
            Self::None => out.u8(0),
            Self::Measure(measure) => {
                out.u8(1);
                measure.put(out);
            }
            Self::Currency { symbol } => {
                out.u8(2);
                Text::from(symbol).put(out);
            }
        }
    }

    fn take(bytes: &mut Reader<'_>) -> Option<Self> {
        match bytes.u8().ok()? {
            0 => Some(Self::None),
            1 => Some(Self::Measure(Wire::take(bytes)?)),
            2 => Some(Self::Currency {
                symbol: Text::take(bytes)?.into(),
            }),
            _ => None,
        }
    }
}

impl Wire for Measure {
    fn put(&self, out: &mut Writer<'_>) {
        put_parts(self.numerator(), out);
        put_parts(self.denominator(), out);
    }

    fn take(bytes: &mut Reader<'_>) -> Option<Self> {
        let mut times = Vec::<Part>::take(bytes)?.into_iter();
        let per = Vec::<Part>::take(bytes)?;
        // A measure has at least its first part, so none is refused.
        let first = Self::from(times.next()?);
        let measure = times.fold(first, Self::times);
        Some(per.into_iter().fold(measure, Self::per))
    }
}

impl Wire for Part {
    fn put(&self, out: &mut Writer<'_>) {
        self.base.put(out);
        self.prefix.put(out);
        self.power.put(out);
    }

    fn take(bytes: &mut Reader<'_>) -> Option<Self> {
        Some(Self {
            base: Wire::take(bytes)?,
            prefix: Wire::take(bytes)?,
            power: Wire::take(bytes)?,
        })
    }
}

impl Wire for Base {
    fn put(&self, out: &mut Writer<'_>) {
        match self {
            Self::Cldr(unit) => {
                out.u8(0);
                unit.put(out);
            }
            Self::Own { symbol, like } => {
                out.u8(1);
                Text::from(symbol).put(out);
                like.put(out);
            }
        }
    }

    fn take(bytes: &mut Reader<'_>) -> Option<Self> {
        match bytes.u8().ok()? {
            0 => Some(Self::Cldr(Wire::take(bytes)?)),
            1 => Some(Self::Own {
                symbol: Text::take(bytes)?.into(),
                like: Wire::take(bytes)?,
            }),
            _ => None,
        }
    }
}

/// By its CLDR id, so an id the reader does not know
/// fails the figure rather than reading as another unit.
impl Wire for CldrUnit {
    fn put(&self, out: &mut Writer<'_>) {
        Text::from(self.id()).put(out);
    }

    fn take(bytes: &mut Reader<'_>) -> Option<Self> {
        CldrUnit::from_id(&String::from(Text::take(bytes)?))
    }
}

impl Wire for Option<Prefix> {
    fn put(&self, out: &mut Writer<'_>) {
        match self {
            None => out.u8(0),
            Some(Prefix::Decimal(exponent)) => {
                out.u8(1);
                out.small_i8(*exponent, "a decimal prefix's exponent is past a byte");
            }
            Some(Prefix::Binary(exponent)) => {
                out.u8(2);
                out.count_u8(*exponent, "a binary prefix's exponent is past a byte");
            }
        }
    }

    fn take(bytes: &mut Reader<'_>) -> Option<Self> {
        match bytes.u8().ok()? {
            0 => Some(None),
            1 => Some(Some(Prefix::Decimal(bytes.i8().ok()?.into()))),
            2 => Some(Some(Prefix::Binary(bytes.u8().ok()?.into()))),
            _ => None,
        }
    }
}

impl Wire for Option<Affix> {
    fn put(&self, out: &mut Writer<'_>) {
        match self {
            None => out.u8(0),
            Some(Affix { text, gap }) => {
                out.u8(1);
                text.put(out);
                Text::from(gap).put(out);
            }
        }
    }

    fn take(bytes: &mut Reader<'_>) -> Option<Self> {
        match bytes.u8().ok()? {
            0 => Some(None),
            1 => Some(Some(Affix {
                text: Wire::take(bytes)?,
                gap: Text::take(bytes)?.into(),
            })),
            _ => None,
        }
    }
}

impl Wire for Option<Signed> {
    fn put(&self, out: &mut Writer<'_>) {
        match self {
            None => out.u8(0),
            Some(Signed { text, at }) => {
                out.u8(1);
                text.put(out);
                at.put(out);
            }
        }
    }

    fn take(bytes: &mut Reader<'_>) -> Option<Self> {
        match bytes.u8().ok()? {
            0 => Some(None),
            1 => Some(Some(Signed {
                text: Wire::take(bytes)?,
                at: Wire::take(bytes)?,
            })),
            _ => None,
        }
    }
}

impl Wire for NonEmptyText {
    fn put(&self, out: &mut Writer<'_>) {
        Text::from(self.as_str()).put(out);
    }

    fn take(bytes: &mut Reader<'_>) -> Option<Self> {
        Self::new(String::from(Text::take(bytes)?))
    }
}

impl Wire for Style {
    fn put(&self, out: &mut Writer<'_>) {
        self.digits.put(out);
        self.width.put(out);
        self.sign.put(out);
    }

    fn take(bytes: &mut Reader<'_>) -> Option<Self> {
        Some(Self {
            digits: Wire::take(bytes)?,
            width: Wire::take(bytes)?,
            sign: Wire::take(bytes)?,
        })
    }
}

impl Wire for Digits {
    fn put(&self, out: &mut Writer<'_>) {
        match self {
            Self::Decimals(count) => {
                out.u8(0);
                out.count_u8(*count, "more decimals than a byte counts");
            }
            Self::Significant(count) => {
                out.u8(1);
                out.count_u8(count.get(), "more significant digits than a byte counts");
            }
        }
    }

    fn take(bytes: &mut Reader<'_>) -> Option<Self> {
        match bytes.u8().ok()? {
            0 => Some(Self::Decimals(bytes.u8().ok()?.into())),
            1 => Some(Self::Significant(NonZeroUsize::new(
                bytes.u8().ok()?.into(),
            )?)),
            _ => None,
        }
    }
}

impl Wire for Affixed {
    fn put(&self, out: &mut Writer<'_>) {
        self.sign.put(out);
        Text::from(&self.digits).put(out);
        self.before.put(out);
        self.after.put(out);
    }

    fn take(bytes: &mut Reader<'_>) -> Option<Self> {
        Some(Self {
            sign: Wire::take(bytes)?,
            digits: Text::take(bytes)?.into(),
            before: Wire::take(bytes)?,
            after: Wire::take(bytes)?,
        })
    }
}

#[cfg(test)]
mod tests;
