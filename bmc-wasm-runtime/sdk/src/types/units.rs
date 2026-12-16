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
//! stores one canonical SI value (a [`Ratio`] keeps both its scales),
//! exposes units via `from_*`/`as_*`,
//! and renders through [`crate::format`] as the device language writes it.

#![expect(
    clippy::used_underscore_items,
    reason = "delegates to the crate's own host-boundary `_host_format_*`"
)]

use core::num::NonZeroUsize;
use core::time::Duration;

use crate::figure::{CldrUnit, Digits, Figure, Measure, Part, Style, Width};
use crate::fmt;
use crate::format::{SiScaled, WrittenExt, si_scaled};
use crate::system::{TemperatureUnit, UnitSystem};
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
/// Fahrenheit degrees per Celsius degree.
const CELSIUS_TO_FAHRENHEIT_SCALE: f64 = 9.0 / 5.0;
/// °F at 0 °C.
const FREEZING_POINT_FAHRENHEIT: f64 = 32.0;
/// Percent per unit fraction.
const PERCENT_PER_UNIT: f64 = 100.0;
/// Satoshis per bitcoin.
const SATOSHIS_PER_BITCOIN: f64 = 100_000_000.0;
/// Miles per kilometre (also mph per km/h).
const MILES_PER_KILOMETER: f64 = 0.621_371_192;
const SECONDS_PER_MINUTE: u64 = 60;
const MINUTES_PER_HOUR: u64 = 60;
const HOURS_PER_DAY: u64 = 24;

fn unit_system() -> UnitSystem {
    crate::system::current().unit_system().unwrap_or_default()
}

/// `value` at the SI prefix it reads best in.
fn at_si_prefix(value: f64, sig_figs: usize) -> SiScaled {
    si_scaled(value, u32::try_from(sig_figs).unwrap_or(u32::MAX))
}

/// `value` at the SI prefix it reads best in,
/// its unit as `unit` spells it at that prefix.
fn written_si(
    value: f64,
    sig_figs: NonZeroUsize,
    unit: impl FnOnce(SiPrefix) -> Measure,
) -> Figure {
    let SiScaled {
        mantissa, prefix, ..
    } = at_si_prefix(value, sig_figs.get());
    Figure {
        style: Style {
            digits: Digits::Significant(sig_figs),
            ..Style::default()
        },
        ..Figure::new(mantissa, unit(prefix), 0)
    }
}

/// A whole `value` as tightly as the language writes it.
fn written_narrow(value: f64, unit: CldrUnit) -> Figure {
    written_whole(value, unit, Width::Narrow)
}

fn written_whole(value: f64, unit: CldrUnit, width: Width) -> Figure {
    Figure {
        style: Style {
            width,
            ..Style::default()
        },
        ..Figure::new(value, Part::cldr(unit), 0)
    }
}

/// The largest of days, hours and minutes
/// there are any of, then the next one down, at `width`.
pub(crate) fn duration_figures(duration: Duration, width: Width) -> Vec<Figure> {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a day, hour or minute count of any real duration is exact in f64"
    )]
    let counted = |&(count, unit): &(u64, CldrUnit)| written_whole(count as f64, unit, width);
    let minutes = duration.as_secs().div_euclid(SECONDS_PER_MINUTE);
    let hours = minutes.div_euclid(MINUTES_PER_HOUR);
    let parts = [
        (hours.div_euclid(HOURS_PER_DAY), CldrUnit::DurationDay),
        (hours.rem_euclid(HOURS_PER_DAY), CldrUnit::DurationHour),
        (
            minutes.rem_euclid(MINUTES_PER_HOUR),
            CldrUnit::DurationMinute,
        ),
    ];
    let largest = parts
        .iter()
        .position(|(count, _)| *count > 0)
        .unwrap_or(parts.len() - 1);
    parts.iter().skip(largest).take(2).map(counted).collect()
}

