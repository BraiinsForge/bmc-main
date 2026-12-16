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

//! Prices and changes as both ticker widgets write them:
//! the precision is the widgets' own rule, the digits the device's number setting,
//! and the percent the device language's.

use bmc_wasm_sdk::figure::{Digits, Figure};
use bmc_wasm_sdk::format::Change;
use bmc_wasm_sdk::prelude::*;
use bmc_wasm_sdk::system::Snapshot;
use bmc_wasm_sdk::types::Ratio;

/// How [`price_text`] writes a price: to a fixed number
/// of fraction digits, or as `<0.000001` below [`MIN_PRICE`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PricePrecision {
    /// Format with exactly this many fraction digits (host pads with zeros).
    Fraction(usize),
    /// The price is positive but under [`MIN_PRICE`]; show `< MIN_PRICE`.
    BelowMin,
}

/// Smallest price rendered as digits; anything positive below this is
/// [`PricePrecision::BelowMin`].
pub const MIN_PRICE: f64 = 1e-6;

/// Fraction digits that spell [`MIN_PRICE`]; no price shows more.
pub const MIN_PRICE_DECIMALS: usize = 6;

/// Fiat codes recognised for the FX-pair precision override.
/// Both sides of a `BASE-QUOTE` symbol must match for the override to apply,
/// so `BTC-USD` stays on the magnitude rule.
const FIAT_CODES: &[&str] = &[
    "USD", "EUR", "JPY", "GBP", "CHF", "CAD", "AUD", "NZD", "CNY", "HKD", "SGD", "SEK", "NOK",
    "DKK", "PLN", "CZK", "HUF", "RON", "TRY", "ZAR", "MXN", "BRL", "INR", "KRW", "THB", "ILS",
];

/// Display precision for a price: FX pairs (both symbol halves fiat) follow
/// the forex quote convention (5 fraction digits, 3 for a JPY quote) while the
/// rate fits the column (< 1000); everything else uses magnitude buckets that
/// keep roughly four significant digits below 1 and the classic two decimals
/// above (none from 1000 up). A value that rounds across its bucket boundary
/// takes the wider bucket's digits, so 999.995 renders `1 000`, not
/// `1 000.00`.
#[must_use]
pub fn price_precision(symbol: &str, value: f64) -> PricePrecision {
    let v = value.abs();
    if v < MIN_PRICE {
        return if v > 0.0 {
            PricePrecision::BelowMin
        } else {
            PricePrecision::Fraction(0)
        };
    }
    if let Some(quote) = fx_quote(symbol)
        && v < 1000.0
    {
        let digits = if quote.eq_ignore_ascii_case("JPY") {
            3
        } else {
            5
        };
        return PricePrecision::Fraction(digits);
    }
    let digits = bucket_digits(v);
    let scale = i32::try_from(digits).map_or(f64::INFINITY, |d| 10f64.powi(d));
    let rounded = (v * scale).round() / scale;
    PricePrecision::Fraction(bucket_digits(rounded))
}

/// Fraction digits for a positive in-range magnitude.
fn bucket_digits(v: f64) -> usize {
    if v >= 1_000.0 {
        0
    } else if v >= 1.0 {
        2
    } else if v >= 0.001 {
        4
    } else if v >= 0.000_1 {
        5
    } else if v >= 0.000_01 {
        6
    } else {
        7
    }
}

/// Exactly `decimals` fraction digits when the operator chose them,
/// else the shared magnitude rule.
#[must_use]
pub fn display_precision(symbol: &str, value: f64, decimals: Option<usize>) -> PricePrecision {
    match decimals {
        Some(digits) => PricePrecision::Fraction(digits),
        None => price_precision(symbol, value),
    }
}

/// The quote half of an FX pair symbol, when both halves are fiat codes.
fn fx_quote(symbol: &str) -> Option<&str> {
    let symbol = symbol.strip_suffix("=X").unwrap_or(symbol);
    let (base, quote) = if let Some(pair) = symbol.split_once('-') {
        pair
    } else if symbol.is_ascii() && symbol.len() == 6 {
        symbol.split_at(3)
    } else {
        return None;
    };
    let is_fiat = |code: &str| {
        FIAT_CODES
            .iter()
            .any(|fiat| fiat.eq_ignore_ascii_case(code))
    };
    (is_fiat(base) && is_fiat(quote)).then_some(quote)
}

/// Percentage change from a starting price to the current one. A zero start
/// price yields `0.0` (rather than a non-finite value); a negative one yields
/// a finite best-effort percentage. Shared so both ticker widgets agree.
#[must_use]
pub fn price_change(first: f64, current: f64) -> f64 {
    if first == 0.0 {
        0.0
    } else {
        (current - first) / first * 100.0
    }
}

/// The fraction digits of a change in [`change`].
const CHANGE_DECIMALS: usize = 1;

