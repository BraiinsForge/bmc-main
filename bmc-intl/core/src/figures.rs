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

//! A figure as a language writes it:
//! the digits by the owner's fixed format or the language's,
//! a unit placed by CLDR's pattern for the number's plural,
//! a currency by ICU4X's patterns, a range by CLDR's range pattern.

use std::borrow::Cow;
use std::fmt;

use bmc_intl_figure::{
    Affix, Affixed, Amount, Base, Digits, Figure, ListText, Measure, NonEmptyText, Part, Power,
    Prefix, Sign, SignAt, Signed, Style, Unit, Width,
};
use bmc_shared_utils::number_format::{NumberFormat, NumberStyle};
use bmc_shared_utils::typography::{DIRECTION_MARKS, MINUS, NBSP, is_space_or_direction_mark};
use fixed_decimal::{Decimal, FloatPrecision, SignedRoundingMode, UnsignedRoundingMode};
use icu_experimental::dimension::provider::currency::essentials::{
    CurrencyEssentials, CurrencyEssentialsV1,
};
use icu_pattern::{
    DoublePlaceholderKey, DoublePlaceholderPattern, ParserOptions, PatternItem,
    SinglePlaceholderPattern,
};
use icu_provider::{DataMarkerAttributes, DataPayload};
use writeable::{PartsWrite, Writeable};

use crate::time::QuantityFormats;
use crate::units::{self, Derive, Plural};

/// The fixed format that groups and points
/// a number as `quantities`' language does.
/// `None` when none of the four does.
///
/// An approximation, read from a seven-digit number alone.
///
/// A language whose CLDR `minimumGroupingDigits` is 2, as Spanish,
/// leaves a four-digit number ungrouped (`1234,5`),
/// where the fixed format groups it (`1.234,5`).
pub(crate) fn nearest_fixed(quantities: &QuantityFormats) -> Option<NumberFormat> {
    let mut probe = Decimal::from(123_456_789);
    probe.multiply_pow10(-2);
    fixed_writing(
        &quantities
            .grouped_digits()?
            .format(&probe)
            .write_to_string(),
    )
}

/// The fixed format that writes 1234567.89 as `written`.
/// `None` for digits other than Latin ones,
/// for groups other than of three, as Hindi's `12,34,567.89`,
/// and for separators no fixed format has, as Swiss German's `1'234'567.89`.
pub(crate) fn fixed_writing(written: &str) -> Option<NumberFormat> {
    let (group, rest) = written.strip_prefix('1')?.split_once("234")?;
    let (second_group, rest) = rest.split_once("567")?;
    let point = rest.strip_suffix("89")?;
    if group != second_group {
        return None;
    }
    let spaced = !group.is_empty() && group.chars().all(char::is_whitespace);
    match (group, point) {
        (_, ",") if spaced => Some(NumberFormat::SpaceGroupCommaDecimal),
        (_, ".") if spaced => Some(NumberFormat::SpaceGroupDotDecimal),
        (",", ".") => Some(NumberFormat::CommaGroupDotDecimal),
        (".", ",") => Some(NumberFormat::DotGroupCommaDecimal),
        _ => None,
    }
}

/// Significant digits never take more decimals than this,
/// far more than any figure on a screen shows.
const MAX_SIGNIFICANT_DECIMALS: usize = 12;

struct Signs {
    minus: Cow<'static, str>,
    plus: Cow<'static, str>,
}

static PLAIN_SIGNS: Signs = Signs {
    minus: Cow::Borrowed("-"),
    plus: Cow::Borrowed("+"),
};

/// What a language's figures share, built once on first use.
pub(crate) struct Shared {
    /// As the language writes them.
    signs: Option<Signs>,
    /// Absent where the language's data holds no currency patterns, or one a figure cannot use.
    /// The language then writes no money: English's patterns do not stand in.
    currency: Option<DataPayload<CurrencyEssentialsV1>>,
    /// Parsed as `Units::from_bytes` already checked it.
    range: Option<Box<DoublePlaceholderPattern>>,
}

