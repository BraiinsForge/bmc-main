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

use core::time::Duration;

use bmc_wasm_sdk::figure::{Affixed, Amount, Figure, Joined, NonEmptyText, SignAt, Signed, Unit};
use bmc_wasm_sdk::format::Change;
use bmc_wasm_sdk::prelude::*;
use bmc_wasm_sdk::types::{CurrencyDisplay, Hashvalue, Money, Ratio};
use bmc_wasm_sdk::{IntoSpanStyle, Span, span};

use crate::model::{Availability, TemperatureRange};

pub const NOT_AVAILABLE: &str = "N/A";

/// Marks a reading as an estimate, ahead of the whole figure.
const APPROXIMATE: &str = "~ ";

/// Hashvalue drops its fraction where it rounds whole: `70 sat/TH/d`, `70.25 sat/TH/d`.
const HASHVALUE_DECIMALS: usize = 2;

/// A reading as the faces draw it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reading {
    /// Written by the device language, its unit styled apart.
    Figure(Affixed),
    /// Figures the device language joins as one value,
    /// each unit styled apart.
    Joined(Joined),
    /// Drawn whole, as `N/A` is.
    Text(String),
}

impl Reading {
    #[must_use]
    pub fn missing() -> Self {
        Self::Text(NOT_AVAILABLE.to_owned())
    }

    /// The reading drawn whole, its unit styled as its number.
    #[must_use]
    pub fn whole(self) -> Self {
        Self::Text(self.into_text())
    }

    #[must_use]
    pub fn into_text(self) -> String {
        match self {
            Self::Figure(written) => written.text(),
            Self::Joined(joined) => joined.text(),
            Self::Text(text) => text,
        }
    }

    /// The spans of one paragraph, a text drawn whole taking `number`.
    #[must_use]
    pub fn spans(
        self,
        number: impl IntoSpanStyle + Copy,
        unit: impl IntoSpanStyle + Copy,
    ) -> Vec<Span> {
        match self {
            Self::Figure(written) => written.spans(number, unit),
            Self::Joined(joined) => joined.spans(number, unit),
            Self::Text(text) => vec![span(text, number)],
        }
    }
}

/// `value` as `figure` asks for it,
/// or `N/A` where there is none or the language cannot write it.
#[must_use]
pub(crate) fn reading<Q: Copy>(
    value: Availability<Q>,
    figure: impl FnOnce(Q) -> Figure,
) -> Reading {
    value
        .as_option()
        .and_then(|value| figure(*value).format())
        .map_or_else(Reading::missing, Reading::Figure)
}

/// A change, a rise shown with its plus: `+1.82%`.
#[must_use]
pub(crate) fn signed_percent(value: Availability<Ratio>, decimals: usize) -> Reading {
    signed_change(value, decimals)
        .map_or_else(Reading::missing, |change| Reading::Figure(change.written))
}

/// [`signed_percent`] with which way it reads,
/// `None` where there is none or the language cannot write it.
#[must_use]
pub(crate) fn signed_change(value: Availability<Ratio>, decimals: usize) -> Option<Change> {
    value
        .as_option()
        .and_then(|ratio| ratio.figure(decimals).format_change())
}

/// An estimated share: `~ 0.1%`.
#[must_use]
pub(crate) fn approximate_percent(value: Availability<Ratio>, decimals: usize) -> Reading {
    match reading(value, |ratio| ratio.figure(decimals)) {
        Reading::Figure(written) => Reading::Figure(approximated(written)),
        other @ (Reading::Joined(_) | Reading::Text(_)) => other,
    }
}

/// `written` marked as an estimate, where its sign would lead it.
fn approximated(written: Affixed) -> Affixed {
    let mut text = APPROXIMATE.to_owned();
    if let Some(sign) = &written.sign {
        text.push_str(sign.text.as_str());
    }
    Affixed {
        sign: NonEmptyText::new(text).map(|text| Signed {
            text,
            at: SignAt::Figure,
        }),
        ..written
    }
}

/// Whole where the digits as written round to it,
/// as the formatter rounds the decimal a reading reads as, not its binary value.
#[must_use]
pub(crate) fn hashvalue(value: Availability<Hashvalue>) -> Reading {
    let precise = reading(value, |hashvalue| hashvalue.figure(HASHVALUE_DECIMALS));
    let Reading::Figure(written) = &precise else {
        return precise;
    };
    let zero = Figure::new(0.0, Unit::None, 0).format();
    let fraction = zero.map(|zero| zero.digits.repeat(HASHVALUE_DECIMALS));
    match fraction {
        Some(fraction) if written.digits.ends_with(&fraction) => {
            reading(value, |hashvalue| hashvalue.figure(0))
        }
        _ => precise,
    }
}

/// Board to chip, in Celsius as the miner reports them: `61–74°C`.
#[must_use]
pub(crate) fn temperature(value: Availability<TemperatureRange>) -> Reading {
    reading(value, |range| Figure {
        amount: Amount::Range {
            start: range.board.as_celsius(),
            end: range.chip.as_celsius(),
        },
        ..range.board.figure_celsius(0)
    })
}

#[must_use]
pub(crate) fn chip_temperature(value: Availability<TemperatureRange>) -> Reading {
    reading(value, |range| range.chip.figure_celsius(0))
}

