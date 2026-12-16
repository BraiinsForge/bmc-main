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

//! Dimensional quantity newtypes: each is named after its physical *dimension*,
//! stores one canonical SI value, exposes units via `from_*`/`as_*`, and renders
//! through [`crate::format`] with the operator's preferences.

#![expect(
    clippy::used_underscore_items,
    reason = "delegates to the crate's own host-boundary `_host_format_*`"
)]

use crate::fmt;
use crate::system::UnitSystem;
use crate::types::SiPrefix;
use crate::typography::{BITCOIN, DOUBLE_PRIME, PRIME};

// ── Unit-conversion factors ──────────────────────────────────────────

/// Metres per kilometre (also m/s per km/s).
const METERS_PER_KILOMETER: f64 = 1_000.0;
/// km/h per m/s.
const KMH_PER_MPS: f64 = 3.6;
const CENTIMETERS_PER_METER: f64 = 100.0;
const CENTIMETERS_PER_INCH: f64 = 2.54;
const INCHES_PER_FOOT: f64 = 12.0;
const POUNDS_PER_KILOGRAM: f64 = 2.204_622_6;
/// `°F = °C ·` this `+ `[`FREEZING_POINT_FAHRENHEIT`].
const CELSIUS_TO_FAHRENHEIT_SCALE: f64 = 9.0 / 5.0;
/// °F at 0 °C.
const FREEZING_POINT_FAHRENHEIT: f64 = 32.0;
/// Percent per unit fraction.
const PERCENT_PER_UNIT: f64 = 100.0;
/// Satoshis per bitcoin.
const SATOSHIS_PER_BITCOIN: f64 = 100_000_000.0;

/// A length, stored canonically in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Length(f64);

impl Length {
    #[must_use]
    pub const fn from_meters(meters: f64) -> Self {
        Self(meters)
    }

    #[must_use]
    pub fn from_kilometers(kilometers: f64) -> Self {
        Self(kilometers * METERS_PER_KILOMETER)
    }

    #[must_use]
    pub const fn as_meters(self) -> f64 {
        self.0
    }

    #[must_use]
    pub fn as_kilometers(self) -> f64 {
        self.0 / METERS_PER_KILOMETER
    }

    #[must_use]
    pub fn from_centimeters(centimeters: f64) -> Self {
        Self(centimeters / CENTIMETERS_PER_METER)
    }

    #[must_use]
    pub fn as_centimeters(self) -> f64 {
        self.0 * CENTIMETERS_PER_METER
    }

    /// Render as km (miles when imperial) with the operator's number format.
    #[must_use]
    pub fn format(self, decimals: u32) -> String {
        crate::format::_host_format_distance(self.as_kilometers(), decimals)
    }

    /// Render at the scale a person or an object is measured at, not the
    /// scale of a journey: centimetres, or feet and inches when imperial.
    ///
    /// Imperial ignores `decimals`, since nobody quotes a height to a
    /// fraction of an inch, and keeps a zero inch so a table column holds
    /// still.
    #[must_use]
    pub fn format_short(self, decimals: u32) -> String {
        let centimeters = self.as_centimeters();
        if crate::system::current().unit_system().unwrap_or_default() == UnitSystem::Metric {
            return fmt!(
                "{} cm",
                crate::format::_host_format_number(centimeters, decimals)
            );
        }
        let (feet, inches) = feet_and_inches(centimeters);
        fmt!(
            "{}{PRIME}{}{DOUBLE_PRIME}",
            crate::format::_host_format_number(feet, 0),
            crate::format::_host_format_number(inches, 0)
        )
    }
}

/// Whole feet and inches, the inches rounded.
///
/// Rounding can reach twelve inches, which is a foot, and `5′12″` is as
/// malformed as `10:60` — so it carries. The deckfeeder widget this came
/// from rounds without carrying, rendering a 182 cm driver as `5′12″`.
fn feet_and_inches(centimeters: f64) -> (f64, f64) {
    let total_inches = centimeters / CENTIMETERS_PER_INCH;
    let feet = (total_inches / INCHES_PER_FOOT).floor();
    let inches = (total_inches - feet * INCHES_PER_FOOT).round();
    if inches >= INCHES_PER_FOOT {
        (feet + 1.0, 0.0)
    } else {
        (feet, inches)
    }
}

/// A mass, stored canonically in kilograms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mass(f64);

impl Mass {
    #[must_use]
    pub const fn from_kilograms(kilograms: f64) -> Self {
        Self(kilograms)
    }

