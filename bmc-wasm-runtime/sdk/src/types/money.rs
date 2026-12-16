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

//! An amount of money and the currency it is in.
//!
//! The other quantities convert by fixed factors.
//! A dollar is no fixed fraction of a euro, so money
//! is stored in its own currency and an amount
//! is never shown behind another one's sign.

use crate::figure::{Figure, Unit};
use crate::types::BitcoinAmount;
use crate::typography::BITCOIN;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Currency {
    Bitcoin,
    UsDollar,
}

impl Currency {
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Bitcoin => "BTC",
            Self::UsDollar => "USD",
        }
    }

    /// The short sign, which another currency may share: `$` is not only the US dollar's.
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Bitcoin => BITCOIN,
            Self::UsDollar => "$",
        }
    }

    /// The decimals an amount carries to its smallest unit:
    /// a satoshi is 8 places into a bitcoin, a cent 2 into a dollar.
    #[must_use]
    pub const fn decimals(self) -> usize {
        match self {
            Self::Bitcoin => 8,
            Self::UsDollar => 2,
        }
    }
}

/// How an amount names its currency.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurrencyDisplay {
    /// [`Currency::symbol`], for tight places.
    Symbol,
    /// [`Currency::code`], which no two currencies share.
    Code,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Money {
    pub amount: f64,
    pub currency: Currency,
}

impl Money {
    #[must_use]
    pub const fn new(amount: f64, currency: Currency) -> Self {
        Self { amount, currency }
    }

    /// The amount as a request, for a layout with a style of its own.
    #[must_use]
    pub fn figure(self, display: CurrencyDisplay, decimals: usize) -> Figure {
        let symbol = match display {
            CurrencyDisplay::Symbol => self.currency.symbol(),
            CurrencyDisplay::Code => self.currency.code(),
        };
        Figure::new(
            self.amount,
            Unit::Currency {
                symbol: symbol.to_owned(),
            },
            decimals,
        )
    }
}

impl From<BitcoinAmount> for Money {
    fn from(amount: BitcoinAmount) -> Self {
        Self::new(amount.as_bitcoin(), Currency::Bitcoin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::FigureExt;
    use crate::format::tests::with_settings;
    use crate::system::SnapshotBuilder;
    use crate::typography::NBSP;
    use crate::wasm_test;

    fn text(value: impl Into<Money>, display: CurrencyDisplay, decimals: usize) -> Option<String> {
        let mut written = None;
        let snapshot =
            SnapshotBuilder::new().number_style(crate::system::NumberStyle::FollowLanguage);
        with_settings("en-GB", snapshot, || {
            written = value.into().figure(display, decimals).format_text();
        });
        written
    }

    #[wasm_test]
    fn an_amount_shows_its_own_currencys_sign_or_code() {
        let bitcoin = BitcoinAmount::from_bitcoin(0.055);
        let dollars = Money::new(106_234.0, Currency::UsDollar);

        assert_eq!(
            text(bitcoin, CurrencyDisplay::Symbol, 8),
            Some(format!("{BITCOIN}0.05500000"))
        );
        assert_eq!(
            text(bitcoin, CurrencyDisplay::Code, 3),
            Some(format!("BTC{NBSP}0.055"))
        );
        assert_eq!(
            text(dollars, CurrencyDisplay::Symbol, 0).as_deref(),
            Some("$106,234")
        );
        assert_eq!(
            text(dollars, CurrencyDisplay::Code, 0),
            Some(format!("USD{NBSP}106,234"))
        );
    }

    #[wasm_test]
    fn a_negative_amount_leads_with_its_minus() {
        let loss = BitcoinAmount::from_bitcoin(-0.5);
        assert_eq!(
            text(loss, CurrencyDisplay::Symbol, 1),
            Some(format!("-{BITCOIN}0.5"))
        );
    }

    #[wasm_test]
    fn an_amount_that_is_no_number_is_not_written() {
        let unknown = Money::new(f64::NAN, Currency::UsDollar);
        assert_eq!(text(unknown, CurrencyDisplay::Symbol, 2), None);
    }
}