impl Shared {
    pub(crate) fn of(quantities: &QuantityFormats) -> Self {
        let signs = quantities.grouped_digits().and_then(|grouped| {
            let one = grouped
                .format(&Decimal::from(1))
                .write_to_string()
                .into_owned();
            let sign_of = |signed: Decimal| {
                grouped
                    .format(&signed)
                    .write_to_string()
                    .strip_suffix(one.as_str())
                    .map(|sign| Cow::Owned(sign.to_owned()))
            };
            Some(Signs {
                minus: sign_of(Decimal::from(-1))?,
                plus: sign_of(Decimal::from(1).with_sign(fixed_decimal::Sign::Positive))?,
            })
        });
        Self {
            signs,
            currency: quantities
                .data()
                .load(quantities.language(), DataMarkerAttributes::empty())
                .ok()
                .and_then(crate::usable_currency),
            range: quantities.units().and_then(|units| {
                DoublePlaceholderPattern::try_from_str(&units.range, ParserOptions::default()).ok()
            }),
        }
    }

    /// The minus a currency's negative pattern carries, as ICU4X writes the language's into it.
    fn minus(&self) -> &str {
        &self.signs.as_ref().unwrap_or(&PLAIN_SIGNS).minus
    }
}

/// `figure` in `quantities`' language, its digits and signs by `numbers`,
/// and from `english` only an own symbol's prefix and the unit or range
/// patterns its own data lacks, a borrowed unit in English's plural.
pub(crate) fn write(
    quantities: &QuantityFormats,
    english: &QuantityFormats,
    figure: &Figure,
    numbers: NumberStyle,
) -> Option<Affixed> {
    let style = figure.style;
    match figure.amount {
        Amount::Value(value) => {
            let number = Number::of(quantities, numbers, value, style)?;
            let plural_in = |language: &QuantityFormats| language.plural(&number.rounded);
            let placed = unit(
                quantities,
                english,
                &figure.unit,
                style.width,
                &plural_in,
                number.shown,
            )?;
            Some(Affixed {
                sign: NonEmptyText::new(number.sign).map(|text| Signed {
                    text,
                    at: placed.sign_at,
                }),
                digits: number.digits,
                before: placed.before,
                after: placed.after,
            })
        }
        Amount::Range { start, end } => {
            let (start, end) = (
                Number::of(quantities, numbers, start, style)?,
                Number::of(quantities, numbers, end, style)?,
            );
            // The sign goes ahead of the currency, `-$5`,
            // where one currency for both ends has no place for each end's own.
            let signed = [&start, &end]
                .into_iter()
                .any(|number| number.shown != ShownSign::None);
            if signed && matches!(figure.unit, Unit::Currency { .. }) {
                return None;
            }
            let plural_in = |language: &QuantityFormats| {
                let end = language.plural(&end.rounded);
                language
                    .units()
                    .and_then(|units| units.plural_range(language.plural(&start.rounded), end))
                    .unwrap_or(end)
            };
            let placed = unit(
                quantities,
                english,
                &figure.unit,
                style.width,
                &plural_in,
                ShownSign::None,
            )?;
            let range = [quantities, english]
                .into_iter()
                .find_map(|language| language.figures().range.as_deref())?;
            Some(Affixed {
                sign: None,
                // A plain space in the join, as Bulgarian's `{0} – {1}`, goes no-break like a gap.
                digits: gap(&range_digits(range, &start, &end, signed)),
                before: placed.before,
                after: placed.after,
            })
        }
    }
}

/// The sign a figure shows, which picks the currency pattern it is placed by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShownSign {
    None,
    Plus,
    Minus,
}

/// A number rounded as the style asks, written apart from its sign.
struct Number {
    sign: String,
    shown: ShownSign,
    digits: String,
    /// The number as written, whose plural each language's data reads.
    rounded: Decimal,
}