    #[must_use]
    pub fn from_pounds(pounds: f64) -> Self {
        Self(pounds / POUNDS_PER_KILOGRAM)
    }

    #[must_use]
    pub const fn as_kilograms(self) -> f64 {
        self.0
    }

    #[must_use]
    pub fn as_pounds(self) -> f64 {
        self.0 * POUNDS_PER_KILOGRAM
    }

    /// Render as kg (pounds when imperial) with the operator's number format.
    #[must_use]
    pub fn format(self, decimals: u32) -> String {
        let (value, unit) =
            if crate::system::current().unit_system().unwrap_or_default() == UnitSystem::Metric {
                (self.as_kilograms(), "kg")
            } else {
                (self.as_pounds(), "lbs")
            };
        fmt!(
            "{} {}",
            crate::format::_host_format_number(value, decimals),
            unit
        )
    }
}

/// A speed, stored canonically in metres per second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Speed(f64);

impl Speed {
    #[must_use]
    pub const fn from_meters_per_second(mps: f64) -> Self {
        Self(mps)
    }

    #[must_use]
    pub fn from_kilometers_per_hour(kmh: f64) -> Self {
        Self(kmh / KMH_PER_MPS)
    }

    #[must_use]
    pub const fn as_meters_per_second(self) -> f64 {
        self.0
    }

    #[must_use]
    pub fn as_kilometers_per_hour(self) -> f64 {
        self.0 * KMH_PER_MPS
    }

    #[must_use]
    pub fn as_kilometers_per_second(self) -> f64 {
        self.0 / METERS_PER_KILOMETER
    }

    /// Render as km/h (mph when imperial) with the operator's number format.
    #[must_use]
    pub fn format(self, decimals: u32) -> String {
        crate::format::_host_format_speed(self.as_kilometers_per_hour(), decimals, 0)
    }
}

/// A temperature, stored canonically in degrees Celsius.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Temperature(f64);

impl Temperature {
    #[must_use]
    pub const fn from_celsius(celsius: f64) -> Self {
        Self(celsius)
    }

    #[must_use]
    pub fn from_fahrenheit(fahrenheit: f64) -> Self {
        Self((fahrenheit - FREEZING_POINT_FAHRENHEIT) / CELSIUS_TO_FAHRENHEIT_SCALE)
    }

    #[must_use]
    pub const fn as_celsius(self) -> f64 {
        self.0
    }

    #[must_use]
    pub fn as_fahrenheit(self) -> f64 {
        self.0 * CELSIUS_TO_FAHRENHEIT_SCALE + FREEZING_POINT_FAHRENHEIT
    }

    /// Render as °C (°F when imperial), e.g. `20 °C`.
    #[must_use]
    pub fn format(self, decimals: u32) -> String {
        crate::format::_host_format_temperature(self.as_celsius(), decimals, 1)
    }

    /// Degree-only form (`20°`) for dense strips.
    #[must_use]
    pub fn format_bare(self, decimals: u32) -> String {
        crate::format::_host_format_temperature(self.as_celsius(), decimals, 0)
    }

    /// The °C number alone, for split value/unit hardware-temp strips
    /// (conventionally Celsius); [`Self::format`] is the unit-aware form.
    #[must_use]
    pub fn format_value(self, decimals: u32) -> String {
        crate::format::_host_format_number(self.as_celsius(), decimals)
    }
}

/// Electrical power, stored canonically in watts.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ElectricPower(f64);

impl ElectricPower {
    /// Unit appended by [`Self::format`].
    pub const UNIT: &'static str = "W";

    /// The prefix the value is stored at.
    pub const CANONICAL: SiPrefix = SiPrefix::One;

    #[must_use]
    pub const fn from_watts(watts: f64) -> Self {
        Self(watts)
    }

    #[must_use]
    pub const fn as_watts(self) -> f64 {
        self.0
    }

    /// `value` in watts at `prefix`, e.g. `(35_000.0, SiPrefix::Milli)`.
    #[must_use]
    pub const fn from_si(value: f64, prefix: SiPrefix) -> Self {
        Self(SiPrefix::convert(value, prefix, Self::CANONICAL))
    }

    #[must_use]
    pub const fn as_si(self, prefix: SiPrefix) -> f64 {
        SiPrefix::convert(self.0, Self::CANONICAL, prefix)
    }

    /// The number alone (no unit), for split value/unit rendering.
    #[must_use]
    pub fn format_value(self, decimals: u32) -> String {
        crate::format::_host_format_number(self.as_watts(), decimals)
    }