fn prefixed(part: Part, prefix: SiPrefix) -> Part {
    match prefix.figure_prefix() {
        Some(prefix) => part.prefixed(prefix),
        None => part,
    }
}

fn hash(prefix: SiPrefix) -> Part {
    prefixed(Part::own("H", CldrUnit::DigitalBit), prefix)
}

fn hashes_per_second(prefix: SiPrefix) -> Measure {
    Measure::from(hash(prefix)).per(Part::cldr(CldrUnit::DurationSecond))
}

/// The prefixed watts CLDR names whole. Chinese writes one of those `千瓦`,
/// where a prefix put before its watt reads `k瓦`.
const WHOLE_WATTS: [(SiPrefix, CldrUnit); 3] = [
    (SiPrefix::Kilo, CldrUnit::PowerKilowatt),
    (SiPrefix::Mega, CldrUnit::PowerMegawatt),
    (SiPrefix::Giga, CldrUnit::PowerGigawatt),
];

fn watt(prefix: SiPrefix) -> Measure {
    let whole = WHOLE_WATTS.iter().find(|(named, _)| *named == prefix);
    match whole {
        Some((_, unit)) => Part::cldr(*unit).into(),
        None => prefixed(Part::cldr(CldrUnit::PowerWatt), prefix).into(),
    }
}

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

    #[must_use]
    pub(crate) fn as_miles(self) -> f64 {
        self.as_kilometers() * MILES_PER_KILOMETER
    }

    /// In kilometres, or miles when imperial.
    #[must_use]
    pub fn figure(self, decimals: usize) -> Figure {
        match unit_system() {
            UnitSystem::Metric => Figure::new(
                self.as_kilometers(),
                Part::cldr(CldrUnit::LengthKilometer),
                decimals,
            ),
            UnitSystem::Imperial => {
                Figure::new(self.as_miles(), Part::cldr(CldrUnit::LengthMile), decimals)
            }
        }
    }

    /// Centimetres, or feet then inches when imperial.
    pub(crate) fn short_figures(self, decimals: usize) -> Vec<Figure> {
        let centimeters = self.as_centimeters();
        match unit_system() {
            UnitSystem::Metric => vec![Figure::new(
                centimeters,
                Part::cldr(CldrUnit::LengthCentimeter),
                decimals,
            )],
            UnitSystem::Imperial => {
                let (feet, inches) = feet_and_inches(centimeters);
                vec![
                    written_narrow(feet, CldrUnit::LengthFoot),
                    written_narrow(inches, CldrUnit::LengthInch),
                ]
            }
        }
    }

    /// The length at the scale a person or an object is measured at,
    /// as the device language writes it: `182 cm`, or `6′ 0″`
    /// when imperial, which leaves `decimals` out.
    ///
    /// `None` where the language cannot write it,
    /// as for a length that is not a number.
    #[must_use]
    pub fn format_measured(self, decimals: usize) -> Option<String> {
        Some(crate::format::unit_list(&self.short_figures(decimals))?.text())
    }

    /// Render as km (miles when imperial) with the operator's number format.
    #[must_use]
    #[deprecated(note = "use `FigureExt::format_text` of `Length::figure`")]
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
    #[deprecated(note = "use `Length::format_measured`")]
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

    /// In kilograms, or pounds when imperial.
    #[must_use]
    pub fn figure(self, decimals: usize) -> Figure {
        match unit_system() {
            UnitSystem::Metric => Figure::new(
                self.as_kilograms(),
                Part::cldr(CldrUnit::MassKilogram),
                decimals,
            ),
            UnitSystem::Imperial => {
                Figure::new(self.as_pounds(), Part::cldr(CldrUnit::MassPound), decimals)
            }
        }
    }

    /// Render as kg (pounds when imperial) with the operator's number format.
    #[must_use]
    #[deprecated(note = "use `FigureExt::format_text` of `Mass::figure`")]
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

    #[must_use]
    pub(crate) fn as_miles_per_hour(self) -> f64 {
        self.as_kilometers_per_hour() * MILES_PER_KILOMETER
    }

    /// In kilometres per hour, or miles per hour when imperial.
    #[must_use]
    pub fn figure(self, decimals: usize) -> Figure {
        match unit_system() {
            UnitSystem::Metric => Figure::new(
                self.as_kilometers_per_hour(),
                Part::cldr(CldrUnit::SpeedKilometerPerHour),
                decimals,
            ),
            UnitSystem::Imperial => self.figure_miles_per_hour(decimals),
        }
    }

    /// In metres per second, or miles per hour when imperial, as wind is given.
    #[must_use]
    pub fn figure_wind(self, decimals: usize) -> Figure {
        match unit_system() {
            UnitSystem::Metric => Figure::new(
                self.as_meters_per_second(),
                Part::cldr(CldrUnit::SpeedMeterPerSecond),
                decimals,
            ),
            UnitSystem::Imperial => self.figure_miles_per_hour(decimals),
        }
    }

    /// In kilometres per second whatever the owner's units, as an orbit is given.
    #[must_use]
    pub fn figure_orbital(self, decimals: usize) -> Figure {
        Figure::new(
            self.as_kilometers_per_second(),
            Measure::from(Part::cldr(CldrUnit::LengthKilometer))
                .per(Part::cldr(CldrUnit::DurationSecond)),
            decimals,
        )
    }

    fn figure_miles_per_hour(self, decimals: usize) -> Figure {
        Figure::new(
            self.as_miles_per_hour(),
            Part::cldr(CldrUnit::SpeedMilePerHour),
            decimals,
        )
    }

    /// Render as km/h (mph when imperial) with the operator's number format.
    #[must_use]
    #[deprecated(note = "use `FigureExt::format_text` of `Speed::figure`")]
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
        // Not by the rounded 1.8, which puts -7.75 °C just under its 18.05 °F.
        self.0 * 9.0 / 5.0 + FREEZING_POINT_FAHRENHEIT
    }

    fn degrees(self) -> (f64, CldrUnit) {
        match crate::system::current()
            .temperature_unit()
            .unwrap_or_default()
        {
            TemperatureUnit::Celsius => (self.as_celsius(), CldrUnit::TemperatureCelsius),
            TemperatureUnit::Fahrenheit => (self.as_fahrenheit(), CldrUnit::TemperatureFahrenheit),
        }
    }

    /// In the owner's degrees: `20°C`.
    #[must_use]
    pub fn figure(self, decimals: usize) -> Figure {
        let (degrees, unit) = self.degrees();
        Figure::new(degrees, Part::cldr(unit), decimals)
    }

    /// In the owner's degrees without their scale, for dense strips: `20°`.
    #[must_use]
    pub fn figure_bare(self, decimals: usize) -> Figure {
        let (degrees, _) = self.degrees();
        Figure::new(degrees, Part::cldr(CldrUnit::TemperatureGeneric), decimals)
    }

    /// In degrees Celsius whatever the owner's, as hardware temperatures are given.
    #[must_use]
    pub fn figure_celsius(self, decimals: usize) -> Figure {
        Figure::new(
            self.as_celsius(),
            Part::cldr(CldrUnit::TemperatureCelsius),
            decimals,
        )
    }

    /// Render as °C (°F when imperial), e.g. `20 °C`.
    #[must_use]
    #[deprecated(note = "use `FigureExt::format_text` of `Temperature::figure`")]
    pub fn format(self, decimals: u32) -> String {
        crate::format::_host_format_temperature(self.as_celsius(), decimals, 1)
    }

    /// Degree-only form (`20°`) for dense strips.
    #[must_use]
    #[deprecated(note = "use `FigureExt::format_text` of `Temperature::figure_bare`")]
    pub fn format_bare(self, decimals: u32) -> String {
        crate::format::_host_format_temperature(self.as_celsius(), decimals, 0)
    }

    /// The °C number alone, for split value/unit hardware-temp strips
    /// (conventionally Celsius); [`Self::format`] is the unit-aware form.
    #[must_use]
    #[deprecated(
        note = "use `Temperature::figure_celsius` through `FigureExt::format`, which gives its sign and digits apart from its unit"
    )]
    pub fn format_value(self, decimals: u32) -> String {
        crate::format::_host_format_number(self.as_celsius(), decimals)
    }
}