impl Number {
    fn of(
        quantities: &QuantityFormats,
        numbers: NumberStyle,
        value: f64,
        style: Style,
    ) -> Option<Self> {
        if !value.is_finite() {
            return None;
        }
        let magnitude = value.abs();
        // `1.15`, not the binary double just below it.
        let shortest = Decimal::try_from_f64(magnitude, FloatPrecision::RoundTrip).ok()?;
        let round = |decimals: usize| -> Option<(String, Decimal)> {
            let position = i16::try_from(decimals).ok()?;
            match numbers {
                NumberStyle::Fixed(format) => {
                    let digits = format.format_number(magnitude, decimals);
                    let rounded = read_back(&digits, decimals)?;
                    Some((digits, rounded))
                }
                NumberStyle::FollowLanguage => {
                    // Half away from zero, as the fixed formats and the web's `Intl.NumberFormat` round.
                    let mut rounded = shortest.clone();
                    rounded.round_with_mode(
                        -position,
                        SignedRoundingMode::Unsigned(UnsignedRoundingMode::HalfExpand),
                    );
                    rounded.absolute.pad_end(-position);
                    let digits = quantities
                        .grouped_digits()?
                        .format(&rounded)
                        .write_to_string()
                        .into_owned();
                    Some((digits, rounded))
                }
            }
        };
        let first = decimals(style.digits, &shortest);
        let (mut digits, mut rounded) = round(first)?;
        // Rounding can carry into a new leading digit, `9.9996` to `10.00`,
        // or down to zero, either taking fewer decimals: `1e-13` reads `0.00` as zero does.
        let fewer = decimals(style.digits, &rounded);
        if fewer < first {
            (digits, rounded) = round(fewer)?;
        }
        // A figure that shows no sign needs none of the language's.
        let signs = || match numbers {
            NumberStyle::Fixed(_) => Some(&PLAIN_SIGNS),
            NumberStyle::FollowLanguage => quantities.figures().signs.as_ref(),
        };
        let zero = rounded.absolute.is_zero();
        let shown = match (value.is_sign_negative(), style.sign) {
            _ if zero => ShownSign::None,
            (true, _) => ShownSign::Minus,
            (false, Sign::Always) => ShownSign::Plus,
            (false, Sign::Auto) => ShownSign::None,
        };
        let sign = match shown {
            ShownSign::Minus => signs()?.minus.to_string(),
            ShownSign::Plus => signs()?.plus.to_string(),
            ShownSign::None => String::new(),
        };
        Some(Self {
            sign,
            shown,
            digits,
            rounded,
        })
    }

    fn signed(&self) -> String {
        format!("{}{}", self.sign, self.digits)
    }
}

/// `start` and `end` joined by the language's `range` pattern.
/// Where either shows a sign, the join is spaced on each side its pattern leaves bare:
/// for the start's as ICU spaces it, `-5 – 3`,
/// and for the end's as UTS #35 recommends, `3 – -5`, which ICU leaves as `3–-5`.
fn range_digits(
    range: &DoublePlaceholderPattern,
    start: &Number,
    end: &Number,
    signed: bool,
) -> String {
    let space = |bare: bool| if signed && bare { NBSP } else { "" };
    let (after, before) = match range.iter().collect::<Vec<_>>().as_slice() {
        [
            PatternItem::Placeholder(DoublePlaceholderKey::Place0),
            PatternItem::Literal(join),
            PatternItem::Placeholder(DoublePlaceholderKey::Place1),
        ] => (
            space(!join.starts_with(char::is_whitespace)),
            space(!join.ends_with(char::is_whitespace)),
        ),
        _ => ("", ""),
    };
    let ends = (
        format!("{}{after}", start.signed()),
        format!("{before}{}", end.signed()),
    );
    range.interpolate(ends).write_to_string().into_owned()
}

/// The number a fixed format wrote, read back for its plural:
/// its digits, the last `decimals` of them after the point.
fn read_back(written: &str, decimals: usize) -> Option<Decimal> {
    let digits: String = written.chars().filter(char::is_ascii_digit).collect();
    let point = digits.len().checked_sub(decimals)?;
    let (integer, fraction) = digits.split_at(point);
    format!("{integer}.{fraction}")
        .trim_end_matches('.')
        .parse()
        .ok()
}

/// The decimals `magnitude` is written with: as asked,
/// or enough for its significant digits, never cutting into the integer part.
fn decimals(digits: Digits, magnitude: &Decimal) -> usize {
    let significant = match digits {
        Digits::Decimals(decimals) => return decimals,
        Digits::Significant(significant) => significant,
    };
    let leading = magnitude.absolute.nonzero_magnitude_start();
    let after_leading = significant.get() - 1;
    let wanted = after_leading.saturating_add_signed(-isize::from(leading));
    wanted.min(MAX_SIGNIFICANT_DECIMALS)
}

/// Which side of the number a currency's pattern puts it on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Before,
    After,
}

/// Where a currency's pattern puts the currency and the sign.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CurrencyPlace {
    pub(crate) side: Side,
    /// Between the currency and the number,
    /// direction marks included.
    pub(crate) gap: String,
    pub(crate) sign_at: SignAt,
}

/// The text a unit or currency puts on each side of the number.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Placed {
    pub(crate) before: Option<Affix>,
    pub(crate) after: Option<Affix>,
    pub(crate) sign_at: SignAt,
}