    /// Render with the operator's number format, e.g. `60 W`.
    #[must_use]
    pub fn format(self, decimals: u32) -> String {
        let mut s = self.format_value(decimals);
        s.push(' ');
        s.push_str(Self::UNIT);
        s
    }

    /// SI-prefixed at `sig_figs` significant digits, e.g. `13.2 kW`, so a big
    /// aggregate power stays compact.
    #[must_use]
    pub fn format_si(self, sig_figs: u32) -> String {
        crate::format::_host_format_si(self.as_watts(), sig_figs, Self::UNIT)
    }

    /// SI value and unit as split strings, for value/unit rendering.
    #[must_use]
    pub fn format_si_parts(self, sig_figs: u32) -> (String, String) {
        crate::format::_host_format_si_parts(self.as_watts(), sig_figs, Self::UNIT)
    }
}

/// Mining hashrate, stored canonically in terahashes per second.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hashrate(f64);

impl Hashrate {
    /// Unit appended by [`Self::format`].
    pub const UNIT: &'static str = "TH/s";

    /// The prefix the value is stored at.
    pub const CANONICAL: SiPrefix = SiPrefix::Tera;

    #[must_use]
    pub const fn from_terahashes_per_second(thps: f64) -> Self {
        Self(thps)
    }

    #[must_use]
    pub const fn as_terahashes_per_second(self) -> f64 {
        self.0
    }

    /// `value` in hashes per second at `prefix`, e.g. `(122_480.0, SiPrefix::Giga)`.
    #[must_use]
    pub const fn from_si(value: f64, prefix: SiPrefix) -> Self {
        Self(SiPrefix::convert(value, prefix, Self::CANONICAL))
    }

    #[must_use]
    pub const fn as_si(self, prefix: SiPrefix) -> f64 {
        SiPrefix::convert(self.0, Self::CANONICAL, prefix)
    }

    /// The number alone (no unit), for split value/unit rendering.
    #[must_use]
    pub fn format_value(self, decimals: u32) -> String {
        crate::format::_host_format_number(self.as_terahashes_per_second(), decimals)
    }

    /// Render with the operator's number format, e.g. `17.08 TH/s`.
    #[must_use]
    pub fn format(self, decimals: u32) -> String {
        let mut s = self.format_value(decimals);
        s.push(' ');
        s.push_str(Self::UNIT);
        s
    }

    /// SI-prefixed at `sig_figs` sig figs, from the H/s base so the prefix is
    /// real (`313 TH/s`, `16.5 PH/s`), never `kTH/s`.
    #[must_use]
    pub fn format_si(self, sig_figs: u32) -> String {
        crate::format::_host_format_si(self.as_si(SiPrefix::One), sig_figs, "H/s")
    }

    /// SI value and unit as split strings, for value/unit rendering.
    #[must_use]
    pub fn format_si_parts(self, sig_figs: u32) -> (String, String) {
        crate::format::_host_format_si_parts(self.as_si(SiPrefix::One), sig_figs, "H/s")
    }
}

/// Mining energy efficiency in joules per terahash. Lower is better — a cost, not a ratio.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MiningEfficiency(f64);

impl MiningEfficiency {
    /// Unit appended by [`Self::format`].
    pub const UNIT: &'static str = "J/TH";

    #[must_use]
    pub const fn from_joules_per_terahash(jth: f64) -> Self {
        Self(jth)
    }

    #[must_use]
    pub const fn as_joules_per_terahash(self) -> f64 {
        self.0
    }

    /// The number alone (no unit), for split value/unit rendering.
    #[must_use]
    pub fn format_value(self, decimals: u32) -> String {
        crate::format::_host_format_number(self.as_joules_per_terahash(), decimals)
    }

    /// Render with the operator's number format, e.g. `10.01 J/TH`.
    #[must_use]
    pub fn format(self, decimals: u32) -> String {
        let mut s = self.format_value(decimals);
        s.push(' ');
        s.push_str(Self::UNIT);
        s
    }
}

/// A dimensionless proportion, stored canonically
/// as a fraction: `Ratio(0.05)` is five percent.
///
/// Percent is the rendered unit, not the stored one,
/// so a caller can never lose track of which scale
/// a bare `f64` was in.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ratio(f64);

impl Ratio {
    /// Unit appended by [`Self::format`].
    pub const UNIT: &'static str = "%";

    #[must_use]
    pub const fn from_fraction(fraction: f64) -> Self {
        Self(fraction)
    }