/// A ticker's change as written, and which way it reads:
/// `+5.3%` and `-2.8%`, each with its sign,
/// the percent placed as the device language places it.
/// A change that rounds to zero has no sign.
/// `None` where the language cannot write it.
#[must_use]
pub fn change(change_pct: f64) -> Option<Change> {
    Ratio::from_percent(change_pct)
        .figure(CHANGE_DECIMALS)
        .format_change()
}

/// A written [`change`] as one text.
#[must_use]
pub fn change_text(change: &Change) -> String {
    change.written.text()
}

/// Whether a system update rewrites the tickers'
/// figures and words: a new language or number style.
#[must_use]
pub fn figures_changed(previous: &Snapshot, current: &Snapshot) -> bool {
    previous.language() != current.language() || previous.number_style() != current.number_style()
}

/// A price to `precision`, its digits as the device's
/// number setting writes them, or `<0.000001` below [`MIN_PRICE`].
#[must_use]
pub fn price_text(value: f64, precision: PricePrecision) -> String {
    match precision {
        PricePrecision::Fraction(digits) => digits_text(value, digits),
        PricePrecision::BelowMin => {
            let mut out = String::from("<");
            out.push_str(&digits_text(MIN_PRICE, MIN_PRICE_DECIMALS));
            out
        }
    }
}

fn digits_text(value: f64, decimals: usize) -> String {
    Figure::number(value, Digits::Decimals(decimals))
        .format_text()
        .unwrap_or_else(|| NOT_AVAILABLE.to_owned())
}

/// What a price or change the language cannot write reads as.
pub const NOT_AVAILABLE: &str = "N/A";

/// Append `n` in base 10 without `std::format!` (the no-fmt-in-wasm gate).
pub fn push_uint(out: &mut String, mut n: u64) {
    if n == 0 {
        out.push('0');
        return;
    }
    let mut digits = [0u8; 20];
    let mut i = digits.len();
    while n > 0 {
        i -= 1;
        digits[i] = b'0' + u8::try_from(n % 10).expect("BUG: n % 10 is one decimal digit");
        n /= 10;
    }
    for &d in &digits[i..] {
        out.push(char::from(d));
    }
}

#[cfg(test)]
mod tests {
    use bmc_wasm_sdk::system::{DateFormat, NumberFormat, NumberStyle, SnapshotBuilder};
    use bmc_wasm_sdk::wasm_test;

    use super::*;

    use PricePrecision::{BelowMin, Fraction};

    #[wasm_test]
    fn the_language_and_the_number_settings_each_rewrite_the_figures() {
        let snapshot = |numbers: NumberStyle, dates: DateFormat, language: &str| {
            SnapshotBuilder::new()
                .number_style(numbers)
                .date_format(dates)
                .language(language)
                .build()
        };
        let (comma, dot, follow) = (
            NumberStyle::Fixed(NumberFormat::CommaGroupDotDecimal),
            NumberStyle::Fixed(NumberFormat::DotGroupCommaDecimal),
            NumberStyle::FollowLanguage,
        );
        let (slashes, dots) = (DateFormat::DdMmYyyySlash, DateFormat::DdMmYyyyDot);
        let before = snapshot(comma, slashes, "en-GB");

        assert!(
            figures_changed(&before, &snapshot(comma, slashes, "zh")),
            "a new language"
        );
        assert!(
            figures_changed(&before, &snapshot(dot, slashes, "en-GB")),
            "a new number format"
        );
        assert!(
            figures_changed(&before, &snapshot(follow, slashes, "en-GB")),
            "numbers now following the language"
        );
        assert!(
            !figures_changed(&before, &snapshot(comma, dots, "en-GB")),
            "a date setting writes no figure"
        );
    }

    #[wasm_test]
    fn large_and_mid_prices_keep_classic_decimals() {
        assert_eq!(price_precision("NVDA", 169_420.0), Fraction(0));
        assert_eq!(price_precision("BTC-USD", 106_234.56), Fraction(0));
        assert_eq!(price_precision("NVDA", 291.74), Fraction(2));
        assert_eq!(price_precision("NVDA", 291.70), Fraction(2));
        assert_eq!(price_precision("NVDA", 1.0), Fraction(2));
    }

    #[wasm_test]
    fn sub_one_prices_widen_by_magnitude_bucket() {
        assert_eq!(price_precision("X", 0.123_456), Fraction(4));
        assert_eq!(price_precision("X", 0.001), Fraction(4));
        assert_eq!(price_precision("X", 0.000_994), Fraction(5));
        assert_eq!(price_precision("X", 0.000_1), Fraction(5));
        assert_eq!(price_precision("SHIB-USD", 0.000_012_34), Fraction(6));
        assert_eq!(price_precision("X", 0.000_001_234), Fraction(7));
    }

    #[wasm_test]
    fn dust_prices_collapse_to_below_min() {
        assert_eq!(price_precision("X", 0.000_000_49), BelowMin);
    }

    #[wasm_test]
    fn min_price_decimals_spell_min_price() {
        let decimals = i32::try_from(MIN_PRICE_DECIMALS).expect("BUG: six decimals fit i32");
        assert!((10f64.powi(-decimals) - MIN_PRICE).abs() < f64::EPSILON);
    }