/// An angle, stored canonically in degrees.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Angle(f64);

impl Angle {
    #[must_use]
    pub const fn from_degrees(degrees: f64) -> Self {
        Self(degrees)
    }

    #[must_use]
    pub const fn as_degrees(self) -> f64 {
        self.0
    }
}

/// Electrical power, stored canonically in watts.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ElectricPower(f64);

impl ElectricPower {
    /// Unit appended by [`Self::format`].
    #[deprecated(note = "use `ElectricPower::figure`, whose unit the language writes")]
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

    #[must_use]
    pub fn figure(self, decimals: usize) -> Figure {
        Figure::new(self.as_watts(), watt(Self::CANONICAL), decimals)
    }

    /// At the prefix it reads best in: `13.2 kW`.
    #[must_use]
    pub fn figure_si(self, sig_figs: NonZeroUsize) -> Figure {
        written_si(self.as_watts(), sig_figs, watt)
    }

    /// The number alone (no unit), for split value/unit rendering.
    #[must_use]
    #[deprecated(
        note = "use `ElectricPower::figure` through `FigureExt::format`, which gives its sign and digits apart from its unit"
    )]
    pub fn format_value(self, decimals: u32) -> String {
        crate::format::_host_format_number(self.as_watts(), decimals)
    }

    /// Render with the operator's number format, e.g. `60 W`.
    #[must_use]
    #[deprecated(note = "use `FigureExt::format_text` of `ElectricPower::figure`")]
    pub fn format(self, decimals: u32) -> String {
        let mut s = self.format_value(decimals);
        s.push(' ');
        s.push_str(Self::UNIT);
        s
    }

    /// SI-prefixed at `sig_figs` significant digits, e.g. `13.2 kW`, so a big
    /// aggregate power stays compact.
    #[must_use]
    #[deprecated(note = "use `FigureExt::format_text` of `ElectricPower::figure_si`")]
    pub fn format_si(self, sig_figs: u32) -> String {
        crate::format::_host_format_si(self.as_watts(), sig_figs, Self::UNIT)
    }

    /// SI value and unit as split strings, for value/unit rendering.
    #[must_use]
    #[deprecated(
        note = "use `ElectricPower::figure_si` through `FigureExt::format`, which gives its sign and digits apart from its unit"
    )]
    pub fn format_si_parts(self, sig_figs: u32) -> (String, String) {
        crate::format::_host_format_si_parts(self.as_watts(), sig_figs, Self::UNIT)
    }
}