    #[must_use]
    pub fn from_percent(percent: f64) -> Self {
        Self(percent / PERCENT_PER_UNIT)
    }

    #[must_use]
    pub const fn as_fraction(self) -> f64 {
        self.0
    }

    #[must_use]
    pub fn as_percent(self) -> f64 {
        self.0 * PERCENT_PER_UNIT
    }

    /// The number alone (no unit), for split value/unit rendering.
    #[must_use]
    pub fn format_value(self, decimals: u32) -> String {
        crate::format::_host_format_number(self.as_percent(), decimals)
    }

    /// Render with the operator's number format, e.g. `4.50 %`.
    #[must_use]
    pub fn format(self, decimals: u32) -> String {
        let mut s = self.format_value(decimals);
        s.push(' ');
        s.push_str(Self::UNIT);
        s
    }
}

/// An amount of bitcoin, stored canonically in BTC.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BitcoinAmount(f64);

impl BitcoinAmount {
    /// Unit appended by [`Self::format`].
    pub const UNIT: &'static str = "BTC";

    /// The currency sign leading a [`Self::format_with_sign`] rendering,
    /// the way a fiat amount wears one.
    pub const SIGN: &'static str = BITCOIN;

    /// Decimals every rendering carries.
    /// A satoshi is bitcoin's atomic unit, so a coarser rendering
    /// drops value the amount actually holds rather than tidying up
    /// a digit nobody reads — hence no per-call choice.
    pub const DECIMALS: u32 = 8;

    #[must_use]
    pub const fn from_bitcoin(btc: f64) -> Self {
        Self(btc)
    }

    #[must_use]
    pub fn from_satoshis(sats: f64) -> Self {
        Self(sats / SATOSHIS_PER_BITCOIN)
    }

    #[must_use]
    pub const fn as_bitcoin(self) -> f64 {
        self.0
    }

    #[must_use]
    pub fn as_satoshis(self) -> f64 {
        self.0 * SATOSHIS_PER_BITCOIN
    }

    /// The number alone, wearing neither unit nor sign.
    #[must_use]
    pub fn format_value(self) -> String {
        crate::format::_host_format_number(self.as_bitcoin(), Self::DECIMALS)
    }

    /// Render with the operator's number format, e.g. `0,05500000 BTC`.
    #[must_use]
    pub fn format(self) -> String {
        let mut s = self.format_value();
        s.push(' ');
        s.push_str(Self::UNIT);
        s
    }

    /// Render led by the currency sign, e.g. `₿0,05500000` — three glyphs
    /// shorter than [`Self::format`], for a column that cannot seat the unit word.
    /// A negative amount puts its minus ahead of the sign, `-₿0,05500000`,
    /// the way a fiat amount does.
    #[must_use]
    pub fn format_with_sign(self) -> String {
        let magnitude = Self::from_bitcoin(self.0.abs()).format_value();
        let mut s = String::with_capacity(1 + Self::SIGN.len() + magnitude.len());
        if self.0 < 0.0 {
            s.push('-');
        }
        s.push_str(Self::SIGN);
        s.push_str(&magnitude);
        s
    }
}

/// Mining revenue density denominated in bitcoin
/// — what one terahash per second earns in a day.
///
/// Quoted in satoshis, since a terahash-day is
/// a very small fraction of a bitcoin.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hashvalue(f64);

impl Hashvalue {
    /// Unit appended by [`Self::format`].
    pub const UNIT: &'static str = "SAT/TH/Day";

    #[must_use]
    pub const fn from_satoshis_per_terahash_day(sats: f64) -> Self {
        Self(sats)
    }

    #[must_use]
    pub fn from_bitcoin_per_terahash_day(btc: f64) -> Self {
        Self(btc * SATOSHIS_PER_BITCOIN)
    }

    #[must_use]
    pub const fn as_satoshis_per_terahash_day(self) -> f64 {
        self.0
    }

    /// The number alone (no unit), for split value/unit rendering.
    #[must_use]
    pub fn format_value(self, decimals: u32) -> String {
        crate::format::_host_format_number(self.as_satoshis_per_terahash_day(), decimals)
    }

    /// Render with the operator's number format, e.g. `70 SAT/TH/Day`.
    #[must_use]
    pub fn format(self, decimals: u32) -> String {
        let mut s = self.format_value(decimals);
        s.push(' ');
        s.push_str(Self::UNIT);
        s
    }
}

#[cfg(test)]
mod tests;
