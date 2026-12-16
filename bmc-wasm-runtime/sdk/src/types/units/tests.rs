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

use super::*;
use crate::wasm_test;

fn approx(a: f64, b: f64) -> bool {
    // Relative tolerance — hand-written decimals aren't exact near 1e4.
    (a - b).abs() <= 1e-6 * b.abs().max(1.0)
}

#[wasm_test]
fn length_round_trips_through_canonical_meters() {
    let l = Length::from_kilometers(420.0);
    assert!(approx(l.as_meters(), 420_000.0));
    assert!(approx(l.as_kilometers(), 420.0));
}

#[wasm_test]
fn length_round_trips_through_the_scale_a_person_is_measured_at() {
    let l = Length::from_centimeters(180.0);
    assert!(approx(l.as_centimeters(), 180.0));
    assert!(approx(l.as_meters(), 1.8));
}

#[wasm_test]
fn bitcoin_round_trips_through_satoshis() {
    let amount = BitcoinAmount::from_bitcoin(0.055);
    assert!(approx(amount.as_satoshis(), 5_500_000.0));
    assert!(approx(
        BitcoinAmount::from_satoshis(5_500_000.0).as_bitcoin(),
        0.055
    ));
}

/// A day's reward at a single miner's hashrate is a small fraction of a bitcoin.
/// Rendered coarser than a satoshi, the digits carrying it round away
/// and an earning account reads as zero.
#[wasm_test]
fn a_bitcoin_amount_below_a_microbitcoin_keeps_its_digits() {
    assert_eq!(
        BitcoinAmount::from_bitcoin(0.000_000_29).format_value(),
        "0,00000029"
    );
}

#[wasm_test]
fn a_bitcoin_amount_renders_down_to_the_satoshi() {
    assert_eq!(
        BitcoinAmount::from_bitcoin(0.000_17).format_value(),
        "0,00017000"
    );
}

#[wasm_test]
fn a_single_satoshi_survives_rendering() {
    assert_eq!(
        BitcoinAmount::from_satoshis(1.0).format_value(),
        "0,00000001"
    );
}

/// A true zero has to stay distinguishable from an amount rounded away.
#[wasm_test]
fn a_zero_bitcoin_amount_stays_zero() {
    assert_eq!(BitcoinAmount::default().format_value(), "0,00000000");
}

/// Which decoration an amount wears is the caller's, so both stay
/// available and neither changes the number between them.
#[wasm_test]
fn an_amount_wears_either_its_unit_or_its_sign() {
    let amount = BitcoinAmount::from_bitcoin(0.000_17);
    assert_eq!(amount.format(), "0,00017000 BTC");
    assert_eq!(amount.format_with_sign(), format!("{BITCOIN}0,00017000"));
}

/// The minus belongs ahead of the currency sign, as it does on fiat.
#[wasm_test]
fn a_negative_amount_leads_with_its_minus() {
    assert_eq!(
        BitcoinAmount::from_bitcoin(-0.5).format_with_sign(),
        format!("-{BITCOIN}0,50000000")
    );
    assert_eq!(
        BitcoinAmount::from_bitcoin(-0.0).format_with_sign(),
        format!("{BITCOIN}0,00000000"),
        "a negative zero is still zero"
    );
}

/// The public API quotes hashvalue in BTC; the faces render satoshis.
#[wasm_test]
fn hashvalue_converts_a_bitcoin_quote_into_satoshis() {
    let value = Hashvalue::from_bitcoin_per_terahash_day(0.000_000_5);
    assert!(approx(value.as_satoshis_per_terahash_day(), 50.0));
}

#[wasm_test]
fn ratio_round_trips_through_canonical_fraction() {
    let r = Ratio::from_percent(4.5);
    assert!(approx(r.as_fraction(), 0.045));
    assert!(approx(r.as_percent(), 4.5));
    assert!(approx(Ratio::from_fraction(0.045).as_percent(), 4.5));
}

#[wasm_test]
fn mass_converts_between_kilograms_and_pounds() {
    let m = Mass::from_kilograms(70.0);
    assert!(approx(m.as_kilograms(), 70.0));
    assert!(approx(m.as_pounds(), 154.323_582));
    assert!(approx(
        Mass::from_pounds(m.as_pounds()).as_kilograms(),
        70.0
    ));
}

