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

//! A language's unit patterns, cut from CLDR by `intl cldr-units`
//! and read in place from the bytes of its pack's `units.postcard`.
//!
//! The examples are Czech, as the pinned CLDR has it.

use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use yoke::{Yoke, Yokeable};
use zerovec::ZeroVec;

mod map;
mod placement;

pub use map::{Map, Map2d};
pub use placement::{inside_end_marks, numberless, readable_currency};

/// The layout this code writes and reads.
pub const FORMAT: u16 = 2;

pub const FILE: &str = "units.postcard";

/// A plural category, as CLDR names them.
#[zerovec::make_ule(PluralULE)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[repr(u8)]
pub enum Plural {
    Zero = 0,
    One = 1,
    Two = 2,
    Few = 3,
    Many = 4,
    Other = 5,
}

/// One language's unit data, borrowed from the bytes of its `units.postcard`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Yokeable)]
pub struct Units<'data> {
    /// [`FORMAT`] for this code.
    pub format: u16,
    /// `5 °C`, `G{0}`, `{0}/h`.
    #[serde(borrow)]
    pub short: Width<'data>,
    /// The tightest form, which CLDR may make the same as short: `5 °C` in Czech too.
    #[serde(borrow)]
    pub narrow: Width<'data>,
    /// A range of two numbers: `{0}–{1}`, read as `2–4`.
    #[serde(borrow)]
    pub range: Cow<'data, str>,
    /// The plural a range takes from the plurals of its ends, as (start, end, range):
    /// Czech (one, few, few), so `1–3` reads in few's form, as `3` does.
    /// In no particular order.
    #[serde(borrow)]
    pub plural_ranges: ZeroVec<'data, (Plural, Plural, Plural)>,
    /// The plural each part of a compound takes, from `grammaticalFeatures`.
    /// Czech has no entry of its own and takes `und`'s.
    pub derivations: Derivations,
}

/// One width's patterns, keyed by CLDR's own names.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Width<'data> {
    /// `temperature-celsius` → one, few, many, other → `{0} °C`.
    /// A unit may bring `other` alone, as Czech `duration-hour` does: `{0} h`.
    /// CLDR's compass points are `coordinate-north` and its siblings,
    /// each with the degree in place of its number: `{0}° N`, Chinese `北纬{0}°`.
    #[serde(borrow)]
    pub units: Map2d<'data>,
    /// `duration-hour` → `{0}/h`, where CLDR has a unit's own form after "per".
    #[serde(borrow)]
    pub per_unit: Map<'data>,
    /// `10p9` → `G{0}`, `1024p3` → `Gi{0}`: a prefix put onto a unit's symbol.
    #[serde(borrow)]
    pub prefixes: Map<'data>,
    /// `per` → `{0}/{1}`, `times` → `{0}⋅{1}`: two units joined.
    #[serde(borrow)]
    pub compounds: Map<'data>,
    /// `power2` → other → `{0}²`, `power3` → other → `{0}³`.
    #[serde(borrow)]
    pub powers: Map2d<'data>,
}

impl Width<'_> {
    /// The first of this width's maps whose lookups could miss what it holds,
    /// then the first pattern no figure can use.
    fn check(&self, width: &'static str) -> Result<(), Refused> {
        [
            ("units", self.units.check()),
            ("per_unit", self.per_unit.check()),
            ("prefixes", self.prefixes.check()),
            ("compounds", self.compounds.check()),
            ("powers", self.powers.check()),
        ]
        .into_iter()
        .try_for_each(|(map, checked)| checked.map_err(|why| Refused::Map { width, map, why }))?;

        let refused = |map: &str, key: &str, pattern: &str, why| Refused::Pattern {
            at: format!("{width}.{map}.{key}"),
            pattern: pattern.to_owned(),
            why,
        };
        for (unit, patterns) in self.units.rows() {
            let mut has_other = false;
            for (plural, pattern) in patterns {
                has_other |= plural == Plural::Other;
                placement::one_number(pattern)
                    .map_err(|why| refused("units", unit, pattern, why))?;
            }
            if !has_other {
                return Err(Refused::NoOther {
                    width,
                    unit: unit.to_owned(),
                });
            }
        }
        for (power, patterns) in self.powers.rows() {
            for (_, pattern) in patterns {
                placement::one_number(pattern)
                    .map_err(|why| refused("powers", power, pattern, why))?;
            }
        }
        let shapes: [(&str, &Map<'_>, placement::Shape); 3] = [
            ("per_unit", &self.per_unit, placement::one_number_one_side),
            ("prefixes", &self.prefixes, placement::one_number),
            ("compounds", &self.compounds, placement::two_numbers),
        ];
        for (map, entries, shape) in shapes {
            for (key, pattern) in entries.iter() {
                shape(pattern).map_err(|why| refused(map, key, pattern, why))?;
            }
        }
        Ok(())
    }
}