/// `text` with its `gap`, none for no text.
fn affix(text: &str, gap: String) -> Option<Affix> {
    NonEmptyText::new(text).map(|text| Affix { text, gap })
}

impl Placed {
    fn bare() -> Self {
        Self {
            before: None,
            after: None,
            sign_at: SignAt::Digits,
        }
    }

    /// The unit's text where it is on one side of the number,
    /// as a compound joins it, empty for none.
    ///
    /// `None` for a unit written around the number,
    /// which no compound pattern has a place for.
    fn one_sided(&self) -> Option<&str> {
        match (&self.before, &self.after) {
            (None, None) => Some(""),
            (Some(affix), None) | (None, Some(affix)) => Some(affix.text.as_str()),
            (Some(_), Some(_)) => None,
        }
    }

    /// The unit's one side remade by `remake`, keeping its gap.
    /// A unit of no text becomes one after the number.
    fn remade(
        self,
        remake: impl FnOnce(&str) -> Result<String, Unwritten>,
    ) -> Result<Self, Unwritten> {
        let (before, after) = match (self.before, self.after) {
            (Some(Affix { text, gap }), None) => (affix(&remake(text.as_str())?, gap), None),
            (None, Some(Affix { text, gap })) => (None, affix(&remake(text.as_str())?, gap)),
            (None, None) => (None, affix(&remake("")?, String::new())),
            (Some(_), Some(_)) => return Err(Unwritten::Missing),
        };
        Ok(Self {
            before,
            after,
            sign_at: self.sign_at,
        })
    }
}

/// The plural the number takes in a language's data, which may be English's.
type PluralIn<'a> = dyn Fn(&QuantityFormats) -> Plural + 'a;

/// One language's patterns for a unit of several parts, by UTS #35's
/// compound units, with the plural the number takes in it.
struct Compound<'a> {
    patterns: &'a units::Width<'a>,
    /// English's, the SI letters: an own symbol takes these,
    /// not Persian's `ترا{0}` or Russian's Cyrillic `Т{0}`.
    own_prefixes: &'a units::Map<'a>,
    derivations: units::Derivations,
    count: Plural,
}

/// A pattern that puts a numerator over a divisor.
enum Over {
    /// The divisor's own: `{0}/h`.
    Own(Box<SinglePlaceholderPattern>),
    /// The language's for any two units, `{0}/{1}`, with the divisor's text.
    Joined(Box<DoublePlaceholderPattern>, String),
}

impl Over {
    fn under(&self, numerator: &str) -> String {
        match self {
            Self::Own(pattern) => pattern.interpolate_to_string([numerator]),
            Self::Joined(pattern, divisor) => {
                pattern.interpolate_to_string((numerator, divisor.as_str()))
            }
        }
    }

    /// Whether the numerator opens the pattern.
    fn numerator_leads(&self) -> bool {
        match self {
            Self::Own(pattern) => matches!(
                units::inside_end_marks(pattern.iter()).first(),
                Some(PatternItem::Placeholder(_))
            ),
            Self::Joined(pattern, _) => matches!(
                units::inside_end_marks(pattern.iter()).first(),
                Some(PatternItem::Placeholder(DoublePlaceholderKey::Place0))
            ),
        }
    }
}

fn derived(derive: Derive, count: Plural) -> Plural {
    match derive {
        Derive::Compound => count,
        Derive::Fixed(plural) => plural,
    }
}

fn counted<'a>(patterns: &'a units::Map2d<'_>, key: &str, plural: Plural) -> Option<&'a str> {
    patterns
        .get(key, plural)
        .or_else(|| patterns.get(key, Plural::Other))
}

/// The longest unit text an answer carries:
/// the wire writes it behind one length byte.
const UNIT_TEXT_MAX_LEN: usize = 255;

/// Why a language writes no compound.
enum Unwritten {
    /// It cannot compose one of the parts, which English may:
    /// its pattern is absent, or written around the number or ahead of a numerator.
    Missing,
    /// The text outgrows what an answer carries,
    /// and no part is missing: refused, not handed to English.
    TooLong,
}

/// Refused once a compound's text outgrows an answer:
/// a unit of many parts stops there,
/// not built whole only to be refused.
fn answerable(text: String) -> Result<String, Unwritten> {
    if text.len() <= UNIT_TEXT_MAX_LEN {
        Ok(text)
    } else {
        Err(Unwritten::TooLong)
    }
}