/// Mining hashrate, stored canonically in terahashes per second.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hashrate(f64);

impl Hashrate {
    /// Unit appended by [`Self::format`].
    #[deprecated(note = "use `Hashrate::figure`, whose unit the language writes")]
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

    /// In terahashes per second: `17.08 TH/s`.
    #[must_use]
    pub fn figure(self, decimals: usize) -> Figure {
        Figure::new(
            self.as_terahashes_per_second(),
            hashes_per_second(Self::CANONICAL),
            decimals,
        )
    }

    /// At the prefix it reads best in: `16.5 PH/s`.
    #[must_use]
    pub fn figure_si(self, sig_figs: NonZeroUsize) -> Figure {
        written_si(self.as_si(SiPrefix::One), sig_figs, hashes_per_second)
    }

    /// The prefix [`Self::figure_si`] writes in.
    #[must_use]
    pub fn si_prefix(self, sig_figs: NonZeroUsize) -> SiPrefix {
        at_si_prefix(self.as_si(SiPrefix::One), sig_figs.get()).prefix
    }

    /// The number alone (no unit), for split value/unit rendering.
    #[must_use]
    #[deprecated(
        note = "use `Hashrate::figure` through `FigureExt::format`, which gives its sign and digits apart from its unit"
    )]
    pub fn format_value(self, decimals: u32) -> String {
        crate::format::_host_format_number(self.as_terahashes_per_second(), decimals)
    }

    /// Render with the operator's number format, e.g. `17.08 TH/s`.
    #[must_use]
    #[deprecated(note = "use `FigureExt::format_text` of `Hashrate::figure`")]
    pub fn format(self, decimals: u32) -> String {
        let mut s = self.format_value(decimals);
        s.push(' ');
        s.push_str(Self::UNIT);
        s
    }

    /// SI-prefixed at `sig_figs` sig figs, from the H/s base so the prefix is
    /// real (`313 TH/s`, `16.5 PH/s`), never `kTH/s`.
    #[must_use]
    #[deprecated(note = "use `FigureExt::format_text` of `Hashrate::figure_si`")]
    pub fn format_si(self, sig_figs: u32) -> String {
        crate::format::_host_format_si(self.as_si(SiPrefix::One), sig_figs, "H/s")
    }

    /// SI value and unit as split strings, for value/unit rendering.
    #[must_use]
    #[deprecated(
        note = "use `Hashrate::figure_si` through `FigureExt::format`, which gives its sign and digits apart from its unit"
    )]
    pub fn format_si_parts(self, sig_figs: u32) -> (String, String) {
        crate::format::_host_format_si_parts(self.as_si(SiPrefix::One), sig_figs, "H/s")
    }
}