/// For each structure, the plural each of its two parts takes.
///
/// `und`'s, which Czech takes: in `5 km/h` the kilometres take the count's plural
/// and the hour is singular, `[Compound, Fixed(One)]`; in `5 kW⋅h`, `5 m²` and `5 GHz`
/// the first part is singular and the last carries the count, `[Fixed(One), Compound]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Derivations {
    pub per: [Derive; 2],
    pub times: [Derive; 2],
    pub power: [Derive; 2],
    pub prefix: [Derive; 2],
}

/// The plural a compound's part takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Derive {
    /// The compound's own, as the count selects it.
    Compound,
    /// Always this one, whatever the count.
    Fixed(Plural),
}

#[derive(Debug, PartialEq)]
pub enum Refused {
    Format(u16),
    Malformed(postcard::Error),
    /// Bytes left after the units.
    Trailing(usize),
    /// A map whose lookups could miss what it holds.
    Map {
        width: &'static str,
        map: &'static str,
        why: &'static str,
    },
    /// A pattern no figure can use, named where it lies: `short.units.length-meter`.
    Pattern {
        at: String,
        pattern: String,
        why: &'static str,
    },
    /// A unit without the `other` pattern every count falls back to.
    NoOther {
        width: &'static str,
        unit: String,
    },
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Format(found) => write!(f, "units format {found}, this code reads {FORMAT}"),
            Self::Malformed(error) => write!(f, "malformed: {error}"),
            Self::Trailing(left) => write!(f, "{left} bytes after the units"),
            Self::Map { width, map, why } => write!(f, "`{width}.{map}`: {why}"),
            Self::Pattern { at, pattern, why } => write!(f, "`{at}` `{pattern}`: {why}"),
            Self::NoOther { width, unit } => {
                write!(f, "`{width}.units.{unit}`: no `other` pattern")
            }
        }
    }
}

impl std::error::Error for Refused {}

impl<'data> Units<'data> {
    /// `None` where CLDR gives none.
    #[must_use]
    pub fn plural_range(&self, start: Plural, end: Plural) -> Option<Plural> {
        self.plural_ranges
            .iter()
            .find(|&(from, to, _)| from == start && to == end)
            .map(|(_, _, range)| range)
    }

    /// Borrowed from `bytes`, their maps and patterns checked.
    ///
    /// # Errors
    /// Bytes in another layout or not units at all,
    /// a map whose lookups could miss what it holds,
    /// or a pattern no figure can use.
    pub fn from_bytes(bytes: &'data [u8]) -> Result<Self, Refused> {
        let (format, _) = postcard::take_from_bytes::<u16>(bytes).map_err(Refused::Malformed)?;
        if format != FORMAT {
            return Err(Refused::Format(format));
        }
        let units: Self = match postcard::take_from_bytes(bytes).map_err(Refused::Malformed)? {
            (units, []) => units,
            (_, left) => return Err(Refused::Trailing(left.len())),
        };
        units.short.check("short")?;
        units.narrow.check("narrow")?;
        placement::two_numbers(&units.range).map_err(|why| Refused::Pattern {
            at: "range".to_owned(),
            pattern: units.range.clone().into_owned(),
            why,
        })?;
        Ok(units)
    }

    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        postcard::to_allocvec(self).expect("BUG: postcard writes to memory, which never fails")
    }
}

/// Units read in place: from a pack's bytes they keep,
/// or from bytes the binary carries, keeping none.
pub type Loaded = Yoke<Units<'static>, Option<Arc<[u8]>>>;

/// # Errors
/// As [`Units::from_bytes`].
pub fn load(bytes: Arc<[u8]>) -> Result<Loaded, Refused> {
    Yoke::try_attach_to_cart(bytes, |bytes| Units::from_bytes(bytes)).map(Yoke::wrap_cart_in_option)
}

/// Units read in place from bytes the binary carries, copying none of them.
///
/// # Errors
/// As [`Units::from_bytes`].
pub fn load_static(bytes: &'static [u8]) -> Result<Loaded, Refused> {
    Units::from_bytes(bytes).map(Yoke::new_owned)
}

#[cfg(test)]
mod tests;