/// `text` in a one-number pattern's place for its number: `k{0}` makes `W` into `kW`.
fn wrapped(pattern: &str, text: &str) -> Option<String> {
    let pattern = SinglePlaceholderPattern::try_from_str(pattern, ParserOptions::default()).ok()?;
    Some(pattern.interpolate_to_string([text]))
}

impl<'a> Compound<'a> {
    fn of(
        language: &'a QuantityFormats,
        english: &'a QuantityFormats,
        width: Width,
        plural_in: &PluralIn<'_>,
    ) -> Option<Self> {
        let at_width = |units: &'a units::Units<'a>| match width {
            Width::Short => &units.short,
            Width::Narrow => &units.narrow,
        };
        let units = language.units()?;
        Some(Self {
            patterns: at_width(units),
            own_prefixes: &at_width(english.units()?).prefixes,
            derivations: units.derivations,
            count: plural_in(language),
        })
    }

    /// One part's text, its prefix put on before its power, with the side and gap of its unit.
    /// The power and the prefix each pass the unit the plural the language derives for it.
    fn part(&self, part: &Part, plural: Plural) -> Option<Placed> {
        let (id, own, prefixes) = match &part.base {
            Base::Cldr(unit) => (unit.id(), None, &self.patterns.prefixes),
            Base::Own { symbol, like } => (like.id(), Some(symbol), self.own_prefixes),
        };
        let mut plural = plural;
        let power = match part.power {
            Power::One => None,
            Power::Square => Some("power2"),
            Power::Cubic => Some("power3"),
        };
        let power = match power {
            Some(key) => {
                let [of_power, of_unit] =
                    self.derivations.power.map(|derive| derived(derive, plural));
                plural = of_unit;
                Some(counted(&self.patterns.powers, key, of_power)?)
            }
            None => None,
        };
        let prefix = match part.prefix {
            Some(prefix) => {
                plural = derived(self.derivations.prefix[1], plural);
                let key = match prefix {
                    Prefix::Decimal(exponent) => format!("10p{exponent}"),
                    Prefix::Binary(exponent) => format!("1024p{exponent}"),
                };
                Some(prefixes.get(&key)?)
            }
            None => None,
        };
        let placed = placed(counted(&self.patterns.units, id, plural)?)?;
        if own.is_none() && prefix.is_none() && power.is_none() {
            return Some(placed);
        }
        placed
            .remade(|unit| {
                [prefix, power]
                    .into_iter()
                    .flatten()
                    .try_fold(
                        own.map_or(unit, String::as_str).to_owned(),
                        |unit, pattern| wrapped(pattern, &unit),
                    )
                    .ok_or(Unwritten::Missing)
            })
            .ok()
    }

    /// `parts` times one another, placed as the first of them is.
    fn product(&self, parts: &[Part], plural: Plural) -> Result<Placed, Unwritten> {
        let (last, firsts) = parts.split_last().ok_or(Unwritten::Missing)?;
        if firsts.is_empty() {
            return self.part(last, plural).ok_or(Unwritten::Missing);
        }
        let [of_firsts, of_last] = self.derivations.times.map(|derive| derived(derive, plural));
        let times = self
            .patterns
            .compounds
            .get("times")
            .and_then(|times| {
                DoublePlaceholderPattern::try_from_str(times, ParserOptions::default()).ok()
            })
            .ok_or(Unwritten::Missing)?;
        let mut placed = firsts
            .iter()
            .map(|part| self.part(part, of_firsts))
            .chain([self.part(last, of_last)]);
        let first = placed.next().flatten().ok_or(Unwritten::Missing)?;
        let written = placed.by_ref().try_fold(first, |product, next| {
            let next = next.ok_or(Unwritten::Missing)?;
            let next = next.one_sided().ok_or(Unwritten::Missing)?;
            product.remade(|unit| answerable(times.interpolate_to_string((unit, next))))
        });
        match written {
            Err(Unwritten::TooLong)
                if placed.any(|next| next.as_ref().and_then(Placed::one_sided).is_none()) =>
            {
                Err(Unwritten::Missing)
            }
            written => written,
        }
    }

    /// A plain CLDR unit's own form after a per, where the language has one.
    fn over_own(&self, divisor: &Part) -> Option<Over> {
        let Part {
            base: Base::Cldr(unit),
            prefix: None,
            power: Power::One,
        } = divisor
        else {
            return None;
        };
        let own = self.patterns.per_unit.get(unit.id())?;
        SinglePlaceholderPattern::try_from_str(own, ParserOptions::default())
            .ok()
            .map(Over::Own)
    }