/// Mining energy efficiency in joules per terahash. Lower is better — a cost, not a ratio.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MiningEfficiency(f64);

impl MiningEfficiency {
    /// Unit appended by [`Self::format`].
    #[deprecated(note = "use `MiningEfficiency::figure`, whose unit the language writes")]
    pub const UNIT: &'static str = "J/TH";

    #[must_use]
    pub const fn from_joules_per_terahash(jth: f64) -> Self {
        Self(jth)
    }

    #[must_use]
    pub const fn as_joules_per_terahash(self) -> f64 {
        self.0
    }

    #[must_use]
    pub fn figure(self, decimals: usize) -> Figure {
        Figure::new(
            self.as_joules_per_terahash(),
            Measure::from(Part::cldr(CldrUnit::EnergyJoule)).per(hash(SiPrefix::Tera)),
            decimals,
        )
    }

    /// The number alone (no unit), for split value/unit rendering.
    #[must_use]
    #[deprecated(
        note = "use `MiningEfficiency::figure` through `FigureExt::format`, which gives its sign and digits apart from its unit"
    )]
    pub fn format_value(self, decimals: u32) -> String {
        crate::format::_host_format_number(self.as_joules_per_terahash(), decimals)
    }

    /// Render with the operator's number format, e.g. `10.01 J/TH`.
    #[must_use]
    #[deprecated(note = "use `FigureExt::format_text` of `MiningEfficiency::figure`")]
    pub fn format(self, decimals: u32) -> String {
        let mut s = self.format_value(decimals);
        s.push(' ');
        s.push_str(Self::UNIT);
        s
    }
}

/// A dimensionless proportion: five percent is a fraction of `0.05`.
///
/// The scale it was built in is kept exactly and the other derived once:
/// a round trip would bring `56.5` back as `56.499…`, which rounds to `56%`.
/// Equality takes both scales, so ratios that compare equal render alike.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ratio {
    fraction: f64,
    percent: f64,
}

impl Ratio {
    /// Unit appended by [`Self::format`].
    #[deprecated(note = "use `Ratio::figure`, whose unit the language writes")]
    pub const UNIT: &'static str = "%";

    #[must_use]
    pub const fn from_fraction(fraction: f64) -> Self {
        Self {
            fraction,
            percent: fraction * PERCENT_PER_UNIT,
        }
    }