    #[wasm_test]
    fn zero_renders_as_plain_zero() {
        assert_eq!(price_precision("X", 0.0), Fraction(0));
    }

    #[wasm_test]
    fn rounding_into_the_next_bucket_uses_that_buckets_digits() {
        // 0.99995 would render "1.0000" with sub-one digits; carry to "1.00"
        assert_eq!(price_precision("X", 0.999_95), Fraction(2));
        // 999.995 would render "1 000.00"; carry to "1 000"
        assert_eq!(price_precision("X", 999.995), Fraction(0));
        assert_eq!(price_precision("X", 999.99), Fraction(2));
    }

    #[wasm_test]
    fn fiat_pairs_use_fx_quote_precision() {
        assert_eq!(price_precision("EUR-USD", 1.164_27), Fraction(5));
        assert_eq!(price_precision("eur-usd", 1.164_27), Fraction(5));
        assert_eq!(price_precision("EUR-GBP", 0.85), Fraction(5));
        assert_eq!(price_precision("USD-JPY", 155.123_4), Fraction(3));
        assert_eq!(price_precision("EURUSD=X", 1.164_27), Fraction(5));
        assert_eq!(price_precision("USDJPY=X", 155.123_4), Fraction(3));
        assert_eq!(price_precision("EURUSD=X", 0.0), Fraction(0));
    }

    #[wasm_test]
    fn fx_override_skips_non_fiat_and_wide_rates() {
        // crypto/base or class shares are not FX pairs
        assert_eq!(price_precision("BTC-USD", 1.16), Fraction(2));
        assert_eq!(price_precision("BRK-B", 491.62), Fraction(2));
        // a rate >= 1000 falls back to the magnitude rule (width guard)
        assert_eq!(price_precision("USD-HUF", 1234.5), Fraction(0));
        assert_eq!(price_precision("EUR-USD", 1000.0), Fraction(0));
        assert_eq!(price_precision("USD-JPY", 1000.0), Fraction(0));
        assert_eq!(price_precision("EUR-USD", 999.99), Fraction(5));
        assert_eq!(price_precision("USD-JPY", 999.99), Fraction(3));
    }

    #[wasm_test]
    fn chosen_decimals_override_the_magnitude_rule() {
        assert_eq!(
            display_precision("BTC-USD", 106_234.56, Some(3)),
            Fraction(3)
        );
        assert_eq!(display_precision("X", 0.000_000_49, Some(2)), Fraction(2));
    }

    #[wasm_test]
    fn unset_decimals_keep_the_magnitude_rule() {
        assert_eq!(
            display_precision("BTC-USD", 106_234.56, None),
            price_precision("BTC-USD", 106_234.56)
        );
    }

    fn written(change_pct: f64) -> String {
        change_text(&change(change_pct).expect("BUG: the language writes a change"))
    }

    #[wasm_test]
    fn change_text_is_signed_one_decimal() {
        let digits = |change: f64| -> String {
            written(change)
                .chars()
                .filter(char::is_ascii_digit)
                .collect()
        };
        assert_eq!(
            [5.31, -2.81, 0.0, 0.39, -0.04].map(digits),
            ["53", "28", "00", "04", "00"]
        );
        assert!(written(5.31).starts_with('+'));
        for unsigned in [0.0, -0.04] {
            assert!(
                written(unsigned).starts_with('0'),
                "{unsigned} rounds to an unsigned zero"
            );
        }
    }

    #[wasm_test]
    fn a_figure_the_language_cannot_write_is_not_available() {
        assert_eq!(change(f64::NAN), None);
        assert_eq!(price_text(f64::NAN, Fraction(2)), NOT_AVAILABLE);
    }

    #[wasm_test]
    fn a_change_is_written_as_a_percent() {
        assert!(written(5.31).contains('%'), "{}", written(5.31));
    }

    #[wasm_test]
    fn a_price_keeps_the_fraction_digits_it_is_given() {
        let digits = |precision| -> String {
            price_text(1.5, precision)
                .chars()
                .filter(char::is_ascii_digit)
                .collect()
        };
        assert_eq!(
            [Fraction(0), Fraction(2), Fraction(5)].map(digits),
            ["2", "150", "150000"]
        );
    }

    #[wasm_test]
    fn a_dust_price_reads_below_the_smallest_shown() {
        let text = price_text(0.000_000_49, BelowMin);
        assert!(text.starts_with('<'), "{text}");
        assert_eq!(
            text.chars()
                .filter(char::is_ascii_digit)
                .collect::<String>(),
            "0000001"
        );
    }

    #[wasm_test]
    fn price_change_handles_zero_and_negative_first() {
        assert!((price_change(100.0, 110.0) - 10.0).abs() < 1e-9);
        assert!((price_change(100.0, 90.0) - (-10.0)).abs() < 1e-9);
        assert!((price_change(0.0, 5.0)).abs() < 1e-9);
        // negative first close: finite best-effort, not NaN/inf
        assert!(price_change(-1.0, 5.0).is_finite());
    }
}