    fn over_joined(&self, divisor: &Part) -> Option<Over> {
        let per = self.patterns.compounds.get("per")?;
        let per = DoublePlaceholderPattern::try_from_str(per, ParserOptions::default()).ok()?;
        let plural = derived(self.derivations.per[1], self.count);
        let divisor = self.part(divisor, plural)?;
        Some(Over::Joined(per, divisor.one_sided()?.to_owned()))
    }

    /// The first of `divisor`'s patterns that opens with the numerator:
    /// its text then trails what it divides, whichever side the number is on.
    /// Kyrgyz's own form for a month, `а/{0}`, does not, and gives way to the joined one.
    fn over(&self, divisor: &Part) -> Option<Over> {
        self.over_own(divisor)
            .filter(Over::numerator_leads)
            .or_else(|| self.over_joined(divisor).filter(Over::numerator_leads))
    }

    /// The numerator's parts times one another, over each divisor in turn: `m/s`, `TH/s`.
    fn measure(&self, measure: &Measure) -> Result<Placed, Unwritten> {
        let plural = match measure.denominator() {
            [] => self.count,
            _ => derived(self.derivations.per[0], self.count),
        };
        let missing =
            |divisors: &[Part]| divisors.iter().any(|divisor| self.over(divisor).is_none());
        let numerator = match self.product(measure.numerator(), plural) {
            Err(Unwritten::TooLong) if missing(measure.denominator()) => {
                return Err(Unwritten::Missing);
            }
            numerator => numerator?,
        };
        if measure.denominator().is_empty() {
            return Ok(numerator);
        }
        let mut divisors = measure.denominator().iter();
        let written = numerator.remade(|unit| {
            divisors
                .by_ref()
                .try_fold(unit.to_owned(), |unit, divisor| {
                    answerable(self.over(divisor).ok_or(Unwritten::Missing)?.under(&unit))
                })
        });
        match written {
            Err(Unwritten::TooLong) if missing(divisors.as_slice()) => Err(Unwritten::Missing),
            written => written,
        }
    }
}

fn unit(
    quantities: &QuantityFormats,
    english: &QuantityFormats,
    unit: &Unit,
    width: Width,
    plural_in: &PluralIn<'_>,
    sign: ShownSign,
) -> Option<Placed> {
    // A unit's parts all by the language's patterns, or all by English's,
    // in English's plural, where its data lacks one of them.
    // Only an own symbol's prefix is English's in either.
    // One too long in the language is refused,
    // not swapped for a shorter English one.
    let compounds = [quantities, english]
        .into_iter()
        .filter_map(|language| Compound::of(language, english, width, plural_in));
    match unit {
        Unit::None => Some(Placed::bare()),
        Unit::Measure(measure) => compounds
            .map(|compound| compound.measure(measure))
            .find(|written| !matches!(written, Err(Unwritten::Missing)))
            .and_then(Result::ok),
        Unit::Currency { symbol } => currency(quantities, symbol, sign),
    }
}

/// The unit's text on each side of the number in a one-number pattern:
/// `{0} °C`, `%{0}`, or Chinese `北纬{0}°` around it.
/// Direction marks count as gap, as Persian writes `{0} km/h` with an LRM after the number,
/// and text of nothing but marks at either end is dropped, as the pieces carry no direction.
pub(crate) fn placed(pattern: &str) -> Option<Placed> {
    let parsed = SinglePlaceholderPattern::try_from_str(pattern, ParserOptions::default()).ok()?;
    let spacing = is_space_or_direction_mark;
    let ahead = |text: &str| {
        let unit = text.trim_end_matches(spacing);
        Some(affix(
            unit.trim_start_matches(spacing),
            gap(text.strip_prefix(unit)?),
        ))
    };
    let behind = |text: &str| {
        let unit = text.trim_start_matches(spacing);
        Some(affix(
            unit.trim_end_matches(spacing),
            gap(text.strip_suffix(unit)?),
        ))
    };
    let (before, after) = match units::inside_end_marks(parsed.iter()).as_slice() {
        [PatternItem::Placeholder(_)] => (None, None),
        [PatternItem::Placeholder(_), PatternItem::Literal(text)] => (None, behind(text)?),
        [PatternItem::Literal(text), PatternItem::Placeholder(_)] => (ahead(text)?, None),
        [
            PatternItem::Literal(before),
            PatternItem::Placeholder(_),
            PatternItem::Literal(after),
        ] => (ahead(before)?, behind(after)?),
        _ => return None,
    };
    Some(Placed {
        before,
        after,
        sign_at: SignAt::Digits,
    })
}