    #[must_use]
    pub const fn from_percent(percent: f64) -> Self {
        Self {
            fraction: percent / PERCENT_PER_UNIT,
            percent,
        }
    }

    #[must_use]
    pub const fn as_fraction(self) -> f64 {
        self.fraction
    }

    #[must_use]
    pub const fn as_percent(self) -> f64 {
        self.percent
    }

    /// In percent: `4.50%`.
    #[must_use]
    pub fn figure(self, decimals: usize) -> Figure {
        Figure::new(
            self.as_percent(),
            Part::cldr(CldrUnit::ConcentrPercent),
            decimals,
        )
    }

    /// The number alone (no unit), for split value/unit rendering.
    #[must_use]
    #[deprecated(
        note = "use `Ratio::figure` through `FigureExt::format`, which gives its sign and digits apart from its unit"
    )]
    pub fn format_value(self, decimals: u32) -> String {
        crate::format::_host_format_number(self.as_percent(), decimals)
    }

    /// Render with the operator's number format, e.g. `4.50 %`.
    #[must_use]
    #[deprecated(note = "use `FigureExt::format_text` of `Ratio::figure`")]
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
    #[deprecated(note = "use `Currency::Bitcoin.code()`")]
    pub const UNIT: &'static str = "BTC";

    /// The currency sign leading a [`Self::format_with_sign`] rendering,
    /// the way a fiat amount wears one.
    #[deprecated(note = "use `Currency::Bitcoin.symbol()`")]
    pub const SIGN: &'static str = BITCOIN;

    /// Decimals every rendering carries.
    /// A satoshi is bitcoin's atomic unit, so a coarser rendering
    /// drops value the amount actually holds rather than tidying up
    /// a digit nobody reads — hence no per-call choice.
    #[deprecated(note = "use `Currency::Bitcoin.decimals()`")]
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
    #[deprecated(
        note = "use `FigureExt::format` of `Money::figure` with either `CurrencyDisplay` at `Currency::Bitcoin.decimals()`, which gives its minus and digits apart from its currency"
    )]
    pub fn format_value(self) -> String {
        crate::format::_host_format_number(self.as_bitcoin(), Self::DECIMALS)
    }

    /// Render with the operator's number format, e.g. `0,05500000 BTC`.
    #[must_use]
    #[deprecated(
        note = "use `FigureExt::format_text` of `Money::figure` with `CurrencyDisplay::Code` at `Currency::Bitcoin.decimals()`"
    )]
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
    #[deprecated(
        note = "use `FigureExt::format_text` of `Money::figure` with `CurrencyDisplay::Symbol` at `Currency::Bitcoin.decimals()`"
    )]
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
    #[deprecated(note = "use `Hashvalue::figure`, whose unit the language writes")]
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

    /// Satoshis per terahash and day as one composed unit: `70 sat/TH/d`.
    #[must_use]
    pub fn figure(self, decimals: usize) -> Figure {
        Figure::new(
            self.as_satoshis_per_terahash_day(),
            Measure::from(Part::own("sat", CldrUnit::DigitalBit))
                .per(hash(SiPrefix::Tera))
                .per(Part::cldr(CldrUnit::DurationDay)),
            decimals,
        )
    }

    /// The number alone (no unit), for split value/unit rendering.
    #[must_use]
    #[deprecated(
        note = "use `Hashvalue::figure` through `FigureExt::format`, which gives its sign and digits apart from its unit"
    )]
    pub fn format_value(self, decimals: u32) -> String {
        crate::format::_host_format_number(self.as_satoshis_per_terahash_day(), decimals)
    }

    /// Render with the operator's number format, e.g. `70 SAT/TH/Day`.
    #[must_use]
    #[deprecated(note = "use `FigureExt::format_text` of `Hashvalue::figure`")]
    pub fn format(self, decimals: u32) -> String {
        let mut s = self.format_value(decimals);
        s.push(' ');
        s.push_str(Self::UNIT);
        s
    }
}

#[cfg(test)]
mod tests;