/// Whole units behind the currency's sign: `$104,250`.
#[must_use]
pub(crate) fn money(value: Availability<Money>) -> Reading {
    reading(value, |money| money.figure(CurrencyDisplay::Symbol, 0))
}

#[must_use]
pub(crate) fn count(value: Availability<u64>) -> Reading {
    reading(value, |count| {
        #[expect(
            clippy::cast_precision_loss,
            reason = "block height stays well within f64's exact integer range"
        )]
        let count = count as f64;
        Figure::new(count, Unit::None, 0)
    })
}

#[must_use]
pub(crate) fn uptime(value: Availability<Duration>) -> Reading {
    value
        .as_option()
        .and_then(|uptime| uptime.format_joined(Width::Narrow))
        .map_or_else(Reading::missing, Reading::Joined)
}

#[cfg(test)]
mod tests {
    use bmc_wasm_sdk::types::{Currency, Temperature};
    use bmc_wasm_sdk::typography::{ENDASH, NBSP};
    use bmc_wasm_sdk::wasm_test;

    use super::*;

    fn text(reading: Reading) -> String {
        reading.into_text()
    }

    #[wasm_test]
    fn a_temperature_range_reads_board_to_chip() {
        let range = TemperatureRange {
            board: Temperature::from_celsius(61.2),
            chip: Temperature::from_celsius(74.4),
        };
        assert_eq!(
            text(temperature(Availability::Available(range))),
            format!("61{ENDASH}74°C")
        );
        assert_eq!(
            text(chip_temperature(Availability::Available(range))),
            "74°C"
        );
    }

    #[wasm_test]
    fn a_change_shows_its_sign_either_way() {
        assert_eq!(
            text(signed_percent(
                Availability::Available(Ratio::from_percent(1.82)),
                2
            )),
            "+1,82%"
        );
        assert_eq!(
            text(signed_percent(
                Availability::Available(Ratio::from_percent(-0.77)),
                2
            )),
            "-0,77%"
        );
    }

    #[wasm_test]
    fn an_estimate_is_marked_ahead_of_its_figure() {
        assert_eq!(
            text(approximate_percent(
                Availability::Available(Ratio::from_percent(0.1234)),
                1
            )),
            "~ 0,1%"
        );
    }

    #[wasm_test]
    fn hashvalue_drops_a_fraction_that_rounds_whole() {
        let hashvalue = |sats| {
            text(self::hashvalue(Availability::Available(
                Hashvalue::from_satoshis_per_terahash_day(sats),
            )))
        };
        assert_eq!(hashvalue(70.001), format!("70{NBSP}sat/TH/d"));
        assert_eq!(hashvalue(70.25), format!("70,25{NBSP}sat/TH/d"));
        assert_eq!(hashvalue(69.996), format!("70{NBSP}sat/TH/d"));
        assert_eq!(
            hashvalue(9.995),
            format!("10{NBSP}sat/TH/d"),
            "the digits round whole where the binary value falls short of it"
        );
    }

    /// As a language writing the unit first, such as Basque, puts a percent.
    #[wasm_test]
    fn an_estimate_leads_a_unit_written_first() {
        let percent_first = Affixed {
            sign: None,
            digits: "0,1".to_owned(),
            before: Some(bmc_wasm_sdk::figure::Affix {
                text: NonEmptyText::new("%").expect("BUG: a sample's text is never empty"),
                gap: NBSP.to_owned(),
            }),
            after: None,
        };
        assert_eq!(
            text(Reading::Figure(approximated(percent_first))),
            format!("~ %{NBSP}0,1")
        );
    }

    #[wasm_test]
    fn money_wears_its_currencys_sign() {
        let usd = Money::new(104_250.4, Currency::UsDollar);
        assert_eq!(
            text(money(Availability::Available(usd))),
            format!("$104{NBSP}250")
        );
    }

    #[wasm_test]
    fn a_count_is_grouped_without_a_unit() {
        assert_eq!(
            text(count(Availability::Available(870_123))),
            format!("870{NBSP}123")
        );
    }

    #[wasm_test]
    fn uptime_is_written_as_tightly_as_the_language_writes_it() {
        assert_eq!(
            text(uptime(Availability::Available(
                Duration::from_hours(51) + Duration::from_mins(57)
            ))),
            format!("2d{NBSP}3h")
        );
    }

    #[wasm_test]
    fn uptime_styles_its_units_apart() {
        const UNIT_SIZE: u32 = 12;
        let uptime = uptime(Availability::Available(Duration::from_hours(51)));
        let units: Vec<_> = uptime
            .spans((), bmc_wasm_sdk::style!(size: UNIT_SIZE))
            .into_iter()
            .filter(|span| span.size == Some(UNIT_SIZE))
            .map(|span| span.text)
            .collect();
        assert_eq!(units, ["d", NBSP, "h"]);
    }

    #[wasm_test]
    fn a_missing_reading_is_not_available_alone() {
        assert_eq!(
            reading(Availability::<Ratio>::Unavailable, |ratio| ratio.figure(1)),
            Reading::missing()
        );
        assert_eq!(text(uptime(Availability::Failed)), NOT_AVAILABLE);
        assert_eq!(text(money(Availability::Unavailable)), NOT_AVAILABLE);
    }
}