/// What `quantities`' language's unit list writes around `parts`,
/// each plain space in it swapped for one no line breaks at.
pub(crate) fn unit_list(
    quantities: &QuantityFormats,
    parts: &[impl AsRef<str>],
) -> Option<ListText> {
    let joined = quantities
        .unit_list()?
        .format(parts.iter().map(AsRef::as_ref));
    let mut literals = Literals::default();
    joined.write_to_parts(&mut literals).ok()?;
    let mut texts = literals.finish().into_iter().map(|literal| gap(&literal));
    let before = texts.next().unwrap_or_default();
    Some(ListText {
        before,
        after: texts.collect(),
    })
}

/// The text a list writes outside its elements,
/// one literal before each element and one after the last.
#[derive(Default)]
struct Literals {
    done: Vec<String>,
    current: String,
    in_element: bool,
}

impl Literals {
    fn finish(mut self) -> Vec<String> {
        self.done.push(self.current);
        self.done
    }
}

impl fmt::Write for Literals {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if !self.in_element {
            self.current.push_str(text);
        }
        Ok(())
    }
}

impl PartsWrite for Literals {
    type SubPartsWrite = Self;

    fn with_part(
        &mut self,
        part: writeable::Part,
        mut write: impl FnMut(&mut Self) -> fmt::Result,
    ) -> fmt::Result {
        if part != icu_list::parts::ELEMENT {
            return write(self);
        }
        self.done.push(std::mem::take(&mut self.current));
        self.in_element = true;
        let written = write(self);
        self.in_element = false;
        written
    }
}

/// A language's spacing in a figure, each plain space swapped for one no line breaks at.
fn gap(space: &str) -> String {
    space.replace(' ', NBSP)
}

fn currency(quantities: &QuantityFormats, symbol: &str, sign: ShownSign) -> Option<Placed> {
    let shared = quantities.figures();
    currency_in(
        shared.currency.as_ref()?.get(),
        shared.minus(),
        symbol,
        sign,
    )
}

/// Why `quantities`' language leaves money showing a sign unwritten,
/// for some currencies or all, if it does.
pub(crate) fn signed_currency_problem(quantities: &QuantityFormats) -> Option<String> {
    let shared = quantities.figures();
    signed_currency_problem_in(shared.currency.as_ref()?.get(), shared.minus())
}

/// For a currency of symbols, `$`, and one of letters, `CHF`, as ICU4X picks a pattern by either.
pub(crate) fn signed_currency_problem_in(
    essentials: &CurrencyEssentials<'_>,
    minus: &str,
) -> Option<String> {
    [("$", "negative"), ("CHF", "negative alpha-next-to-number")]
        .into_iter()
        .find(|(symbol, _)| currency_in(essentials, minus, symbol, ShownSign::Minus).is_none())
        .map(|(_, name)| {
            format!(
                "its {name} currency pattern: a shape no figure can carry, \
                 so money that takes it is not written"
            )
        })
}

/// `symbol` where the language places a currency, by ICU4X's patterns and its `minus`.
/// Every index is in range, and a negative pattern of a shape no figure can carry
/// leaves figures showing a sign unwritten.
pub(crate) fn currency_in(
    essentials: &CurrencyEssentials<'_>,
    minus: &str,
    symbol: &str,
    sign: ShownSign,
) -> Option<Placed> {
    // Where the standard pattern has the currency touching the number,
    // ICU4X takes CLDR's alpha-next-to-number form, `CHF 5`,
    // for a symbol with a letter at the end that faces the number.
    let letter = |ch: Option<char>| ch.is_some_and(crate::text_case::is_letter);
    let (starts, ends) = (
        letter(symbol.chars().next()),
        letter(symbol.chars().next_back()),
    );
    let positive = currency_placed(essentials.get_positive(starts, ends))?;
    let signed = match essentials.get_negative(starts, ends) {
        None => Some(positive.clone()),
        Some(explicit) => negative_placed(explicit, minus),
    };
    let CurrencyPlace { side, gap, sign_at } = match sign {
        // UTS #35 writes a plus by the negative pattern, in the minus's place.
        ShownSign::Minus | ShownSign::Plus => signed?,
        ShownSign::None => CurrencyPlace {
            sign_at: signed.map_or(positive.sign_at, |signed| signed.sign_at),
            ..positive
        },
    };
    let currency = affix(symbol, gap);
    let (before, after) = match side {
        Side::Before => (currency, None),
        Side::After => (None, currency),
    };
    Some(Placed {
        before,
        after,
        sign_at,
    })
}