/// With no snapshot installed the operator's units read as metric.
#[wasm_test]
fn a_short_length_renders_at_its_own_scale() {
    assert_eq!(Length::from_centimeters(180.0).format_short(0), "180 cm");
    assert_eq!(Mass::from_kilograms(70.0).format(0), "70 kg");
}

/// The operator's units follow the installed snapshot:
/// imperial once one says so, metric again once it is cleared.
#[wasm_test]
fn imperial_units_render_once_a_snapshot_says_so() {
    crate::system::set_current(
        crate::system::SnapshotBuilder::new()
            .unit_system(UnitSystem::Imperial)
            .build(),
    );
    assert_eq!(
        Length::from_centimeters(182.0).format_short(0),
        format!("6{PRIME}0{DOUBLE_PRIME}")
    );
    assert_eq!(Mass::from_kilograms(70.0).format(0), "154 lbs");

    crate::system::set_current(crate::system::Snapshot::empty());
    assert_eq!(Length::from_centimeters(182.0).format_short(0), "182 cm");
}

/// Heights off the 2026 grid, 182 cm being the one that rounds up
/// into a whole foot.
#[wasm_test]
fn inches_rounding_into_a_foot_carries_rather_than_reading_twelve() {
    assert_eq!(feet_and_inches(180.0), (5.0, 11.0));
    assert_eq!(feet_and_inches(181.0), (5.0, 11.0));
    assert_eq!(feet_and_inches(182.0), (6.0, 0.0));
    assert_eq!(feet_and_inches(186.0), (6.0, 1.0));
}

#[wasm_test]
fn speed_converts_between_the_units_it_exposes() {
    // The ISS at ~27 600 km/h is the canonical 7.666… km/s.
    let s = Speed::from_kilometers_per_hour(27_600.0);
    assert!(approx(s.as_kilometers_per_hour(), 27_600.0));
    assert!(approx(s.as_kilometers_per_second(), 7.666_666_7));
    assert!(approx(s.as_meters_per_second(), 7_666.666_7));
}

#[wasm_test]
fn temperature_converts_between_celsius_and_fahrenheit() {
    let t = Temperature::from_celsius(20.0);
    assert!(approx(t.as_celsius(), 20.0));
    assert!(approx(t.as_fahrenheit(), 68.0));
    assert!(approx(
        Temperature::from_fahrenheit(68.0).as_celsius(),
        20.0
    ));
}

#[wasm_test]
fn mining_quantities_round_trip_through_their_canonical_unit() {
    assert!(approx(ElectricPower::from_watts(60.0).as_watts(), 60.0));
    assert!(approx(
        Hashrate::from_terahashes_per_second(17.08).as_terahashes_per_second(),
        17.08
    ));
    assert!(approx(
        MiningEfficiency::from_joules_per_terahash(10.01).as_joules_per_terahash(),
        10.01
    ));
}

#[wasm_test]
fn quantities_read_the_units_miner_firmware_reports() {
    let gigahashes = Hashrate::from_si(122_480.0, SiPrefix::Giga);
    assert!(approx(gigahashes.as_terahashes_per_second(), 122.48));
    assert!(approx(gigahashes.as_si(SiPrefix::Giga), 122_480.0));

    let raw = Hashrate::from_si(1_071_197_300_000.0, SiPrefix::One);
    assert!(approx(raw.as_terahashes_per_second(), 1.071_197_3));
    assert!(approx(raw.as_si(SiPrefix::One), 1_071_197_300_000.0));

    let draw = ElectricPower::from_si(35_000.0, SiPrefix::Milli);
    assert!(approx(draw.as_watts(), 35.0));
    assert!(approx(draw.as_si(SiPrefix::Milli), 35_000.0));
}

#[wasm_test]
fn the_canonical_prefix_is_the_identity() {
    assert_eq!(
        Hashrate::from_si(17.08, Hashrate::CANONICAL),
        Hashrate::from_terahashes_per_second(17.08)
    );
    assert_eq!(
        ElectricPower::from_si(60.0, ElectricPower::CANONICAL),
        ElectricPower::from_watts(60.0)
    );
}
