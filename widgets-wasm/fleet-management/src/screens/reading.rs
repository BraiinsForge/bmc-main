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

//! The readings the fleet screens draw, written as the device language does.

use core::num::NonZeroUsize;
use core::time::Duration;

use bmc_wasm_sdk::figure::{Affixed, Digits, Figure, Joined};
use bmc_wasm_sdk::prelude::*;
use bmc_wasm_sdk::types::{ElectricPower, Hashrate, MiningEfficiency, Temperature};
use bmc_wasm_sdk::{FontWeight, IntoSpanStyle, Node, Span, WHITE, paragraph, span, style};

use crate::screens::parts::{LABEL, LABEL_FONT, UNAVAILABLE, VALUE_FONT};

/// Significant digits a hashrate or a power
/// reads to, at the prefix it reads best in.
const SI_DIGITS: NonZeroUsize = NonZeroUsize::new(3).expect("BUG: three is not zero");

/// A reading as the screens draw it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reading {
    Figure(Affixed),
    Joined(Joined),
    /// No reading, or one the language
    /// cannot write: the marker alone.
    Missing,
}

impl Reading {
    fn of(figure: Option<Figure>) -> Self {
        figure
            .and_then(|figure| figure.format())
            .map_or(Self::Missing, Self::Figure)
    }

    /// The spans of one paragraph, the marker taking `number`.
    #[must_use]
    pub fn spans(
        &self,
        number: impl IntoSpanStyle + Copy,
        unit: impl IntoSpanStyle + Copy,
    ) -> Vec<Span> {
        match self {
            Self::Figure(written) => written.spans(number, unit),
            Self::Joined(joined) => joined.spans(number, unit),
            Self::Missing => vec![span(UNAVAILABLE, number)],
        }
    }

    /// The reading drawn whole.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Self::Figure(written) => written.text(),
            Self::Joined(joined) => joined.text(),
            Self::Missing => UNAVAILABLE.to_owned(),
        }
    }
}

/// A Deck tile's value as one paragraph,
/// so the unit sits on the number's baseline.
#[must_use]
pub fn value_row(value: &Reading) -> Node {
    paragraph(
        style!(size: VALUE_FONT, color: WHITE),
        value.spans(
            style!(weight: FontWeight::SEMIBOLD),
            style!(size: LABEL_FONT, color: LABEL),
        ),
    )
}

#[must_use]
pub fn hashrate(value: Option<Hashrate>) -> Reading {
    Reading::of(value.map(|hashrate| hashrate.figure_si(SI_DIGITS)))
}

#[must_use]
pub fn power(value: Option<ElectricPower>) -> Reading {
    Reading::of(value.map(|power| power.figure_si(SI_DIGITS)))
}

#[must_use]
pub fn efficiency(value: Option<MiningEfficiency>, decimals: usize) -> Reading {
    Reading::of(value.map(|efficiency| efficiency.figure(decimals)))
}

/// In Celsius, as a miner's sensors read.
#[must_use]
pub fn temperature(value: Option<Temperature>) -> Reading {
    Reading::of(value.map(|temperature| temperature.figure_celsius(0)))
}

#[must_use]
pub fn uptime(value: Option<Duration>) -> Reading {
    value
        .and_then(|uptime| uptime.format_joined(Width::Short))
        .map_or(Reading::Missing, Reading::Joined)
}

/// A count as the language groups it: `1,043`.
#[must_use]
pub fn count(value: usize) -> String {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a device count stays well within f64's exact integer range"
    )]
    let value = value as f64;
    Figure::number(value, Digits::Decimals(0))
        .format_text()
        .unwrap_or_else(|| UNAVAILABLE.to_owned())
}

#[cfg(test)]
mod tests {
    use bmc_wasm_sdk::typography::NBSP;
    use bmc_wasm_sdk::wasm_test;

    use super::*;

    const UNIT_SIZE: u32 = 12;

    /// The texts that took the unit's style.
    fn units(reading: &Reading) -> Vec<String> {
        reading
            .spans((), style!(size: UNIT_SIZE))
            .into_iter()
            .filter(|span| span.size == Some(UNIT_SIZE))
            .map(|span| span.text)
            .collect()
    }

    #[wasm_test]
    fn a_hashrate_reads_at_the_prefix_it_reads_best_in() {
        let hashrate = |ths| self::hashrate(Some(Hashrate::from_terahashes_per_second(ths))).text();
        assert_eq!(hashrate(17.08), format!("17,1{NBSP}TH/s"));
        assert_eq!(hashrate(0.83), format!("830{NBSP}GH/s"));
        assert_eq!(hashrate(1_234.0), format!("1,23{NBSP}PH/s"));
    }

    #[wasm_test]
    fn a_split_reading_styles_its_unit_apart() {
        let power = power(Some(ElectricPower::from_watts(60.0)));
        assert_eq!(units(&power), ["W"]);
        assert_eq!(power.text(), format!("60,0{NBSP}W"));
    }

    #[wasm_test]
    fn uptime_is_short_each_unit_styled_apart() {
        let uptime = uptime(Some(Duration::from_hours(51)));
        assert_eq!(units(&uptime), ["days", NBSP, "hr"]);
    }

    #[wasm_test]
    fn a_missing_reading_is_the_marker_alone() {
        assert_eq!(hashrate(None), Reading::Missing);
        assert_eq!(Reading::Missing.text(), UNAVAILABLE);
        assert!(
            units(&temperature(None)).is_empty(),
            "no unit beside the marker"
        );
    }

    #[wasm_test]
    fn a_count_is_grouped() {
        assert_eq!(count(1_043), format!("1{NBSP}043"));
        assert_eq!(count(54), "54");
    }
}