/// The currency's place in one of ICU4X's positive patterns, `{1} {0}` or `{0}{1}`,
/// read by the negative ones' rules: `None` for any other shape or one carrying a sign.
/// `sign_at` is ahead of the whole figure, where UTS #35
/// puts the minus for a language without a negative pattern.
pub(crate) fn currency_placed(pattern: &DoublePlaceholderPattern) -> Option<CurrencyPlace> {
    let signed = pattern
        .iter()
        .any(|item| matches!(item, PatternItem::Literal(text) if text.contains(['-', '+', MINUS])));
    if signed {
        return None;
    }
    Some(CurrencyPlace {
        sign_at: SignAt::Figure,
        ..negative_placed(pattern, "-")?
    })
}

/// The currency's place in ICU4X's negative pattern,
/// whose sign is the language's `minus`, or a plain `-`,
/// ahead of both or right ahead of the number: `-{1}{0}`, `{1} -{0}`.
/// `None` for a sign anywhere else, or any other shape, which a figure cannot carry.
pub(crate) fn negative_placed(
    pattern: &DoublePlaceholderPattern,
    minus: &str,
) -> Option<CurrencyPlace> {
    /// `bare` is `raw` without direction marks.
    enum Item {
        Number,
        Currency,
        Text { raw: String, bare: String },
    }

    let unmarked = |text: &str| text.replace(DIRECTION_MARKS, "");
    let minus_bare = Some(unmarked(minus))
        .filter(|bare| !bare.is_empty())
        .unwrap_or_else(|| "-".to_owned());
    let mut items: Vec<Item> = units::inside_end_marks(pattern.iter())
        .into_iter()
        .map(|item| match item {
            PatternItem::Placeholder(DoublePlaceholderKey::Place0) => Item::Number,
            PatternItem::Placeholder(DoublePlaceholderKey::Place1) => Item::Currency,
            PatternItem::Literal(text) => Item::Text {
                raw: text.to_owned(),
                bare: unmarked(text),
            },
        })
        .collect();
    let unsigned = |text: &str| text.replace(minus_bare.as_str(), "").replace('-', "");
    let sign_at = match items.first() {
        // A leading sign with more beside it, `(-` or `- `, is a shape no figure carries.
        Some(Item::Text { bare, .. }) if unsigned(bare) != *bare => {
            if !unsigned(bare).is_empty() {
                return None;
            }
            items.remove(0);
            SignAt::Figure
        }
        Some(_) | None => SignAt::Digits,
    };
    // A sign in the gap is carried only right ahead of the number,
    // as a figure writes its sign by its digits: `CHF -5`, never `CHF- 5` or `5- CHF`.
    // The gap keeps its marks, as the positive pattern's does.
    let ahead_of_number = |raw: &str, bare: &str| -> Option<String> {
        if unsigned(bare) != bare {
            let before_sign = bare
                .strip_suffix(minus_bare.as_str())
                .or_else(|| bare.strip_suffix('-'))?;
            if unsigned(before_sign) != before_sign {
                return None;
            }
        }
        // The language's minus as its data writes it, marks and all, then any left bare.
        Some(unsigned(&raw.replace(minus, "")))
    };
    let unsigned_only = |raw: &str, bare: &str| (unsigned(bare) == bare).then(|| raw.to_owned());
    let (side, between) = match items.as_slice() {
        [Item::Currency, Item::Number] => (Side::Before, String::new()),
        [Item::Currency, Item::Text { raw, bare }, Item::Number] => {
            (Side::Before, ahead_of_number(raw, bare)?)
        }
        [Item::Number, Item::Currency] => (Side::After, String::new()),
        [Item::Number, Item::Text { raw, bare }, Item::Currency] => {
            (Side::After, unsigned_only(raw, bare)?)
        }
        _ => return None,
    };
    Some(CurrencyPlace {
        side,
        gap: gap(&between),
        sign_at,
    })
}
